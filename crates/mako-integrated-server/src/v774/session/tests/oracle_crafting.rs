//! Crafting against the real 1.21.11 server: the clicks and recipe book placements the real
//! client sent in the oracle scenarios `1.21.11-crafting` (`tools/oracle-1211`) go through our
//! session, and after every click the menu (all 46 slots and the cursor) must hold what the real
//! client's menu held once the real server had answered. The recipes are the real ones, dumped
//! from the game jar into the trace.

use std::fs;
use std::path::PathBuf;

use mako_protocol::v774::nbt::Nbt;
use serde_json::Value;

use super::*;
use mako_protocol::v774::recipe_book::RecipeDisplay;
use mako_protocol::v774::recipe_book::clientbound::RecipeBookAdd as RealAdd;
use mako_protocol::v774::slot::{
    BannerPatternLayer, DataComponent, FilterableNbt, FilterableString, PotionContents,
    RegistryHolder, WrittenBookContent,
};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn dir(kind: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../mako-difftest")
        .join(kind)
        .join("1.21.11-crafting")
}

fn json(kind: &str, name: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(
        dir(kind).join(format!("{name}.json")),
    )?)?)
}

fn from_hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn with_id(id: i32, wire: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut id = id as u32;
    while id >= 0x80 {
        bytes.push((id & 0x7f) as u8 | 0x80);
        id >>= 7;
    }
    bytes.push(id as u8);
    bytes.extend(from_hex(wire));
    bytes
}

fn items() -> Result<ItemRegistry> {
    let list = json("traces", "items")?;
    let mut listing = Vec::new();
    for entry in list.as_array().ok_or("items.json")? {
        let name = entry["name"].as_str().ok_or("name")?.to_string();
        let mut components = serde_json::Map::new();
        // What the jar's item components say: the container a recipe leaves behind.
        let remainder = match name.as_str() {
            "minecraft:milk_bucket" => Some("minecraft:bucket"),
            "minecraft:honey_bottle" => Some("minecraft:glass_bottle"),
            _ => None,
        };
        // Wiki: an iron pickaxe has 250 durability.
        if name == "minecraft:iron_pickaxe" {
            components.insert("minecraft:max_damage".into(), serde_json::json!(250));
        }
        if let Some(id) = remainder {
            components.insert(
                "minecraft:use_remainder".into(),
                serde_json::json!({"id": id, "count": 1}),
            );
        }
        listing.push((
            name,
            i32::try_from(entry["max"].as_i64().ok_or("max")?)?,
            components,
        ));
    }
    Ok(ItemRegistry::from_listing(listing))
}

fn recipes(items: &ItemRegistry, trace: &Value) -> RecipeBook {
    let resources = trace["resources"].as_object().cloned().unwrap_or_default();
    let files: Vec<Vec<u8>> = resources
        .iter()
        .filter(|(path, text)| path.contains("/recipe/") && text.is_string())
        .map(|(_, text)| text.as_str().unwrap().as_bytes().to_vec())
        .collect();
    RecipeBook::load(items, &files, &mut |tag| {
        let path = format!(
            "data/minecraft/tags/item/{}.json",
            tag.strip_prefix("minecraft:")?
        );
        resources
            .get(&path)?
            .as_str()
            .map(|text| text.as_bytes().to_vec())
    })
}

fn text_of(ids: &HashMap<String, i32>, text: &Value) -> Slot {
    let Some(text) = text.as_str() else {
        return Slot::empty();
    };
    let (name, count) = text.split_once('*').unwrap_or((text, "1"));
    Slot {
        count: count.parse().unwrap(),
        item_id: ids[name],
        ..Slot::empty()
    }
}

/// The components with enchantment lists sorted (the real wire lists them in hash order).
fn sorted_enchants(slot: &Slot) -> Vec<DataComponent> {
    slot.added
        .iter()
        .cloned()
        .map(|c| match c {
            DataComponent::Enchantments(mut list) => {
                list.sort_unstable();
                DataComponent::Enchantments(list)
            }
            other => other,
        })
        .collect()
}

/// The real client's menu and cursor at `settle`, rebuilt from the real server's packets.
fn real_state(ticks: &[Value], settle: i64) -> Result<(Vec<Slot>, Slot)> {
    let mut menu: Vec<Slot> = Vec::new();
    let mut cursor = Slot::empty();
    for tick in ticks {
        if tick["tick"].as_i64().ok_or("tick")? > settle {
            break;
        }
        for p in tick["packets"].as_array().into_iter().flatten() {
            let Some(wire) = p["wire"].as_str() else {
                continue;
            };
            let bytes = from_hex(wire);
            let mut r = &bytes[..];
            match p["type"].as_str().unwrap_or("") {
                "recv_container_set_content" => {
                    let _window = mako_protocol::codec::read_var_int(&mut r)?;
                    let _state = mako_protocol::codec::read_var_int(&mut r)?;
                    let count = mako_protocol::codec::read_var_int(&mut r)?;
                    menu.clear();
                    for _ in 0..count {
                        menu.push(Slot::read(&mut r)?);
                    }
                    cursor = Slot::read(&mut r)?;
                }
                "recv_container_set_slot" => {
                    let _window = mako_protocol::codec::read_var_int(&mut r)?;
                    let _state = mako_protocol::codec::read_var_int(&mut r)?;
                    let index = i16::from_be_bytes([r[0], r[1]]);
                    r = &r[2..];
                    let slot = Slot::read(&mut r)?;
                    if let Ok(at) = usize::try_from(index)
                        && at < menu.len()
                    {
                        menu[at] = slot;
                    }
                }
                "recv_set_cursor_item" => cursor = Slot::read(&mut r)?,
                _ => {}
            }
        }
    }
    Ok((menu, cursor))
}

/// What a click of the real client asked of the server.
enum Action {
    Click { slot: i16, button: i8, mode: i32 },
    Place { recipe: i32, make_all: bool },
    Close,
}

fn replay(name: &str, mismatches: &mut Vec<String>) -> Result<usize> {
    let scenario = json("scenarios", name)?;
    let trace = json("traces", name)?;
    let items = items()?;
    let ids: HashMap<String, i32> = json("traces", "items")?
        .as_array()
        .ok_or("items")?
        .iter()
        .enumerate()
        .map(|(i, e)| (e["name"].as_str().unwrap().to_string(), i as i32))
        .collect();
    let recipes = recipes(&items, &json("traces", "c01_axe_and_mirror")?);
    let blocks = BlockRegistry::from_blocks_report(CRAFT_BLOCKS).unwrap();
    let config = ServerConfig {
        game_mode: GameMode::Survival,
        items: Arc::new(items),
        blocks: Arc::new(blocks),
        recipes: Arc::new(recipes),
        ..Default::default()
    };
    let mut session = Session::new(config);
    let mut world = world();
    join(&mut session, &mut world);
    session.inventory.player_slots = vec![Slot::empty(); PLAYER_MENU_SLOTS];
    let stacks = |list: &Value, offset: usize, session: &mut Session| {
        for spec in list.as_array().into_iter().flatten() {
            let at = offset + spec["slot"].as_u64().unwrap() as usize;
            session.inventory.player_slots[at] = Slot {
                count: spec["count"].as_i64().unwrap_or(1) as i32,
                item_id: ids[spec["item"].as_str().unwrap()],
                added: spec["damage"]
                    .as_i64()
                    .map(|d| vec![DataComponent::Damage(d as i32)])
                    .or_else(|| {
                        spec["map_id"]
                            .as_i64()
                            .map(|id| vec![DataComponent::MapId(id as i32)])
                    })
                    .unwrap_or_default(),
                ..Slot::empty()
            };
        }
    };
    stacks(&scenario["inventory"], 9, &mut session);
    stacks(&scenario["hotbar"], 36, &mut session);
    // `give` commands put the stack into the first free hotbar slot; the components the
    // recipes look at are rebuilt from the command text.
    for event in scenario["events"].as_array().into_iter().flatten() {
        let Some(command) = event["command"].as_str() else {
            continue;
        };
        let Some(rest) = command.strip_prefix("give @p ") else {
            continue;
        };
        let (item, tail) = rest.split_once(['[', ' ']).unwrap_or((rest, ""));
        let count = tail
            .rsplit(' ')
            .next()
            .and_then(|n| n.parse::<i32>().ok())
            .unwrap_or(1);
        let mut added = Vec::new();
        if command.contains("banner_patterns") {
            added.push(DataComponent::BannerPatterns(vec![BannerPatternLayer {
                // Real wire of the oracle's give (border): registry id 1.
                pattern: RegistryHolder::Registry(1),
                color: 14,
            }]));
        }
        if item.ends_with("written_book") {
            added.push(DataComponent::WrittenBookContent(Box::new(
                WrittenBookContent {
                    title: FilterableString {
                        raw: "T".into(),
                        filtered: None,
                    },
                    author: "A".into(),
                    generation: 0,
                    pages: vec![FilterableNbt {
                        raw: Nbt::String("hi".into()),
                        filtered: None,
                    }],
                    resolved: false,
                },
            )));
        }
        if let Some(at) = command.find("minecraft:damage=") {
            let digits: String = command[at + 17..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            added.push(DataComponent::Damage(digits.parse().unwrap()));
        }
        if let Some(at) = command.find("minecraft:enchantments={") {
            // `{'minecraft:efficiency':2,...}`; the registry order is the oracle's list.
            let list = json("traces", "enchantments")?;
            let names: Vec<&str> = list
                .as_array()
                .ok_or("enchantments")?
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let body = &command[at + 24..];
            let body = &body[..body.find('}').unwrap()];
            let mut levels = Vec::new();
            for part in body.split(',') {
                let (name, level) = part.rsplit_once(':').ok_or("enchantment")?;
                let name = name.trim_matches('\'');
                let id = names
                    .iter()
                    .position(|n| *n == name)
                    .ok_or("enchantment id")?;
                levels.push((id as i32, level.trim_matches('\'').parse::<i32>()?));
            }
            added.push(DataComponent::Enchantments(levels));
        }
        if command.contains("potion_contents") {
            added.push(DataComponent::PotionContents(Box::new(PotionContents {
                // Real wire of the oracle's give (poison): registry id 28.
                potion_id: Some(28),
                custom_color: None,
                custom_effects: Vec::new(),
                custom_name: None,
            })));
        }
        // A plain stack joins one already there, as the real `give` does.
        // Books do not stack: the real `give` fills a second slot.
        if added.is_empty()
            && !item.ends_with("_book")
            && let Some(at) = (36..45).find(|&slot| {
                let held = &session.inventory.player_slots[slot];
                held.item_id == ids[item] && held.added.is_empty()
            })
        {
            session.inventory.player_slots[at].count += count;
            continue;
        }
        let at = (36..45)
            .find(|&slot| session.inventory.player_slots[slot].is_empty())
            .ok_or("no free hotbar slot")?;
        session.inventory.player_slots[at] = Slot {
            count,
            item_id: ids[item],
            added,
            ..Slot::empty()
        };
    }
    let table = scenario["events"]
        .as_array()
        .ok_or("events")?
        .iter()
        .any(|e| e["open"]["kind"] == "crafting");
    if table {
        open_table(&mut session, &mut world);
    }

    // The real display ids of the recipes the real book showed, mapped to ours by result.
    let mut real_entries = Vec::new();
    for tick in trace["ticks"].as_array().ok_or("ticks")? {
        for p in tick["packets"].as_array().into_iter().flatten() {
            if p["type"] == "recv_recipe_book_add" {
                let add = RealAdd::decode(&with_id(RealAdd::ID, p["wire"].as_str().unwrap()))?;
                real_entries.extend(add.entries);
            }
        }
    }
    let ours = session.config.recipes.entries(0);
    let our_id = |real: i32| -> Option<i32> {
        let wanted = real_entries.iter().find(|e| e.display_id == real)?;
        let key = |d: &RecipeDisplay| (std::mem::discriminant(d), format!("{:?}", d.result()));
        ours.iter()
            .find(|e| key(&e.display) == key(&wanted.display))
            .map(|e| e.display_id)
    };

    let tick_list = trace["ticks"].as_array().ok_or("ticks")?;
    let mut groups: Vec<(i64, Vec<Action>)> = Vec::new();
    for tick in tick_list {
        let mut actions = Vec::new();
        for p in tick["packets"].as_array().into_iter().flatten() {
            let wire = p["wire"].as_str();
            match p["type"].as_str().unwrap() {
                "click_window" => {
                    let click =
                        ContainerClick::decode(&with_id(ContainerClick::ID, wire.unwrap()))?;
                    actions.push(Action::Click {
                        slot: click.slot,
                        button: click.button,
                        mode: click.mode,
                    });
                }
                "place_recipe" => {
                    let place = play_sb::PlaceRecipe::decode(&with_id(
                        play_sb::PlaceRecipe::ID,
                        wire.unwrap(),
                    ))?;
                    let recipe = our_id(place.recipe).ok_or("a recipe the dump does not hold")?;
                    actions.push(Action::Place {
                        recipe,
                        make_all: place.make_all,
                    });
                }
                "close_window" => actions.push(Action::Close),
                _ => {}
            }
        }
        if !actions.is_empty() {
            groups.push((tick["tick"].as_i64().unwrap(), actions));
        }
    }
    let last_tick = tick_list.last().ok_or("no ticks")?["tick"]
        .as_i64()
        .unwrap();
    let mut compared = 0;
    for (index, (_, actions)) in groups.iter().enumerate() {
        for action in actions {
            match action {
                Action::Click { slot, button, mode } => {
                    menu_click(&mut session, &mut world, *slot, *button, *mode);
                }
                Action::Place { recipe, make_all } => {
                    let container_id = session.crafting.container_id();
                    feed(
                        &mut session,
                        &mut world,
                        &play_sb::PlaceRecipe {
                            container_id,
                            recipe: *recipe,
                            make_all: *make_all,
                        },
                    );
                }
                Action::Close => {
                    let container_id = session.crafting.container_id();
                    feed(&mut session, &mut world, &CloseContainer { container_id });
                }
            }
        }
        if matches!(actions.last(), Some(Action::Close)) {
            continue;
        }
        // The real client's menu once the real server had answered: the tick before the next action.
        let settle = groups
            .get(index + 1)
            .map_or(last_tick, |(tick, _)| tick - 1);
        let real = tick_list
            .iter()
            .find(|t| t["tick"].as_i64() == Some(settle))
            .ok_or("settle tick")?;
        let real_slots: Vec<Slot> = real["ui"]["slots"]
            .as_array()
            .ok_or("slots")?
            .iter()
            .map(|t| text_of(&ids, t))
            .collect();
        let ours = session.crafting.contents(&session.inventory);
        let norm = |s: &Slot| {
            if s.is_empty() {
                (0, 0)
            } else {
                (s.item_id, s.count)
            }
        };
        if ours
            .iter()
            .zip(&real_slots)
            .any(|(a, b)| norm(a) != norm(b))
        {
            eprintln!(
                "{name} group {index}: ours {:?}",
                ours.iter().take(11).map(norm).collect::<Vec<_>>()
            );
            eprintln!(
                "{name} group {index}: real {:?}",
                real_slots.iter().take(11).map(norm).collect::<Vec<_>>()
            );
        }
        for (slot, (a, b)) in ours.iter().zip(&real_slots).enumerate() {
            assert_eq!(
                norm(a),
                norm(b),
                "{name}: group {index} (tick {}), menu slot {slot}: ours {a:?} real {b:?}",
                groups[index].0
            );
        }
        assert_eq!(ours.len(), real_slots.len(), "{name}: menu size");
        assert_eq!(
            norm(&session.inventory.cursor),
            norm(&text_of(&ids, &real["ui"]["cursor"])),
            "{name}: group {index} (tick {}) cursor",
            groups[index].0
        );
        // The components of what the real server put in the menu and on the cursor (the wires
        // hold them; the listing above records item and count only). The real menu is rebuilt
        // from the content, slot and cursor packets up to the settle tick.
        let (real_menu, real_cursor) = real_state(tick_list, settle)?;
        for (slot, real_slot) in real_menu.iter().enumerate() {
            let mine = &ours[slot];
            if mine.is_empty() || real_slot.is_empty() {
                continue;
            }
            let a = format!("{:?} / {:?}", sorted_enchants(mine), mine.removed);
            let b = format!("{:?} / {:?}", sorted_enchants(real_slot), real_slot.removed);
            if a != b {
                mismatches.push(format!(
                    "{name} group {index} slot {slot}:\n  ours {a}\n  real {b}"
                ));
            }
        }
        if !real_cursor.is_empty() && !session.inventory.cursor.is_empty() {
            let mine = &session.inventory.cursor;
            let a = format!("{:?} / {:?}", sorted_enchants(mine), mine.removed);
            let b = format!(
                "{:?} / {:?}",
                sorted_enchants(&real_cursor),
                real_cursor.removed
            );
            if a != b {
                mismatches.push(format!(
                    "{name} group {index} cursor:\n  ours {a}\n  real {b}"
                ));
            }
        }
        compared += 1;
    }
    Ok(compared)
}

#[test]
fn the_curse_ids_are_those_of_the_real_registry() -> Result {
    let list = json("traces", "enchantments")?;
    let names = list.as_array().ok_or("enchantments")?;
    assert_eq!(names[2], "minecraft:binding_curse");
    assert_eq!(names[41], "minecraft:vanishing_curse");
    Ok(())
}

#[test]
fn crafting_matches_the_real_server() {
    let mut total = 0;
    let mut failures = Vec::new();
    let mut mismatches: Vec<String> = Vec::new();
    for name in [
        "c01_axe_and_mirror",
        "c02_shapeless_book",
        "c03_transmute_shulker",
        "c04_cake_remainders",
        "c05_shift_max_sticks",
        "c06_shift_max_limited",
        "c07_result_cursor_rules",
        "c08_inventory_2x2",
        "c09_decorated_pot",
        "c10_repair_and_dye",
        "c11_firework_rocket",
        "c12_banner_duplicate",
        "c13_book_clone",
        "c14_map_clone",
        "c15_map_extend",
        "c16_firework_star",
        "c17_tipped_arrow",
        "c18_shield_decoration",
        "c19_dye_mix",
        "c20_star_fade",
        "c21_rocket_with_star",
        "c22_star_all_features",
        "c23_pot_sherds",
        "c24_repair_enchanted",
        "p01_place_inventory",
        "p02_place_table",
    ] {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            replay(name, &mut mismatches)
        }));
        match result {
            Ok(Ok(n)) => {
                println!("{name}: {n} menu states match the real client");
                total += n;
            }
            Ok(Err(e)) => failures.push(format!("{name}: {e}")),
            Err(panic) => failures.push(
                panic
                    .downcast_ref::<String>()
                    .cloned()
                    .unwrap_or_else(|| format!("{name} panicked")),
            ),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(
        mismatches.is_empty(),
        "components differ from the real server:\n{}",
        mismatches.join("\n")
    );
    assert!(total >= 90, "only {total} menu states compared");
}

/// Recipes unlock as the real server unlocks them: the criteria of the real advancement files
/// (dumped into the oracle trace `u01_pickups`, scenario `1.21.11-recipe-unlock`) are run over
/// the items the real client was given, and the recipes that unlock after each `give` must be
/// those of the real `recipe_book_add` packets of the same tick.
#[test]
fn recipes_unlock_as_on_the_real_server() -> Result {
    use super::super::super::recipes::UnlockEvent;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../mako-difftest");
    let trace: Value = serde_json::from_slice(&fs::read(
        root.join("traces/1.21.11-recipe-unlock/u01_pickups.json"),
    )?)?;
    let scenario: Value = serde_json::from_slice(&fs::read(
        root.join("scenarios/1.21.11-recipe-unlock/u01_pickups.json"),
    )?)?;
    let crafting = json("traces", "c01_axe_and_mirror")?;
    let items = items()?;
    let ids: HashMap<String, i32> = json("traces", "items")?
        .as_array()
        .ok_or("items")?
        .iter()
        .enumerate()
        .map(|(i, e)| (e["name"].as_str().unwrap().to_string(), i as i32))
        .collect();
    let named: Vec<(String, Vec<u8>)> = crafting["resources"]
        .as_object()
        .ok_or("resources")?
        .iter()
        .filter(|(path, text)| path.contains("/recipe/") && text.is_string())
        .map(|(path, text)| {
            let name = path.rsplit('/').next().unwrap().trim_end_matches(".json");
            (
                format!("minecraft:{name}"),
                text.as_str().unwrap().as_bytes().to_vec(),
            )
        })
        .collect();
    let advancements: Vec<Vec<u8>> = trace["resources"]
        .as_object()
        .ok_or("resources")?
        .iter()
        .filter(|(path, text)| path.contains("/advancement/recipes/") && text.is_string())
        .map(|(_, text)| text.as_str().unwrap().as_bytes().to_vec())
        .collect();
    let resources = crafting["resources"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let book = RecipeBook::load_with_unlocks(&items, &named, &advancements, &mut |tag| {
        let path = format!(
            "data/minecraft/tags/item/{}.json",
            tag.strip_prefix("minecraft:")?
        );
        resources
            .get(&path)?
            .as_str()
            .map(|text| text.as_bytes().to_vec())
    });
    assert!(book.has_unlock_rules());
    let real_adds = |from: i64, to: i64| -> Result<Vec<String>> {
        let mut out = Vec::new();
        for tick in trace["ticks"].as_array().ok_or("ticks")? {
            let at = tick["tick"].as_i64().unwrap();
            if at < from || at > to {
                continue;
            }
            for p in tick["packets"].as_array().into_iter().flatten() {
                if p["type"] == "recv_recipe_book_add" {
                    let add = RealAdd::decode(&with_id(RealAdd::ID, p["wire"].as_str().unwrap()))?;
                    out.extend(
                        add.entries
                            .iter()
                            .map(|e| format!("{:?}", e.display.result())),
                    );
                }
            }
        }
        out.sort();
        Ok(out)
    };
    let mut unlocked = vec![false; book.len()];
    let mut inventory: Vec<i32> = Vec::new();
    let mut checked = 0;
    // The first tick unlocks what needs nothing (the crafting table).
    let apply = |event: UnlockEvent<'_>, unlocked: &mut Vec<bool>| -> Vec<String> {
        let hits = book.unlocked_by(unlocked, event);
        let mut shown: Vec<String> = hits
            .iter()
            .map(|&i| format!("{:?}", book.entry(i, 3).unwrap().display.result()))
            .collect();
        for i in hits {
            unlocked[i] = true;
        }
        shown.sort();
        shown
    };
    let start = apply(UnlockEvent::Tick, &mut unlocked);
    // The real client got it with the join packets, before the trace starts; no other recipe
    // arrives before the first give.
    assert_eq!(
        start,
        vec![format!(
            "ItemStack({:?})",
            text_of(&ids, &Value::String("minecraft:crafting_table*1".into()))
        )]
    );
    assert!(real_adds(-1, 4)?.is_empty());
    let gives: Vec<(i64, String)> = scenario["events"]
        .as_array()
        .ok_or("events")?
        .iter()
        .filter_map(|e| {
            let command = e["command"].as_str()?;
            let item = command.strip_prefix("give @p ")?.split(' ').next()?;
            Some((e["tick"].as_i64()?, item.to_string()))
        })
        .collect();
    for (tick, item) in gives {
        inventory.push(ids[&item]);
        let ours = apply(UnlockEvent::Inventory(&inventory), &mut unlocked);
        // The real server answers within a few ticks of the give.
        let real = real_adds(tick, tick + 4)?;
        // Everything the real server unlocked, stonecutting recipes included.
        let mut extra = real.clone();
        for entry in &ours {
            let at = extra
                .iter()
                .position(|r| r == entry)
                .unwrap_or_else(|| panic!("give {item}: {entry} is not in the real {real:?}"));
            extra.remove(at);
        }
        assert!(
            extra.is_empty(),
            "give {item} at tick {tick}: real has more: {extra:?}"
        );
        checked += 1;
    }
    assert_eq!(checked, 10);
    // The stonecutter entries of the real packets (display, group, category, requirements)
    // equal ours, field by field.
    let mut compared = 0;
    for tick in trace["ticks"].as_array().ok_or("ticks")? {
        for p in tick["packets"].as_array().into_iter().flatten() {
            if p["type"] != "recv_recipe_book_add" {
                continue;
            }
            let add = RealAdd::decode(&with_id(RealAdd::ID, p["wire"].as_str().unwrap()))?;
            for real in add
                .entries
                .iter()
                .filter(|e| matches!(e.display, RecipeDisplay::Stonecutter { .. }))
            {
                let ours = (0..book.len())
                    .filter_map(|i| book.entry(i, 3))
                    .find(|e| {
                        matches!(e.display, RecipeDisplay::Stonecutter { .. })
                            && format!("{:?}", e.display) == format!("{:?}", real.display)
                    })
                    .unwrap_or_else(|| panic!("no stonecutter entry like {:?}", real.display));
                assert_eq!(ours.category, real.category, "{:?}", real.display);
                assert_eq!(ours.group, real.group, "{:?}", real.display);
                assert_eq!(ours.requirements, real.requirements, "{:?}", real.display);
                compared += 1;
            }
        }
    }
    assert!(compared >= 3, "compared {compared} stonecutter entries");
    Ok(())
}
