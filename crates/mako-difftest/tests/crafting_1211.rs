//! Recipe book and crafting against the real 1.21.11 client (scenario folder `1.21.11-crafting`,
//! recorded with `tools/oracle-1211`): our recipe book is driven with the same clicks and the
//! recipe packets the real server sent, and must send the same packets, tick for tick.

use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_client_v774::v774_hud::inventory_origin;
use mako_client_v774::v774_recipe_book::{BookPacket, Ctx, RecipeBookUi, Screen};
use mako_protocol::Packet;
use mako_protocol::v774::configuration::clientbound::UpdateTags;
use mako_protocol::v774::play::serverbound::PlaceRecipe;
use mako_protocol::v774::recipe_book::clientbound::{
    PlaceGhostRecipe, RecipeBookAdd, RecipeBookRemove, RecipeBookSettings,
};
use mako_protocol::v774::recipe_book::serverbound::{ChangeRecipeBookSettings, SeenRecipe};
use mako_protocol::v774::slot::Slot;
use mako_world_v774::inventory::{MENU_CRAFTING, OpenContainer};
use mako_world_v774::{InventoryState, ItemRegistry, RegistryLookups};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-crafting";
/// The GUI the oracle's frames have: 854x480 at scale 2.
const GUI: (f32, f32) = (427.0, 240.0);

fn dir(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(SET)
}

fn from_hex(text: &str) -> Result<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return Err("odd hex length".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| Ok(u8::from_str_radix(&text[i..i + 2], 16)?))
        .collect()
}

fn with_id(id: i32, wire: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut id = u32::try_from(id)?;
    while id >= 0x80 {
        bytes.push((id & 0x7f) as u8 | 0x80);
        id >>= 7;
    }
    bytes.push(id as u8);
    bytes.extend(from_hex(wire)?);
    Ok(bytes)
}

fn decode<P: Packet>(wire: &str) -> Result<P> {
    Ok(P::decode(&with_id(P::ID, wire)?)?)
}

fn json(kind: &str, name: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(
        dir(kind).join(format!("{name}.json")),
    )?)?)
}

fn items() -> Result<(ItemRegistry, HashMap<String, i32>)> {
    let list = json("traces", "items")?;
    let mut listing = Vec::new();
    let mut ids = HashMap::new();
    for (index, entry) in list.as_array().ok_or("items.json")?.iter().enumerate() {
        let name = entry["name"].as_str().ok_or("name")?.to_string();
        ids.insert(name.clone(), index as i32);
        listing.push((
            name,
            i32::try_from(entry["max"].as_i64().ok_or("max")?)?,
            serde_json::Map::new(),
        ));
    }
    Ok((ItemRegistry::from_listing(listing), ids))
}

/// The real item tags of 1.21.11 (the fixture the pack server also sends).
fn lookups() -> Result<RegistryLookups> {
    let hex = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/update-tags-1211.hex"),
    )?;
    let tags = decode::<UpdateTags>(hex.trim())?;
    Ok(RegistryLookups::from_registries(&[], &tags.registries)?)
}

fn stack(ids: &HashMap<String, i32>, text: &Value) -> Slot {
    let Some(text) = text.as_str() else {
        return Slot::empty();
    };
    let (name, count) = text.split_once('*').unwrap_or((text, "1"));
    Slot {
        count: count.parse().unwrap_or(1),
        item_id: ids.get(name).copied().unwrap_or(0),
        ..Slot::empty()
    }
}

/// What the real client sent for the book in one tick.
fn real_packets(tick: &Value) -> Result<Vec<BookPacket>> {
    let mut out = Vec::new();
    for p in tick["packets"].as_array().into_iter().flatten() {
        let wire = p["wire"].as_str();
        match p["type"].as_str().ok_or("type")? {
            "recipe_seen" => out.push(BookPacket::Seen(decode::<SeenRecipe>(wire.ok_or("wire")?)?)),
            "recipe_settings" => out.push(BookPacket::Settings(
                decode::<ChangeRecipeBookSettings>(wire.ok_or("wire")?)?,
            )),
            "place_recipe" => out.push(BookPacket::Place(decode::<PlaceRecipe>(
                wire.ok_or("wire")?,
            )?)),
            _ => {}
        }
    }
    Ok(out)
}

struct Outcome {
    ticks: usize,
    packets: usize,
    ghosts: usize,
}

fn replay_book(name: &str) -> Result<Outcome> {
    let scenario = json("scenarios", name)?;
    let trace = json("traces", name)?;
    let (items, ids) = items()?;
    let lookups = lookups()?;
    let language = HashMap::new();
    let events = scenario["events"].as_array().ok_or("events")?;
    let table = events.iter().any(|e| e["open"]["kind"] == "crafting");
    let screen = if table {
        Screen::Table
    } else {
        Screen::Inventory
    };
    let mut book = RecipeBookUi::new();
    let mut inventory = InventoryState::default();
    let mut container = 0;
    let mut outcome = Outcome {
        ticks: 0,
        packets: 0,
        ghosts: 0,
    };
    let mut previous_slots: Option<Vec<Slot>> = None;
    for tick in trace["ticks"].as_array().ok_or("ticks")?.iter().skip(1) {
        let number = tick["tick"].as_i64().ok_or("tick")?;
        for p in tick["packets"].as_array().into_iter().flatten() {
            let wire = p["wire"].as_str();
            match p["type"].as_str().ok_or("type")? {
                "recv_recipe_book_add" => {
                    book.add(&decode::<RecipeBookAdd>(wire.ok_or("wire")?)?, &lookups)
                }
                "recv_recipe_book_remove" => {
                    book.remove(&decode::<RecipeBookRemove>(wire.ok_or("wire")?)?.display_ids)
                }
                "recv_recipe_book_settings" => {
                    book.settings(&decode::<RecipeBookSettings>(wire.ok_or("wire")?)?)
                }
                "recv_place_ghost_recipe" => {
                    book.set_ghost(&decode::<PlaceGhostRecipe>(wire.ok_or("wire")?)?, &lookups);
                    outcome.ghosts += 1;
                }
                _ => {}
            }
        }
        // The inventory the real client had when it handled this tick's clicks.
        if let Some(slots) = previous_slots.take() {
            inventory.player_slots = slots.clone();
            if table {
                inventory.open_container = Some(OpenContainer {
                    id: container,
                    kind: MENU_CRAFTING,
                    title: mako_protocol::v774::nbt::Nbt::String("Test".into()),
                    state_id: 0,
                    slots: slots.clone(),
                    properties: Default::default(),
                });
                // The player's storage sits at menu slots 10 to 45 on the table.
                for (index, slot) in slots.iter().enumerate().skip(10) {
                    inventory.player_slots[index - 1] = slot.clone();
                }
            }
        }
        let mut ours = Vec::new();
        for event in events.iter().filter(|e| e["tick"].as_i64() == Some(number)) {
            let ui = &event["ui"];
            if ui["mouse"] != "press" || ui["x"].is_null() {
                continue;
            }
            let origin = inventory_origin(book.layout(GUI.0), GUI.1);
            let point = (
                origin.0 + ui["x"].as_f64().ok_or("x")? as f32,
                origin.1 + ui["y"].as_f64().ok_or("y")? as f32,
            );
            let ctx = Ctx {
                inventory: &inventory,
                lookups: &lookups,
                items: &items,
                language: &language,
            };
            book.press(point, GUI, screen, container, ui["shift"] == true, &ctx);
            ours.extend(book.drain());
        }
        if book.typing() || tick["ui"].is_object() {
            let ctx = Ctx {
                inventory: &inventory,
                lookups: &lookups,
                items: &items,
                language: &language,
            };
            book.advance(1.0);
            book.prepare(screen, &ctx, &mut |_: &str| None);
            ours.extend(book.drain());
        }
        let real = real_packets(tick)?;
        if ours != real {
            return Err(format!(
                "{name} tick {number}:\n  ours {} packets {:?}\n  real {} packets {:?}",
                ours.len(),
                &ours[..ours.len().min(8)],
                real.len(),
                &real[..real.len().min(8)]
            )
            .into());
        }
        outcome.ticks += 1;
        outcome.packets += real.len();
        let ui = &tick["ui"];
        if let Some(list) = ui["slots"].as_array() {
            container = ui["window"].as_i64().unwrap_or(0) as i32;
            let mut slots: Vec<Slot> = list.iter().map(|text| stack(&ids, text)).collect();
            slots.resize(46, Slot::empty());
            previous_slots = Some(slots);
        }
    }
    Ok(outcome)
}

#[test]
fn the_recipe_book_sends_what_the_real_client_sends() -> Result {
    for name in ["b01_book_inventory", "b02_book_table"] {
        let outcome = replay_book(name)?;
        println!(
            "{name}: {} ticks, {} packets matched, {} ghost recipes",
            outcome.ticks, outcome.packets, outcome.ghosts
        );
        assert!(outcome.packets > 50, "{name} sent too little");
    }
    Ok(())
}
