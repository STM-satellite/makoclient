//! Replays the 1.21.11 creative screen scenarios against the traces recorded
//! from the real client (`1.21.11-creative-clicks`): the same mouse and key
//! actions go through our creative screen, and every Set Creative Mode Slot,
//! arm swing and close must be the real client's, byte for byte and in order.
//! The scenarios share one player, as in the recording: the cursor and what the
//! server was last told carry over.

use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_client_v774::keybinds::{Action, Bind, KeyBinds};
use mako_client_v774::v774_containers::{ContainerScreen, swings};
use mako_client_v774::v774_creative::{Creative, DROP_SLOT, Writes};
use mako_client_v774::v774_edit::Mods;
use mako_client_v774::v774_hud::{inventory_origin, inventory_slot_at};
use mako_client_v774::v774_menu_keys::BoundInput;
use mako_client_v774::v774_settings::{ModernBind, ModernOptions};
use mako_protocol::Packet;
use mako_protocol::v774::configuration::{Registry, RegistryEntry};
use mako_protocol::v774::entities::serverbound::ContainerClick;
use mako_protocol::v774::slot::clientbound::{ContainerSetSlot, SetCursorItem, SetPlayerInventory};
use mako_protocol::v774::slot::serverbound::{SelectBundleItem, SetCreativeModeSlot};
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::{InventoryState, ItemRegistry, RegistryLookups, bundle};
use serde_json::Value;
use winit::keyboard::KeyCode;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-creative-clicks";
/// The GUI size the recordings used, and where the 195x136 panel sits in it.
const SIZE: (f32, f32) = (427.0, 240.0);
const ORIGIN: (f32, f32) = (116.0, 52.0);
/// The same actions with the menu keys bound elsewhere, on the creative
/// screen and on the survival inventory.
const KEYS_SET: &str = "1.21.11-menu-keys";
/// Bundle tooltips, the wheel over a bundle and clicks that fill and empty one.
const BUNDLE_SET: &str = "1.21.11-bundle-tooltip";
const GLFW_E: i64 = 69;

fn dir(kind: &str, set: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(set)
}

fn key_code(glfw: i64) -> Result<KeyCode> {
    Ok(match glfw {
        49 => KeyCode::Digit1,
        50 => KeyCode::Digit2,
        51 => KeyCode::Digit3,
        52 => KeyCode::Digit4,
        53 => KeyCode::Digit5,
        54 => KeyCode::Digit6,
        55 => KeyCode::Digit7,
        56 => KeyCode::Digit8,
        57 => KeyCode::Digit9,
        67 => KeyCode::KeyC,
        69 => KeyCode::KeyE,
        70 => KeyCode::KeyF,
        71 => KeyCode::KeyG,
        81 => KeyCode::KeyQ,
        82 => KeyCode::KeyR,
        86 => KeyCode::KeyV,
        88 => KeyCode::KeyX,
        90 => KeyCode::KeyZ,
        other => return Err(format!("key {other}").into()),
    })
}

/// The options.txt name of a scenario's bind.
fn parse_bind(name: &str) -> Result<Bind> {
    Ok(match name {
        "key.mouse.middle" => Bind::Mouse(2),
        "key.mouse.4" => Bind::Mouse(3),
        "key.mouse.5" => Bind::Mouse(4),
        "key.keyboard.c" => Bind::Key(KeyCode::KeyC),
        "key.keyboard.g" => Bind::Key(KeyCode::KeyG),
        "key.keyboard.r" => Bind::Key(KeyCode::KeyR),
        "key.keyboard.v" => Bind::Key(KeyCode::KeyV),
        "key.keyboard.x" => Bind::Key(KeyCode::KeyX),
        "key.keyboard.z" => Bind::Key(KeyCode::KeyZ),
        other => return Err(format!("bind {other}").into()),
    })
}

#[derive(Default)]
struct Binds {
    keys: KeyBinds,
    modern: ModernOptions,
}

impl Binds {
    fn of(scenario: &Value) -> Result<Self> {
        let mut out = Self::default();
        for (name, key) in scenario["binds"].as_object().into_iter().flatten() {
            let bind = parse_bind(key.as_str().ok_or("bind")?)?;
            let action = match name.as_str() {
                "key.swapOffhand" => {
                    out.modern.set_bind(ModernBind::SwapOffhand, bind);
                    continue;
                }
                "key.drop" => Action::Drop,
                "key.pickItem" => Action::PickBlock,
                other => {
                    let number: u8 = other.strip_prefix("key.hotbar.").ok_or("action")?.parse()?;
                    Action::Hotbar(number - 1)
                }
            };
            out.keys.set(action, bind).map_err(|_| "reserved key")?;
        }
        Ok(out)
    }

    fn input(&self, bind: Bind) -> BoundInput {
        BoundInput::of(bind, &self.keys, &self.modern)
    }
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

fn body<P: Packet>(wire: &str) -> Result<P> {
    let mut bytes = vec![u8::try_from(P::ID)?];
    bytes.extend(from_hex(wire)?);
    Ok(P::decode(&bytes)?)
}

fn registry(path: &Path) -> Result<(ItemRegistry, HashMap<String, i32>)> {
    let list: Value = serde_json::from_slice(&fs::read(path)?)?;
    let mut listing = Vec::new();
    let mut ids = HashMap::new();
    for (index, entry) in list.as_array().ok_or("items.json")?.iter().enumerate() {
        let name = entry["name"].as_str().ok_or("name")?.to_string();
        let mut components = serde_json::Map::new();
        if let Some(slot) = entry["equip"].as_str() {
            components.insert(
                "minecraft:equippable".into(),
                serde_json::json!({ "slot": slot }),
            );
        }
        ids.insert(name.clone(), index as i32);
        listing.push((
            name,
            i32::try_from(entry["max"].as_i64().ok_or("max")?)?,
            components,
        ));
    }
    Ok((ItemRegistry::from_listing(listing), ids))
}

fn lookups(path: &Path) -> Result<RegistryLookups> {
    let names: Vec<String> = serde_json::from_slice(&fs::read(path)?)?;
    let registry = |id: &str, names: Vec<String>| Registry {
        id: id.into(),
        entries: names
            .into_iter()
            .map(|id| RegistryEntry { id, data: None })
            .collect(),
    };
    let items: Value = serde_json::from_slice(&fs::read(path.with_file_name("items.json"))?)?;
    let items = items
        .as_array()
        .ok_or("items.json")?
        .iter()
        .filter_map(|item| item["name"].as_str().map(str::to_owned))
        .collect();
    let registries = [
        registry("minecraft:enchantment", names),
        registry("minecraft:item", items),
    ];
    Ok(RegistryLookups::from_registries(&registries, &[])?)
}

fn stack(ids: &HashMap<String, i32>, lookups: &RegistryLookups, spec: &Value) -> Result<Slot> {
    let mut added = Vec::new();
    if let Some(list) = spec["ench"].as_array() {
        let mut entries = Vec::new();
        for e in list {
            let id = lookups
                .id("minecraft:enchantment", e["id"].as_str().ok_or("ench id")?)
                .ok_or("unknown enchantment")?;
            entries.push((
                i32::try_from(id)?,
                i32::try_from(e["level"].as_i64().unwrap_or(1))?,
            ));
        }
        added.push(DataComponent::Enchantments(entries));
    }
    if let Some(damage) = spec["damage"].as_i64() {
        added.push(DataComponent::Damage(i32::try_from(damage)?));
    }
    if let Some(list) = spec["bundle"].as_array() {
        let held = list
            .iter()
            .map(|held| stack(ids, lookups, held))
            .collect::<Result<_>>()?;
        added.push(DataComponent::BundleContents(held));
    }
    Ok(Slot {
        count: i32::try_from(spec["count"].as_i64().unwrap_or(1))?,
        item_id: *ids
            .get(spec["item"].as_str().ok_or("item")?)
            .ok_or("unknown item")?,
        added,
        removed: Vec::new(),
    })
}

/// The scenario's inventory as the server gave it to the client before the run,
/// with the components the server sent (their order is the server's).
fn set_inventory(
    inventory: &mut InventoryState,
    scenario: &Value,
    ids: &HashMap<String, i32>,
    lookups: &RegistryLookups,
    real: &HashMap<i32, Slot>,
) -> Result {
    inventory.player_slots.fill(Slot::empty());
    let mut put = |menu: u64, spec: &Value| -> Result {
        let mut slot = stack(ids, lookups, spec)?;
        if let Some(recorded) = real.get(&slot.item_id)
            && !slot.added.is_empty()
        {
            slot.added.clone_from(&recorded.added);
        }
        inventory.player_slots[menu as usize] = slot;
        Ok(())
    };
    for spec in scenario["inventory"].as_array().into_iter().flatten() {
        put(9 + spec["slot"].as_u64().ok_or("slot")?, spec)?;
    }
    for spec in scenario["hotbar"].as_array().into_iter().flatten() {
        put(36 + spec["slot"].as_u64().ok_or("slot")?, spec)?;
    }
    for spec in scenario["armor"].as_array().into_iter().flatten() {
        put(8 - spec["slot"].as_u64().ok_or("slot")?, spec)?;
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
enum Sent {
    Slot(i16, Slot),
    Click(Box<ContainerClick>),
    Swing,
    Close,
    Select(i32, i32),
}

fn push(out: &mut Vec<Sent>, writes: Writes) {
    for (slot, item) in writes {
        if slot == DROP_SLOT {
            out.push(Sent::Swing);
        }
        out.push(Sent::Slot(slot, item));
    }
}

/// The components of a hashed stack are a map; their order on the wire says
/// nothing.
fn sort_components(click: &mut ContainerClick) {
    let changed = click.changed_slots.iter_mut().map(|(_, stack)| stack);
    for stack in changed.chain([&mut click.cursor]).flatten() {
        stack.components.sort_unstable();
    }
}

fn recorded(tick: &Value) -> Result<Vec<Sent>> {
    let mut out = Vec::new();
    for p in tick["packets"].as_array().ok_or("packets")? {
        match p["type"].as_str().ok_or("type")? {
            "creative_action" => {
                let packet = body::<SetCreativeModeSlot>(p["wire"].as_str().ok_or("wire")?)?;
                out.push(Sent::Slot(packet.slot, packet.item));
            }
            "click_window" => {
                let mut packet = body::<ContainerClick>(p["wire"].as_str().ok_or("wire")?)?;
                // The server's counter, sent before the recording starts.
                packet.state_id = 0;
                sort_components(&mut packet);
                out.push(Sent::Click(Box::new(packet)));
            }
            "select_bundle_item" => {
                let packet = body::<SelectBundleItem>(p["wire"].as_str().ok_or("wire")?)?;
                out.push(Sent::Select(packet.slot_id, packet.selected_item_index));
            }
            "swing" => out.push(Sent::Swing),
            "close_window" => out.push(Sent::Close),
            _ => {}
        }
    }
    Ok(out)
}

fn select(out: &mut Vec<Sent>, creative: bool, selection: Option<bundle::Selection>) {
    if let Some((menu, index)) = selection {
        let slot = if creative { 0 } else { i32::from(menu) };
        out.push(Sent::Select(slot, index));
    }
}

struct Player<'a> {
    items: &'a ItemRegistry,
    lookups: &'a RegistryLookups,
    inventory: InventoryState,
    screen: Option<Creative>,
    /// The survival inventory screen, when the scenario is not creative.
    survival: Option<ContainerScreen>,
    /// The menu slot under the mouse, which only a move changes.
    pointer: Option<i16>,
    /// What the real client sends a tick after the move that caused it.
    later: Vec<Sent>,
    is_creative: bool,
    binds: Binds,
}

impl Player<'_> {
    fn act(&mut self, ui: &Value) -> Result<Vec<Sent>> {
        let mut out = Vec::new();
        if ui["open"].as_str() == Some("inventory") && !self.is_creative {
            let mut screen = ContainerScreen::new();
            screen.set_lookups(self.lookups);
            self.survival = Some(screen);
            return Ok(out);
        }
        if self.survival.is_some() {
            return self.act_survival(ui);
        }
        if ui["open"].as_str() == Some("inventory") {
            self.screen = Some(Creative::new(self.items, &HashMap::new()));
            let writes = self.inventory.creative_changes();
            push(&mut out, writes);
            return Ok(out);
        }
        let Some(screen) = &mut self.screen else {
            return Ok(out);
        };
        let key = ui["key"].as_i64();
        if ui["close"].is_string() || key == Some(GLFW_E) {
            self.screen = None;
            return Ok(vec![Sent::Close]);
        }
        if let Some(text) = ui["text"].as_str() {
            for ch in text.chars() {
                screen.key(KeyCode::KeyA, Some(&ch.to_string()), Mods::default());
            }
            return Ok(out);
        }
        let point = (
            ORIGIN.0 + ui["x"].as_f64().ok_or("x")? as f32,
            ORIGIN.1 + ui["y"].as_f64().ok_or("y")? as f32,
        );
        let button = i8::try_from(ui["button"].as_i64().unwrap_or(0))?;
        let shift = ui["shift"].as_bool().unwrap_or(false);
        let inventory = &mut self.inventory;
        let hovered = screen.survival_menu_at(point, SIZE).map(|menu| menu as i16);
        // Otherwise only the recording needs a move: the real client takes a
        // mouse bind's slot from the pointer.
        if ui["mouse"].as_str() == Some("move") {
            self.pointer = hovered;
            let followed = bundle::follow_pointer(inventory, self.items, hovered);
            select(&mut self.later, true, followed);
            return Ok(out);
        }
        if let Some(notches) = ui["scroll"].as_i64() {
            let (_, picked) = bundle::wheel(inventory, self.items, hovered, notches as i32);
            select(&mut out, true, picked);
            return Ok(out);
        }
        if let Some(mouse) = ui["mouse"].as_str()
            && mouse != "drag"
            && button > 1
        {
            let index = u8::try_from(button)?;
            let writes = screen.extra_button(
                point,
                SIZE,
                index,
                self.binds.input(Bind::Mouse(index)),
                mouse == "press",
                shift,
                inventory,
                self.items,
            );
            push(&mut out, writes);
            return Ok(out);
        }
        let writes = match ui["mouse"].as_str() {
            Some("press") => screen.press(
                point,
                SIZE,
                button,
                shift,
                ui["double"].as_bool().unwrap_or(false),
                inventory,
                self.items,
            ),
            Some("drag") => {
                screen.drag(point, SIZE, inventory, self.items);
                Vec::new()
            }
            Some("release") => screen.release(point, SIZE, button, shift, inventory, self.items),
            _ => {
                let code = key_code(key.ok_or("an action")?)?;
                let input = self.binds.input(Bind::Key(code));
                let control = ui["ctrl"].as_bool().unwrap_or(false);
                if input.is_none() {
                    Vec::new()
                } else {
                    screen
                        .slot_key(point, SIZE, input, control, inventory, self.items)
                        .unwrap_or_default()
                }
            }
        };
        push(&mut out, writes);
        if ui["mouse"].as_str() == Some("press") {
            bundle::after_click(inventory, hovered);
            let followed = bundle::follow_pointer(inventory, self.items, self.pointer);
            select(&mut out, true, followed);
        }
        Ok(out)
    }

    fn act_survival(&mut self, ui: &Value) -> Result<Vec<Sent>> {
        let Some(screen) = &mut self.survival else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        if ui["close"].is_string() {
            self.survival = None;
            out.push(Sent::Close);
            let left = bundle::close(&mut self.inventory, self.items);
            select(&mut out, false, left);
            return Ok(out);
        }
        let (left, top) = inventory_origin(SIZE.0, SIZE.1);
        let point = (
            left + ui["x"].as_f64().ok_or("x")? as f32,
            top + ui["y"].as_f64().ok_or("y")? as f32,
        );
        let hover = inventory_slot_at(point, SIZE.0, SIZE.1).unwrap_or_else(|| {
            let inside = point.0 >= left && point.0 < left + 176.0 && point.1 >= top;
            if inside && point.1 < top + 166.0 {
                -1
            } else {
                -999
            }
        });
        let button = i8::try_from(ui["button"].as_i64().unwrap_or(0))?;
        let shift = ui["shift"].as_bool().unwrap_or(false);
        let ctrl = ui["ctrl"].as_bool().unwrap_or(false);
        let inventory = &mut self.inventory;
        let hovered = (hover >= 0).then_some(hover);
        if ui["mouse"].as_str() == Some("move") {
            self.pointer = hovered;
            let followed = bundle::follow_pointer(inventory, self.items, hovered);
            select(&mut self.later, false, followed);
            return Ok(out);
        }
        if let Some(notches) = ui["scroll"].as_i64() {
            let (_, picked) = bundle::wheel(inventory, self.items, hovered, notches as i32);
            select(&mut out, false, picked);
            return Ok(out);
        }
        let clicks = match ui["mouse"].as_str() {
            Some(mouse) if button > 1 => {
                let input = self.binds.input(Bind::Mouse(u8::try_from(button)?));
                match mouse {
                    "press" => screen
                        .extra_press(inventory, self.items, hover, input, button, false)
                        .into_iter()
                        .collect(),
                    "release" => screen
                        .extra_release(inventory, self.items, hover, input, button)
                        .into_iter()
                        .collect(),
                    _ => Vec::new(),
                }
            }
            Some("press") => screen.menu_press(inventory, self.items, hover, button, shift),
            Some("release") => screen.menu_release(inventory, self.items, hover, button, shift),
            Some(_) => {
                screen.menu_drag(inventory, self.items, hover);
                Vec::new()
            }
            None => {
                let code = key_code(ui["key"].as_i64().ok_or("an action")?)?;
                let input = self.binds.input(Bind::Key(code));
                screen
                    .menu_key(inventory, self.items, hover.max(-1), input, 0, ctrl, false)
                    .into_iter()
                    .collect()
            }
        };
        for mut click in clicks {
            if matches!(click.mode, 1 | 2) {
                let left = bundle::before_move(inventory, self.items, click.slot);
                select(&mut out, false, left);
            }
            click.state_id = 0;
            sort_components(&mut click);
            if swings(&click) {
                out.push(Sent::Swing);
            }
            out.push(Sent::Click(Box::new(click)));
        }
        if ui["mouse"].as_str() == Some("press") {
            bundle::after_click(inventory, hovered);
            let followed = bundle::follow_pointer(inventory, self.items, self.pointer);
            select(&mut out, false, followed);
        }
        Ok(out)
    }
}

#[test]
fn creative_clicks_and_keys_match_the_real_client() -> Result {
    let (scenarios, packets) = replay(SET)?;
    assert!(scenarios >= 24 && packets > 500, "{scenarios} {packets}");
    Ok(())
}

#[test]
fn bundle_selection_and_clicks_match_the_real_client() -> Result {
    let (scenarios, packets) = replay(BUNDLE_SET)?;
    assert!(scenarios == 33 && packets > 40, "{scenarios} {packets}");
    Ok(())
}

#[test]
fn rebound_menu_keys_and_mouse_buttons_match_the_real_client() -> Result {
    let (scenarios, packets) = replay(KEYS_SET)?;
    assert!(scenarios == 12 && packets > 120, "{scenarios} {packets}");
    Ok(())
}

/// Returns the scenarios and recorded packets compared.
fn replay(set: &str) -> Result<(usize, usize)> {
    let traces = dir("traces", set);
    let (items, ids) = registry(&traces.join("items.json"))?;
    let lookups = lookups(&traces.join("enchantments.json"))?;
    let mut names: Vec<String> = fs::read_dir(dir("scenarios", set))?
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter_map(|n| n.strip_suffix(".json").map(str::to_owned))
        .collect();
    names.sort();
    // The stacks with components as the real client first told the server.
    let first: Value =
        serde_json::from_slice(&fs::read(traces.join(format!("{}.json", names[0])))?)?;
    let mut with_components = HashMap::new();
    for tick in first["ticks"].as_array().ok_or("ticks")?.iter().skip(1) {
        for sent in recorded(tick)? {
            if let Sent::Slot(_, item) = sent
                && !item.added.is_empty()
            {
                with_components.entry(item.item_id).or_insert(item);
            }
        }
    }
    let mut player = Player {
        items: &items,
        lookups: &lookups,
        inventory: InventoryState::default(),
        screen: None,
        survival: None,
        pointer: None,
        later: Vec::new(),
        is_creative: true,
        binds: Binds::default(),
    };
    let mut failures = Vec::new();
    let mut packets = 0;
    for name in &names {
        let mut failed = false;
        let scenario: Value = serde_json::from_slice(&fs::read(
            dir("scenarios", set).join(format!("{name}.json")),
        )?)?;
        let trace: Value = serde_json::from_slice(&fs::read(traces.join(format!("{name}.json")))?)?;
        // A pick stays while the server has no reason to send the stack again.
        let picked = player.inventory.bundle_selected.and_then(|(menu, index)| {
            let stack = bundle::bundle_at(&player.inventory, &items, menu)?;
            Some((menu, index, stack.clone()))
        });
        if set == BUNDLE_SET {
            player.inventory = InventoryState::default();
        }
        set_inventory(
            &mut player.inventory,
            &scenario,
            &ids,
            &lookups,
            &with_components,
        )?;
        if let Some((menu, index, stack)) = picked
            && bundle::bundle_at(&player.inventory, &items, menu) == Some(&stack)
        {
            player.inventory.bundle_selected = Some((menu, index));
        }
        player.screen = None;
        player.survival = None;
        player.pointer = None;
        player.later.clear();
        player.is_creative = scenario["creative"].as_bool().unwrap_or(set != BUNDLE_SET);
        player.binds = Binds::of(&scenario)?;
        let events = scenario["events"].as_array().ok_or("events")?;
        for tick in trace["ticks"].as_array().ok_or("ticks")?.iter().skip(1) {
            let number = tick["tick"].as_i64().ok_or("tick")?;
            let mut ours = std::mem::take(&mut player.later);
            for p in tick["packets"].as_array().ok_or("packets")? {
                match p["type"].as_str().ok_or("type")? {
                    "recv_container_set_slot" => {
                        let packet = body::<ContainerSetSlot>(p["wire"].as_str().ok_or("wire")?)?;
                        player.inventory.apply_slot(&packet);
                        if player.screen.is_some() {
                            let writes = player.inventory.creative_changes();
                            push(&mut ours, writes);
                        }
                    }
                    "recv_set_player_inventory" => {
                        let packet = body::<SetPlayerInventory>(p["wire"].as_str().ok_or("wire")?)?;
                        player.inventory.apply_player_inventory(&packet);
                    }
                    "recv_set_cursor_item" => {
                        let packet = body::<SetCursorItem>(p["wire"].as_str().ok_or("wire")?)?;
                        player.inventory.apply_cursor(&packet);
                    }
                    _ => {}
                }
            }
            for event in events.iter().filter(|e| e["tick"].as_i64() == Some(number)) {
                if event["ui"].is_object() {
                    ours.extend(player.act(&event["ui"])?);
                }
            }
            let real = recorded(tick)?;
            packets += real.len();
            // Only the first difference of a scenario; the rest of it still runs.
            if ours != real && !failed {
                failed = true;
                failures.push(format!(
                    "{name} tick {number}:\n  ours {ours:?}\n  real {real:?}"
                ));
            }
        }
    }
    println!("{set}: {} scenarios, {packets} packets", names.len());
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    Ok((names.len(), packets))
}
