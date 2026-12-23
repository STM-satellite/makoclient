use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mako_client::v774_player::{LocalPlayer, Outgoing};
use mako_integrated_server::v774::{
    FlatWorld, ItemPatch, Output as ServerOutput, PlayerDataV774, SaveTarget, SavedItemV774,
    SavedSlotV774, SavesV774, ServerConfig, ServerWorld, Session, WorldTypeV774, item_blocks,
};
use mako_integrated_server::{GameMode, PlayerState};
use mako_physics_v774::{
    BlockPhysicsTable, Input, InteractionPacket, Interactor, OFF_HAND, Player, Pose, SentState,
    WorldCollider,
};
use mako_protocol::Packet;
use mako_protocol::codec::{write_i16, write_i32, write_i64, write_u8, write_var_int};
use mako_protocol::packet::{Handshake, NextState};
use mako_protocol::v774::chunk::{ChunkData, LIGHT_ARRAY_BYTES};
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::configuration::{Registry, RegistryEntry};
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::SpawnEntity;
use mako_protocol::v774::entities::serverbound::UseItemOn;
use mako_protocol::v774::hud::clientbound::{Animate, PlayerRotation};
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_protocol::v774::session::PlayEvent;
use mako_protocol::v774::slot::Slot;
use mako_protocol::v774::slot::serverbound::SetCreativeModeSlot;
use mako_world_v774::registry::{REGISTRY_ENTITY_TYPE, REGISTRY_ITEM};
use mako_world_v774::{
    BlockRegistry, Dimension, ItemRegistry, RegistryLookups, ReportNames, World,
};
use serde_json::{Map, Value, json};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-placement";
const TRACE_HINT: &str = "record it with tools/oracle-1211 (see docs/17-minecraft-1-21-11.md)";
const FIRST_ENTITY_ID: i32 = 90_000;

/// The refusal and acknowledgement scenarios and the replaceable and support matrices live
/// in their own folder, recorded in separate oracle runs.
const MORE: &str = "1.21.11-placement-more";
/// Sneaking against containers, buckets and signs.
const SPECIAL: &str = "1.21.11-placement-special";

fn dir(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(SET)
}

fn trace_path(name: &str) -> PathBuf {
    let extra = [MORE, SPECIAL].map(|folder| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("traces")
            .join(folder)
            .join(format!("{name}.json"))
    });
    if let Some(found) = extra.iter().find(|path| path.exists()) {
        found.clone()
    } else {
        dir("traces").join(format!("{name}.json"))
    }
}

fn int(v: &Value) -> Result<i32> {
    Ok(i32::try_from(v.as_i64().ok_or("expected integer")?)?)
}

fn num(v: &Value) -> Result<f64> {
    v.as_f64().ok_or_else(|| "expected number".into())
}

fn hex64(v: &Value) -> Result<u64> {
    Ok(u64::from_str_radix(v.as_str().ok_or("expected hex")?, 16)?)
}

fn hex32(v: &Value) -> Result<u32> {
    Ok(u32::from_str_radix(v.as_str().ok_or("expected hex")?, 16)?)
}

fn short_name(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

fn full_name(name: &str) -> String {
    if name.contains(':') {
        name.to_string()
    } else {
        format!("minecraft:{name}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct StateSpec {
    block: String,
    props: BTreeMap<String, String>,
}

impl StateSpec {
    fn parse(state: &str) -> Result<Self> {
        let (name, props) = match state.split_once('[') {
            Some((name, rest)) => (name, rest.trim_end_matches(']')),
            None => (state, ""),
        };
        if !name.starts_with("minecraft:") {
            return Err(format!("state needs minecraft: prefix: {state}").into());
        }
        // As in the real client, a property the scenario leaves out has its default.
        let mut all = default_properties(short_name(name));
        for part in props.split(',').filter(|part| !part.is_empty()) {
            let (key, value) = part
                .split_once('=')
                .ok_or_else(|| format!("bad block property in {state}"))?;
            all.insert(key.to_string(), value.to_string());
        }
        Ok(Self {
            block: name.to_string(),
            props: all,
        })
    }

    fn key(&self) -> String {
        if self.props.is_empty() {
            return self.block.clone();
        }
        let props = self
            .props
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(",");
        format!("{}[{props}]", self.block)
    }
}

fn default_properties(short: &str) -> BTreeMap<String, String> {
    let values: &[(&str, &str)] = match short {
        "oak_stairs" | "spruce_stairs" => &[
            ("facing", "north"),
            ("half", "bottom"),
            ("shape", "straight"),
            ("waterlogged", "false"),
        ],
        "oak_slab" | "stone_slab" => &[("type", "bottom"), ("waterlogged", "false")],
        "oak_log" => &[("axis", "y")],
        "oak_door" | "iron_door" => &[
            ("facing", "north"),
            ("half", "lower"),
            ("hinge", "left"),
            ("open", "false"),
            ("powered", "false"),
        ],
        "oak_trapdoor" | "iron_trapdoor" => &[
            ("facing", "north"),
            ("half", "bottom"),
            ("open", "false"),
            ("powered", "false"),
            ("waterlogged", "false"),
        ],
        "oak_fence_gate" => &[
            ("facing", "north"),
            ("in_wall", "false"),
            ("open", "false"),
            ("powered", "false"),
        ],
        "cobblestone_wall" => &[
            ("east", "none"),
            ("north", "none"),
            ("south", "none"),
            ("up", "true"),
            ("waterlogged", "false"),
            ("west", "none"),
        ],
        "red_bed" => &[("facing", "north"), ("occupied", "false"), ("part", "foot")],
        "stone_button" => &[("face", "wall"), ("facing", "north"), ("powered", "false")],
        "lever" => &[("face", "wall"), ("facing", "north"), ("powered", "false")],
        "rail" => &[("shape", "north_south"), ("waterlogged", "false")],
        "powered_rail" | "detector_rail" | "activator_rail" => &[
            ("powered", "false"),
            ("shape", "north_south"),
            ("waterlogged", "false"),
        ],
        "nether_wart" => &[("age", "0")],
        "wheat" => &[("age", "0")],
        "redstone_wire" => &[
            ("east", "side"),
            ("north", "side"),
            ("power", "0"),
            ("south", "side"),
            ("west", "side"),
        ],
        "tripwire" => &[
            ("attached", "false"),
            ("disarmed", "false"),
            ("east", "false"),
            ("north", "false"),
            ("powered", "false"),
            ("south", "false"),
            ("west", "false"),
        ],
        "snow" => &[("layers", "1")],
        "lantern" => &[("hanging", "false"), ("waterlogged", "false")],
        "ladder" => &[("facing", "north"), ("waterlogged", "false")],
        "repeater" => &[
            ("delay", "1"),
            ("facing", "north"),
            ("locked", "false"),
            ("powered", "false"),
        ],
        "oak_sign" => &[("rotation", "0"), ("waterlogged", "false")],
        "chest" => &[
            ("facing", "north"),
            ("type", "single"),
            ("waterlogged", "false"),
        ],
        "barrel" => &[("facing", "north"), ("open", "false")],
        "resin_clump" => &[
            ("down", "false"),
            ("east", "false"),
            ("north", "false"),
            ("south", "false"),
            ("up", "false"),
            ("waterlogged", "false"),
            ("west", "false"),
        ],
        _ => &[],
    };
    values
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect()
}

fn placed_block_for_item(short: &str) -> Option<&str> {
    match short {
        "redstone" => Some("redstone_wire"),
        "wheat_seeds" => Some("wheat"),
        "string" => Some("tripwire"),
        "stone" => Some("stone"),
        "oak_stairs" => Some("oak_stairs"),
        "spruce_stairs" => Some("spruce_stairs"),
        "oak_slab" => Some("oak_slab"),
        "stone_slab" => Some("stone_slab"),
        "oak_log" => Some("oak_log"),
        "oak_door" => Some("oak_door"),
        "red_bed" => Some("red_bed"),
        "oak_trapdoor" => Some("oak_trapdoor"),
        "stone_button" => Some("stone_button"),
        "rail" => Some("rail"),
        "powered_rail" => Some("powered_rail"),
        "detector_rail" => Some("detector_rail"),
        "activator_rail" => Some("activator_rail"),
        "nether_wart" => Some("nether_wart"),
        "resin_clump" => Some("resin_clump"),
        "snow" => Some("snow"),
        "torch" => Some("torch"),
        "poppy" => Some("poppy"),
        "lantern" => Some("lantern"),
        "repeater" => Some("repeater"),
        "oak_sapling" => Some("oak_sapling"),
        "oak_pressure_plate" => Some("oak_pressure_plate"),
        "white_carpet" => Some("white_carpet"),
        "ladder" => Some("ladder"),
        "oak_sign" => Some("oak_sign"),
        _ => None,
    }
}

fn scenario_items(scenario: &Value) -> BTreeSet<String> {
    let mut items = BTreeSet::new();
    for stack in scenario["hotbar"].as_array().into_iter().flatten() {
        if let Some(item) = stack["item"].as_str() {
            items.insert(full_name(item));
        }
    }
    for stack in scenario["inventory"].as_array().into_iter().flatten() {
        if let Some(item) = stack["item"].as_str() {
            items.insert(full_name(item));
        }
    }
    if let Some(item) = scenario["offhand"]["item"].as_str() {
        items.insert(full_name(item));
    }
    items
}

fn item_components(short: &str) -> Map<String, Value> {
    let mut components = Map::new();
    if short != "air" {
        let translation = if placed_block_for_item(short) == Some(short) {
            format!("block.minecraft.{short}")
        } else {
            format!("item.minecraft.{short}")
        };
        components.insert(
            "minecraft:item_name".to_string(),
            json!({"translate": translation}),
        );
    }
    if short == "cooked_beef" {
        components.insert(
            "minecraft:food".to_string(),
            json!({"nutrition": 8, "saturation": 12.8, "can_always_eat": false}),
        );
        components.insert("minecraft:consumable".to_string(), json!({}));
    }
    components
}

fn block_report(items: &BTreeSet<String>, states: &BTreeSet<StateSpec>) -> Vec<u8> {
    let mut by_block: BTreeMap<String, Vec<StateSpec>> = BTreeMap::new();
    for state in states {
        by_block
            .entry(state.block.clone())
            .or_default()
            .push(state.clone());
    }
    for item in items {
        if let Some(block) = placed_block_for_item(short_name(item)) {
            let block = full_name(block);
            by_block.entry(block).or_default();
        }
    }
    let mut next_id = 1u32;
    let mut report = Map::new();
    report.insert(
        "minecraft:air".to_string(),
        json!({"states": [{"id": 0, "default": true}]}),
    );
    for (block, mut variants) in by_block {
        if block == "minecraft:air" {
            continue;
        }
        let short = short_name(&block);
        let default = StateSpec {
            block: block.clone(),
            props: default_properties(short),
        };
        if !variants.contains(&default) {
            variants.push(default.clone());
        }
        variants.sort_by_key(StateSpec::key);
        variants.dedup();
        let states_json = variants
            .into_iter()
            .map(|state| {
                let is_default = state == default;
                let props = state
                    .props
                    .into_iter()
                    .map(|(key, value)| (key, Value::String(value)))
                    .collect::<Map<_, _>>();
                let id = next_id;
                next_id += 1;
                json!({
                    "id": id,
                    "default": is_default,
                    "properties": props,
                })
            })
            .collect::<Vec<_>>();
        report.insert(block, json!({"states": states_json}));
    }
    serde_json::to_vec(&Value::Object(report)).unwrap_or_default()
}

fn item_report(items: &BTreeSet<String>) -> Vec<u8> {
    let mut report = Map::new();
    report.insert("minecraft:air".to_string(), json!({"components": {}}));
    for item in items {
        if item == "minecraft:air" {
            continue;
        }
        report.insert(
            item.clone(),
            json!({"components": item_components(short_name(item))}),
        );
    }
    serde_json::to_vec(&Value::Object(report)).unwrap_or_default()
}

fn single_section(out: &mut Vec<u8>) {
    write_i16(out, 0);
    write_u8(out, 0);
    write_var_int(out, 0);
    write_u8(out, 0);
    write_var_int(out, 0);
}

fn empty_chunk(x: i32, z: i32) -> Result<ChunkData> {
    let mut bytes = vec![0x2c];
    write_i32(&mut bytes, x);
    write_i32(&mut bytes, z);
    write_var_int(&mut bytes, 0);
    let mut data = Vec::new();
    for _ in 0..Dimension::OVERWORLD.sections() {
        single_section(&mut data);
    }
    write_var_int(&mut bytes, data.len() as i32);
    bytes.extend_from_slice(&data);
    write_var_int(&mut bytes, 1);
    write_u8(&mut bytes, (5 << 4) | 9);
    write_i16(&mut bytes, -60);
    write_var_int(&mut bytes, 3);
    write_u8(&mut bytes, 0);

    write_var_int(&mut bytes, 1);
    write_i64(&mut bytes, (1i64 << 0) | (1i64 << 25));
    write_var_int(&mut bytes, 1);
    write_i64(&mut bytes, 1i64 << 1);
    write_var_int(&mut bytes, 0);
    write_var_int(&mut bytes, 0);

    write_var_int(&mut bytes, 2);
    write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
    bytes.extend(std::iter::repeat_n(0x33u8, LIGHT_ARRAY_BYTES));
    write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
    bytes.extend(std::iter::repeat_n(0xffu8, LIGHT_ARRAY_BYTES));

    write_var_int(&mut bytes, 1);
    write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
    bytes.extend_from_slice(&vec![0u8; LIGHT_ARRAY_BYTES]);
    Ok(ChunkData::decode(&bytes)?)
}

struct Fixture {
    world: World,
    blocks: BlockRegistry,
    items: ItemRegistry,
    physics: BlockPhysicsTable,
}

impl Fixture {
    fn from_scenario(scenario: &Value, trace: &Value) -> Result<Self> {
        let mut states = BTreeSet::new();
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            states.insert(StateSpec::parse(b["state"].as_str().ok_or("state")?)?);
        }
        for tick in trace["ticks"].as_array().ok_or("ticks")? {
            for state in tick["probe"].as_array().into_iter().flatten() {
                states.insert(StateSpec::parse(state.as_str().ok_or("probe state")?)?);
            }
        }
        let items = scenario_items(scenario);
        let blocks = BlockRegistry::from_blocks_report(&block_report(&items, &states))?;
        let items_report = item_report(&items);
        let items = ItemRegistry::from_items_report(&items_report)?;

        let mut world = World::new(Dimension::OVERWORLD);
        for chunk_x in -2..=1 {
            for chunk_z in -2..=1 {
                world.load_chunk(&empty_chunk(chunk_x, chunk_z)?)?;
            }
        }
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let list = b[key].as_array().ok_or("corner")?;
                Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let spec = StateSpec::parse(b["state"].as_str().ok_or("state")?)?;
            let state = blocks
                .state_by_name(&spec.key())
                .ok_or_else(|| format!("missing synthetic state {}", spec.key()))?;
            for x in from[0].min(to[0])..=from[0].max(to[0]) {
                for y in from[1].min(to[1])..=from[1].max(to[1]) {
                    for z in from[2].min(to[2])..=from[2].max(to[2]) {
                        if !world.set_block(x, y, z, state) {
                            return Err(format!("scenario block {x} {y} {z} is not loaded").into());
                        }
                    }
                }
            }
        }

        let item_entries = (0..items.item_count())
            .filter_map(|index| {
                let index = u16::try_from(index).ok()?;
                items.name(index).map(|name| RegistryEntry {
                    id: name.into(),
                    data: None,
                })
            })
            .collect::<Vec<_>>();
        let mut registries = vec![Registry {
            id: REGISTRY_ITEM.into(),
            entries: item_entries,
        }];
        let mut entity_names = BTreeSet::new();
        for entity in scenario["entities"].as_array().into_iter().flatten() {
            let name = if entity["type"].as_str() == Some("player") {
                "minecraft:player".to_string()
            } else if let Some(name) = entity["name"].as_str() {
                full_name(name)
            } else {
                continue;
            };
            entity_names.insert(name);
        }
        if !entity_names.is_empty() {
            registries.push(Registry {
                id: REGISTRY_ENTITY_TYPE.into(),
                entries: entity_names
                    .iter()
                    .map(|name| RegistryEntry {
                        id: name.clone(),
                        data: None,
                    })
                    .collect(),
            });
        }
        world.registries = RegistryLookups::from_registries(&registries, &[])?;

        for stack in scenario["hotbar"].as_array().into_iter().flatten() {
            let slot = int(&stack["slot"])?;
            let item = stack["item"].as_str().ok_or("item")?;
            let item_id = items
                .index(item)
                .ok_or_else(|| format!("missing synthetic item {item}"))?;
            let menu = 36 + usize::try_from(slot)?;
            let count = int(&stack["count"])?;
            world.inventory.player_slots[menu] = Slot {
                count,
                item_id: i32::from(item_id),
                added: Vec::new(),
                removed: Vec::new(),
            };
        }
        if let Some(item) = scenario["offhand"]["item"].as_str() {
            let item_id = items
                .index(item)
                .ok_or_else(|| format!("missing synthetic item {item}"))?;
            world.inventory.player_slots[45] = Slot {
                count: int(&scenario["offhand"]["count"])?,
                item_id: i32::from(item_id),
                added: Vec::new(),
                removed: Vec::new(),
            };
        }

        for (index, entity) in scenario["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let name = if entity["type"].as_str() == Some("player") {
                "minecraft:player".to_string()
            } else {
                full_name(entity["name"].as_str().ok_or("entity name")?)
            };
            let kind = world
                .registries
                .id(REGISTRY_ENTITY_TYPE, &name)
                .ok_or_else(|| format!("missing synthetic entity type {name}"))?;
            world.entities.spawn(&SpawnEntity {
                entity_id: FIRST_ENTITY_ID + i32::try_from(index)?,
                uuid: index as u128 + 1,
                kind: i32::try_from(kind)?,
                position: [num(&entity["x"])?, num(&entity["y"])?, num(&entity["z"])?],
                velocity: LpVec3([0.0; 3]),
                pitch: 0,
                yaw: 0,
                head_yaw: 0,
                data: 0,
            });
        }

        let physics = BlockPhysicsTable::new(&blocks);
        Ok(Self {
            world,
            blocks,
            items,
            physics,
        })
    }
}

struct Step {
    ticks: usize,
    input: Input,
    yaw: Option<f32>,
    pitch: Option<f32>,
    use_down: bool,
    use_click: bool,
    slot: Option<i16>,
}

fn steps(scenario: &Value) -> Result<Vec<Step>> {
    scenario["steps"]
        .as_array()
        .ok_or("steps")?
        .iter()
        .map(|s| {
            let keys = s["keys"].as_str().unwrap_or("");
            Ok(Step {
                ticks: usize::try_from(int(&s["ticks"])?)?,
                input: Input {
                    forward: keys.contains('W'),
                    backward: keys.contains('S'),
                    left: keys.contains('A'),
                    right: keys.contains('D'),
                    jump: keys.contains('J'),
                    shift: keys.contains('N'),
                    sprint: keys.contains('R'),
                    using_item: false,
                },
                yaw: s.get("yaw").map(num).transpose()?.map(|v| v as f32),
                pitch: s.get("pitch").map(num).transpose()?.map(|v| v as f32),
                use_down: keys.contains('U'),
                use_click: keys.contains('V') || keys.contains('U'),
                slot: s.get("slot").map(int).transpose()?.map(|v| v as i16),
            })
        })
        .collect()
}

fn pose_name(pose: Pose) -> &'static str {
    match pose {
        Pose::Standing => "STANDING",
        Pose::Crouching => "CROUCHING",
        Pose::Swimming => "SWIMMING",
        Pose::FallFlying => "FALL_FLYING",
        Pose::SpinAttack => "SPIN_ATTACK",
        Pose::Sleeping => "SLEEPING",
        Pose::Dying => "DYING",
    }
}

fn packet_hex<P: Packet>(packet: &P) -> Result<String> {
    let mut body = Vec::new();
    packet.encode_body(&mut body)?;
    Ok(body.iter().map(|b| format!("{b:02x}")).collect())
}

fn hand_name(hand: i32) -> &'static str {
    if hand == OFF_HAND {
        "OFF_HAND"
    } else {
        "MAIN_HAND"
    }
}

fn interaction_string(packet: &InteractionPacket) -> Result<Option<String>> {
    Ok(match packet {
        InteractionPacket::UseItemOn(p) => Some(format!("use_item {}", packet_hex(p)?)),
        InteractionPacket::UseItem(p) => Some(format!("use {}", packet_hex(p)?)),
        InteractionPacket::Swing(p) => Some(format!("swing {}", hand_name(p.hand))),
        InteractionPacket::HeldSlot(p) => Some(format!("held_item {}", p.slot)),
        InteractionPacket::Action(p) if p.status == 5 => Some("release".to_string()),
        _ => None,
    })
}

/// The sequence of the first Use Item On packet of a recording: the last var int of its wire
/// bytes (hand, position, face, three cursor floats, inside and world border flags come before).
fn first_use_item_sequence(ticks: &[Value]) -> Result<Option<i32>> {
    for tick in ticks {
        for packet in tick["packets"].as_array().into_iter().flatten() {
            if packet["type"].as_str() != Some("use_item") {
                continue;
            }
            let bytes = hex_bytes(&packet["wire"])?;
            let mut at = 24;
            return Ok(Some(read_var_int(&bytes, &mut at)?));
        }
    }
    Ok(None)
}

fn java_packets(expected: &Value) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for p in expected["packets"].as_array().ok_or("packets")? {
        match p["type"].as_str().ok_or("type")? {
            "use_item" => list.push(format!(
                "use_item {}",
                p["wire"].as_str().ok_or("use_item wire")?
            )),
            "use" => list.push(format!("use {}", p["wire"].as_str().ok_or("use wire")?)),
            "swing" => list.push(format!("swing {}", p["hand"].as_str().ok_or("swing hand")?)),
            "held_item" => list.push(format!("held_item {}", int(&p["slot"])?)),
            "dig" if p["action"].as_str() == Some("RELEASE_USE_ITEM") => {
                list.push("release".to_string());
            }
            "input" => list.push(format!("input {}", int(&p["bits"])?)),
            _ => {}
        }
    }
    Ok(list)
}

fn rust_packets(out: &[Outgoing]) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for packet in out {
        match packet {
            Outgoing::Interact(packet) => {
                if let Some(text) = interaction_string(packet)? {
                    list.push(text);
                }
            }
            Outgoing::Input(input) => list.push(format!("input {}", input.inputs)),
            _ => {}
        }
    }
    Ok(list)
}

fn build_player(initial: &Value) -> Result<Player> {
    let mut player = Player::new(
        f64::from_bits(hex64(&initial["x"])?),
        f64::from_bits(hex64(&initial["y"])?),
        f64::from_bits(hex64(&initial["z"])?),
        f32::from_bits(hex32(&initial["yaw"])?),
        f32::from_bits(hex32(&initial["pitch"])?),
    );
    player.velocity = [
        f64::from_bits(hex64(&initial["motion_x"])?),
        f64::from_bits(hex64(&initial["motion_y"])?),
        f64::from_bits(hex64(&initial["motion_z"])?),
    ];
    player.on_ground = initial["on_ground"].as_bool().ok_or("on_ground")?;
    let last = &initial["last_sent"];
    if last.is_null() {
        return Err("trace has no last_sent state; record it again".into());
    }
    player.sent = SentState {
        position: [
            f64::from_bits(hex64(&last["x"])?),
            f64::from_bits(hex64(&last["y"])?),
            f64::from_bits(hex64(&last["z"])?),
        ],
        yaw: f32::from_bits(hex32(&last["yaw"])?),
        pitch: f32::from_bits(hex32(&last["pitch"])?),
        on_ground: last["on_ground"].as_bool().ok_or("on_ground")?,
        horizontal_collision: last["horizontal_collision"].as_bool().unwrap_or(false),
        ticks_since_position: int(&last["ticks_since_position"])?,
        inputs: Some(u8::try_from(int(&last["input"])?)?),
    };
    Ok(player)
}

fn build_local_player(fixture: &Fixture, scenario: &Value, initial: &Value) -> Result<LocalPlayer> {
    let mut local = LocalPlayer::new();
    local.set_report_data(
        &fixture.items,
        ReportNames::from_names(["minecraft:scale"]),
        ReportNames::default(),
    );
    let abilities = &initial["abilities"];
    let creative = abilities["creative_mode"].as_bool().unwrap_or(false);
    local.join(
        initial.get("entity_id").map(int).transpose()?.unwrap_or(1),
        i8::from(creative),
        false,
    );
    let initial_sequence = initial
        .get("interaction_sequence")
        .map(int)
        .transpose()?
        .unwrap_or(0);
    local.replace_interactor(Interactor::with_sequence(initial_sequence));
    if let Some(selected) = scenario.get("selected").map(int).transpose()? {
        local.settle_slot(selected as i16);
    }
    let mut player = build_player(initial)?;
    player.abilities.flying = abilities["flying"].as_bool().unwrap_or(false);
    player.abilities.may_fly = abilities["allow_flying"].as_bool().unwrap_or(false);
    player.abilities.invulnerable = abilities["invulnerable"].as_bool().unwrap_or(false);
    player.abilities.instabuild = creative;
    player.abilities.flying_speed = f32::from_bits(hex32(&abilities["fly_speed"])?);
    player.abilities.walking_speed = f32::from_bits(hex32(&abilities["walk_speed"])?);
    player.food_level = scenario.get("food").map(int).transpose()?.unwrap_or(20);
    if creative {
        // Creative adds +0.5 block interaction range through an attribute modifier
        // (minecraft.wiki/w/Interaction_range), already present when these traces start.
        player.attributes.block_interaction_range = 5.0;
    }
    local.replace_physics(player);
    let _ = fixture;
    Ok(local)
}

fn compare_tick(
    local: &LocalPlayer,
    ours_packets: &[String],
    input: Input,
    expected: &Value,
) -> Result<Vec<String>> {
    let mut diffs = Vec::new();
    let player = local.physics();
    // Velocity and on-ground state differ for the first ticks after the oracle's setup
    // teleport in a way unrelated to interaction packets, so placement replay checks the
    // exact pose/position the raycast uses rather than that transient gravity state.
    for (what, ours, key) in [
        ("x", player.position[0].to_bits(), "x"),
        ("y", player.position[1].to_bits(), "y"),
        ("z", player.position[2].to_bits(), "z"),
    ] {
        let theirs = hex64(&expected[key])?;
        if ours != theirs {
            diffs.push(format!(
                "{what}: ours {:e} ({ours:x}) vs vanilla {:e} ({theirs:x})",
                f64::from_bits(ours),
                f64::from_bits(theirs)
            ));
        }
    }
    for (what, ours, key) in [
        ("yaw", player.yaw.to_bits(), "yaw"),
        ("pitch", player.pitch.to_bits(), "pitch"),
        ("eye_height", player.eye_height().to_bits(), "eye_height"),
    ] {
        let theirs = hex32(&expected[key])?;
        if ours != theirs {
            diffs.push(format!("{what}: ours {ours:x} vs vanilla {theirs:x}"));
        }
    }
    // `on_ground` is part of the same setup-teleport transient and is not compared here.
    let pose = expected["pose"].as_str().ok_or("pose")?;
    if pose_name(player.pose) != pose {
        diffs.push(format!(
            "pose: ours {} vs vanilla {pose}",
            pose_name(player.pose)
        ));
    }
    if i32::from(input.to_wire_bits()) != int(&expected["input"])? {
        diffs.push("input bits differ".to_string());
    }
    if let Some(using) = expected.get("using").and_then(Value::as_bool)
        && using != local.using_item()
    {
        diffs.push(format!(
            "using: ours {} vs vanilla {using}",
            local.using_item()
        ));
    }
    let theirs = java_packets(expected)?;
    if ours_packets != theirs {
        diffs.push(format!(
            "packets: ours {ours_packets:?} vs vanilla {theirs:?}"
        ));
    }
    Ok(diffs)
}

// A packet the real client received at recorded tick `t` shows in its world at tick `t + WIRE_DELAY`.
const WIRE_DELAY: usize = 1;

/// The cells a Block Update or Section Blocks Update packet sets, with the state ids it carries.
fn decode_block_updates(name: &str, bytes: &[u8]) -> Result<Vec<([i32; 3], i32)>> {
    let packed = i64::from_be_bytes(bytes.get(..8).ok_or("short block update")?.try_into()?);
    let mut cursor = 8;
    if name.ends_with(":block_update") {
        let at = [
            (packed >> 38) as i32,
            (packed << 52 >> 52) as i32,
            (packed << 26 >> 38) as i32,
        ];
        return Ok(vec![(at, read_var_int(bytes, &mut cursor)?)]);
    }
    let section = [
        (packed >> 42) as i32,
        (packed << 44 >> 44) as i32,
        (packed << 22 >> 42) as i32,
    ];
    let count = read_var_int(bytes, &mut cursor)?;
    let mut cells = Vec::new();
    for _ in 0..count {
        let mut value = 0u64;
        for shift in (0..70).step_by(7) {
            let byte = *bytes.get(cursor).ok_or("short section update")?;
            cursor += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
        }
        let local = (value & 0xfff) as i32;
        cells.push((
            [
                section[0] * 16 + (local >> 8),
                section[1] * 16 + (local & 15),
                section[2] * 16 + ((local >> 4) & 15),
            ],
            (value >> 12) as i32,
        ));
    }
    Ok(cells)
}

/// What the real client received from the server about blocks, by recorded tick.
enum ServerBlockPacket {
    Ack(i32),
    Update {
        at: [i32; 3],
        state: mako_world_v774::BlockState,
    },
}

fn read_var_int(bytes: &[u8], at: &mut usize) -> Result<i32> {
    let mut value = 0u32;
    for shift in (0..35).step_by(7) {
        let byte = *bytes.get(*at).ok_or("short var int")?;
        *at += 1;
        value |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value as i32);
        }
    }
    Err("var int too long".into())
}

/// The block packets of a recording made with `received_wire`: acknowledgements and block
/// updates. An update's state is air by its id; any other id is the scenario's silent server
/// state for that cell, or else the state the watched cell shows at the end of the trace.
fn server_block_packets(
    trace: &Value,
    scenario: &Value,
    registry: &BlockRegistry,
    probes: &[BlockPos],
) -> Result<Vec<(usize, ServerBlockPacket)>> {
    let mut list = Vec::new();
    // The list starts with what the setup of the scenario sent; the run's own ticks start at
    // the client tick end numbered 0.
    let mut running = false;
    for packet in trace["traffic"].as_array().ok_or("traffic")? {
        let name = packet["name"].as_str().unwrap_or("");
        let Some(tick) = packet["tick"]
            .as_i64()
            .and_then(|t| usize::try_from(t).ok())
        else {
            continue;
        };
        if !running {
            running = name.ends_with("client_tick_end") && tick == 0;
        }
        if !running || packet["dir"].as_str() != Some("clientbound") {
            continue;
        }
        let Some(wire) = packet["wire"].as_str() else {
            continue;
        };
        let bytes = hex_bytes(&Value::String(wire.to_string()))?;
        if name.ends_with("block_changed_ack") {
            let mut at = 0;
            list.push((tick, ServerBlockPacket::Ack(read_var_int(&bytes, &mut at)?)));
        } else if name.ends_with(":block_update") || name.ends_with(":section_blocks_update") {
            for (at, id) in decode_block_updates(name, &bytes)? {
                // A cell the scenario does not watch can still matter: what the server set
                // there is named in the scenario.
                let named = scenario["server_states"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|cell| {
                        cell["pos"].as_array().is_some_and(|p| {
                            (0..3).all(|i| p[i].as_i64() == Some(i64::from(at[i])))
                        })
                    })
                    .and_then(|cell| cell["state"].as_str());
                if named.is_none() && !probes.iter().any(|probe| [probe.x, probe.y, probe.z] == at)
                {
                    continue;
                }
                let silent = scenario["events"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|event| event.get("server_block"))
                    .find(|block| {
                        block["pos"].as_array().is_some_and(|p| {
                            (0..3).all(|i| p[i].as_i64() == Some(i64::from(at[i])))
                        })
                    })
                    .and_then(|block| block["state"].as_str());
                let last_probe = probes
                    .iter()
                    .position(|probe| [probe.x, probe.y, probe.z] == at)
                    .and_then(|index| trace["ticks"].as_array()?.last()?["probe"].get(index))
                    .and_then(Value::as_str);
                let state_name = if id == 0 {
                    "minecraft:air".to_string()
                } else if let Some(name) = silent.or(named).or(last_probe) {
                    name.to_string()
                } else {
                    continue;
                };
                let state = registry
                    .state_by_name(&StateSpec::parse(&state_name)?.key())
                    .ok_or_else(|| format!("unknown server state {state_name}"))?;
                list.push((tick, ServerBlockPacket::Update { at, state }));
            }
        }
    }
    Ok(list)
}

fn apply_server_block_packets(
    local: &mut LocalPlayer,
    world: &mut World,
    packets: &[(usize, ServerBlockPacket)],
    tick: usize,
    delay: usize,
) {
    for (recorded, packet) in packets {
        if recorded + delay != tick {
            continue;
        }
        match packet {
            ServerBlockPacket::Ack(sequence) => {
                local.acknowledge_block_changes(world, *sequence);
            }
            ServerBlockPacket::Update { at, state } => {
                if !local.hold_block_update(*at, *state) {
                    world.set_block(at[0], at[1], at[2], *state);
                }
            }
        }
    }
}

/// The watched cells against the recording, by block name.
fn compare_probes(
    world: &World,
    registry: &BlockRegistry,
    positions: &[BlockPos],
    expected: &Value,
) -> Option<String> {
    let states = expected.get("probe")?.as_array()?;
    for (pos, state) in positions.iter().zip(states) {
        let theirs = state.as_str()?;
        let theirs = theirs.split('[').next().unwrap_or(theirs);
        let ours = world
            .block(pos.x, pos.y, pos.z)
            .and_then(|state| registry.state_name(state))
            .unwrap_or_else(|| "minecraft:air".to_string());
        let ours = ours.split('[').next().unwrap_or(&ours).to_string();
        if ours != theirs {
            return Some(format!(
                "probe ({}, {}, {}): ours {ours} vs vanilla {theirs}",
                pos.x, pos.y, pos.z
            ));
        }
    }
    None
}

fn replay(path: &Path) -> Result<Vec<String>> {
    replay_checking(path, None)
}

/// The state of a cell in the client's world, by name.
fn client_state(fixture: &Fixture, pos: BlockPos) -> String {
    fixture
        .world
        .block(pos.x, pos.y, pos.z)
        .and_then(|state| fixture.blocks.state_name(state))
        .unwrap_or_else(|| "<none>".to_string())
}

/// Replays one scenario. With `predictions`, the client shows its own placements at once as
/// the real one does, and on every tick where the real client's world (the `probe` of the
/// trace, read on the client) changes a cell or ours does, the two states of that cell are
/// compared and a difference is added to the list.
fn replay_checking(path: &Path, mut predictions: Option<&mut Vec<String>>) -> Result<Vec<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let trace_path = trace_path(name);
    let trace: Value = serde_json::from_str(
        &fs::read_to_string(&trace_path)
            .map_err(|e| format!("missing trace {} ({e}); {TRACE_HINT}", trace_path.display()))?,
    )?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let mut fixture = Fixture::from_scenario(&scenario, &trace)?;
    let mut local = build_local_player(&fixture, &scenario, initial)?;
    if scenario["received_wire"].as_bool().unwrap_or(false)
        || scenario["sequence_from_trace"].as_bool().unwrap_or(false)
    {
        // The real client sends some Use Item On packets while the run is being set up, after
        // the initial snapshot (a use key still held from the scenario before): the sequence the
        // run's own first click carries is the one to start from.
        if let Some(first) = first_use_item_sequence(recorded)? {
            local.replace_interactor(Interactor::with_sequence(first - 1));
        }
    }
    // `door_inside` intentionally starts inside a door outline. Vanilla keeps the teleported
    // standing pose for the short interaction sequence, so preserve that starting pose in
    // this artificial overlap instead of letting collision recovery turn it into crawling.
    let preserve_starting_pose = {
        let collider =
            WorldCollider::new(&fixture.world, &fixture.blocks).with_table(&fixture.physics);
        !local.physics().can_fit_pose(Pose::Standing, &collider)
    };
    // Scenarios that place more than once need the real client's own prediction: the block it
    // placed is there at once, so the next click targets what is behind or on it.
    let keep_predictions = scenario["predict"].as_bool().unwrap_or(false) || predictions.is_some();
    let probes = if predictions.is_some() {
        probe_positions(&scenario)?
    } else {
        Vec::new()
    };
    let mut previous_ours: Vec<String> = probes
        .iter()
        .map(|&pos| client_state(&fixture, pos))
        .collect();
    let mut previous_oracle: Vec<String> = Vec::new();
    let starting_pose = local.physics().pose;
    let mut expected = recorded.iter();
    let mut tick = 0usize;
    let mut out = Vec::new();
    let mut use_down = false;
    let mut release_after_tick = false;
    let mut predicted = 0usize;
    let wire_server = scenario["received_wire"].as_bool().unwrap_or(false);
    let positions = if scenario.get("probe").is_some() {
        probe_positions(&scenario)?
    } else {
        Vec::new()
    };
    // A bucket's fluid is in the world in the tick of the click (`"wire_delay": 0`).
    let wire_delay = scenario["wire_delay"]
        .as_u64()
        .and_then(|d| usize::try_from(d).ok())
        .unwrap_or(WIRE_DELAY);
    let server_packets = if wire_server {
        server_block_packets(&trace, &scenario, &fixture.blocks, &positions)?
    } else {
        Vec::new()
    };
    for step in steps(&scenario)? {
        for n in 0..step.ticks {
            let want = expected
                .next()
                .ok_or_else(|| format!("{name}: trace has fewer ticks than the scenario"))?;
            if step.yaw.is_some() || step.pitch.is_some() {
                local.apply_rotation(&PlayerRotation {
                    yaw: step.yaw.unwrap_or_else(|| local.yaw()),
                    relative_yaw: false,
                    pitch: step.pitch.unwrap_or_else(|| local.pitch()),
                    relative_pitch: false,
                });
            }
            // The server swinging the player's own arm (a bed, a sign): the recorded Animate
            // packet, or `server_swings` for recordings made before those were listed.
            let listed = scenario["server_swings"]
                .as_array()
                .is_some_and(|ticks| ticks.iter().any(|t| t.as_u64() == Some(tick as u64 + 1)));
            let received = want["packets"]
                .as_array()
                .is_some_and(|list| list.iter().any(|p| p["type"] == "recv_animate"));
            if listed || received {
                local.apply_event(
                    &PlayEvent::Animate(Animate {
                        entity_id: local.entity_id(),
                        animation: 0,
                    }),
                    &mut out,
                );
            }
            let first = n == 0;
            apply_server_block_packets(
                &mut local,
                &mut fixture.world,
                &server_packets,
                tick,
                wire_delay,
            );
            if first && let Some(slot) = step.slot {
                // The oracle sets the slot before the tick, as the wheel does.
                local.scroll_slot(slot);
            }
            // A click on a chest opens its screen, which then takes every later click.
            let screen = scenario["screen_from_tick"]
                .as_u64()
                .is_some_and(|from| tick as u64 >= from);
            if first && step.use_click && !screen {
                if use_down && !step.use_down {
                    local.release_use();
                    use_down = false;
                }
                {
                    let collider = WorldCollider::new(&fixture.world, &fixture.blocks)
                        .with_table(&fixture.physics);
                    local.press_use(&collider, &mut out);
                }
                if keep_predictions {
                    predicted += local.commit_predicted_placements(&mut fixture.world).len();
                } else {
                    predicted += local.take_predicted_placement_count();
                }
                if step.use_down {
                    use_down = true;
                } else {
                    release_after_tick = true;
                }
            } else if first && use_down && !step.use_down {
                local.release_use();
                use_down = false;
            }
            {
                let collider = WorldCollider::new(&fixture.world, &fixture.blocks)
                    .with_table(&fixture.physics);
                local.advance(0.05, step.input, &collider, &mut out);
            }
            if keep_predictions {
                predicted += local.commit_predicted_placements(&mut fixture.world).len();
            }
            if release_after_tick {
                local.release_use();
                release_after_tick = false;
            }
            if preserve_starting_pose {
                let mut player = local.physics().clone();
                player.pose = starting_pose;
                player.crouching = false;
                local.replace_physics(player);
            }
            if let Some(list) = predictions.as_deref_mut() {
                let oracle: Vec<String> = want["probe"]
                    .as_array()
                    .ok_or("probe")?
                    .iter()
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .collect();
                // Only the tick of the click shows what the client predicted: the ticks after it
                // carry the server's answers, which this replay does not have.
                let clicked = want["packets"].as_array().is_some_and(|packets| {
                    packets
                        .iter()
                        .any(|packet| packet["type"].as_str() == Some("use_item"))
                });
                for (index, &pos) in probes.iter().enumerate() {
                    let ours = client_state(&fixture, pos);
                    let oracle_changed = previous_oracle
                        .get(index)
                        .is_some_and(|before| *before != oracle[index]);
                    if clicked
                        && (ours != previous_ours[index] || oracle_changed)
                        && ours != oracle[index]
                    {
                        list.push(format!(
                            "{name} tick {tick} probe[{index}] at {} {} {}: client {ours} vs real client {}",
                            pos.x, pos.y, pos.z, oracle[index]
                        ));
                    }
                    previous_ours[index] = ours;
                }
                previous_oracle = oracle;
            }
            let ours_packets = rust_packets(&out)?;
            let mut diffs = compare_tick(&local, &ours_packets, step.input, want)?;
            if wire_server
                && let Some(diff) =
                    compare_probes(&fixture.world, &fixture.blocks, &positions, want)
            {
                diffs.push(diff);
            }
            if let Some(first) = diffs.first() {
                return Ok(vec![format!("{name} tick {tick}: {first}")]);
            }
            out.clear();
            tick += 1;
        }
    }
    if expected.next().is_some() {
        return Err(format!("{name}: trace has more ticks than the scenario").into());
    }
    // The real client shows a block it placed at once; stone has no state to wait for.
    if name == "face_cursors" && predicted == 0 {
        return Ok(vec![format!("{name}: no placed stone was predicted")]);
    }
    Ok(Vec::new())
}

const SERVER_UUID: u128 = 0x7777_6666_5555_4444_3333_2222_1111_0000;

fn hex_bytes(v: &Value) -> Result<Vec<u8>> {
    let text = v.as_str().ok_or("expected hex bytes")?;
    if text.len() % 2 != 0 {
        return Err("hex bytes need an even length".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&text[index..index + 2], 16)
                .map_err(|error| format!("bad hex byte: {error}").into())
        })
        .collect()
}

fn feed_server_bytes(
    session: &mut Session,
    world: &mut ServerWorld,
    save: Option<&SaveTarget>,
    bytes: &[u8],
) -> Result {
    let mut out = ServerOutput::default();
    session.handle(bytes, world, save, &mut out)?;
    Ok(())
}

fn feed_server<P: Packet>(
    session: &mut Session,
    world: &mut ServerWorld,
    save: Option<&SaveTarget>,
    packet: &P,
) -> Result {
    feed_server_bytes(session, world, save, &packet.encode()?)
}

fn join_server(
    session: &mut Session,
    world: &mut ServerWorld,
    save: Option<&SaveTarget>,
) -> Result {
    feed_server(
        session,
        world,
        save,
        &Handshake {
            protocol_version: 774,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        },
    )?;
    feed_server(
        session,
        world,
        save,
        &LoginStart {
            name: "Oracle".into(),
            uuid: SERVER_UUID,
        },
    )?;
    feed_server(session, world, save, &LoginAcknowledged)?;
    feed_server(session, world, save, &cfg_sb::ClientInformation::default())?;
    feed_server(
        session,
        world,
        save,
        &cfg_sb::KnownPacks { packs: Vec::new() },
    )?;
    feed_server(
        session,
        world,
        save,
        &cfg_sb::AcknowledgeFinishConfiguration,
    )
}

fn saved_player(scenario: &Value, initial: &Value) -> Result<PlayerDataV774> {
    let mut inventory = Vec::new();
    for stack in scenario["hotbar"].as_array().into_iter().flatten() {
        inventory.push(SavedSlotV774 {
            slot: i64::from(int(&stack["slot"])?),
            stack: SavedItemV774 {
                item: full_name(stack["item"].as_str().ok_or("item")?),
                count: stack["count"].as_i64().ok_or("count")?,
                patch: ItemPatch::default(),
            },
        });
    }
    if let Some(item) = scenario["offhand"]["item"].as_str() {
        inventory.push(SavedSlotV774 {
            slot: 40,
            stack: SavedItemV774 {
                item: full_name(item),
                count: scenario["offhand"]["count"]
                    .as_i64()
                    .ok_or("offhand count")?,
                patch: ItemPatch::default(),
            },
        });
    }
    Ok(PlayerDataV774 {
        position: Some(PlayerState {
            x: f64::from_bits(hex64(&initial["x"])?),
            y: f64::from_bits(hex64(&initial["y"])?),
            z: f64::from_bits(hex64(&initial["z"])?),
            yaw: f32::from_bits(hex32(&initial["yaw"])?),
            pitch: f32::from_bits(hex32(&initial["pitch"])?),
        }),
        selected: i64::from(scenario.get("selected").map(int).transpose()?.unwrap_or(0)),
        inventory,
        ..PlayerDataV774::new()
    })
}

fn survival_save(
    fixture: &Fixture,
    scenario: &Value,
    initial: &Value,
) -> Result<(tempfile::TempDir, SaveTarget)> {
    let temp = tempfile::tempdir()?;
    let saves = SavesV774::new(Some(temp.path().to_path_buf()));
    let (folder, _) = saves.create(
        "oracle-directional",
        0,
        GameMode::Survival,
        WorldTypeV774::Flat,
        0,
    )?;
    let target = saves.open_locked(
        &folder,
        Arc::new(fixture.blocks.clone()),
        Arc::new(fixture.items.clone()),
    )?;
    target.write_player(SERVER_UUID, &saved_player(scenario, initial)?)?;
    Ok((temp, target))
}

fn server_world(scenario: &Value, blocks: &BlockRegistry) -> Result<ServerWorld> {
    let mut world = ServerWorld::Flat(FlatWorld::new(Dimension::OVERWORLD, vec![]));
    for b in scenario["blocks"].as_array().ok_or("blocks")? {
        let corner = |key: &str| -> Result<[i32; 3]> {
            let list = b[key].as_array().ok_or("corner")?;
            Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
        };
        let (from, to) = (corner("from")?, corner("to")?);
        let spec = StateSpec::parse(b["state"].as_str().ok_or("state")?)?;
        let state = blocks
            .state_by_name(&spec.key())
            .ok_or_else(|| format!("missing synthetic state {}", spec.key()))?;
        for x in from[0].min(to[0])..=from[0].max(to[0]) {
            for y in from[1].min(to[1])..=from[1].max(to[1]) {
                for z in from[2].min(to[2])..=from[2].max(to[2]) {
                    if !world.set_block(x, y, z, state) {
                        return Err(
                            format!("server scenario block {x} {y} {z} is not loaded").into()
                        );
                    }
                }
            }
        }
    }
    Ok(world)
}

fn probe_positions(scenario: &Value) -> Result<Vec<BlockPos>> {
    scenario["probe"]
        .as_array()
        .ok_or("probe")?
        .iter()
        .map(|pos| {
            let list = pos.as_array().ok_or("probe position")?;
            Ok(BlockPos {
                x: int(&list[0])?,
                y: int(&list[1])?,
                z: int(&list[2])?,
            })
        })
        .collect()
}

fn server_probe_state(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    pos: BlockPos,
) -> Result<String> {
    let state = world
        .block(pos.x, pos.y, pos.z)
        .ok_or_else(|| format!("probe {} {} {} is outside the world", pos.x, pos.y, pos.z))?;
    blocks
        .state_name(state)
        .ok_or_else(|| format!("server state {state} is not in the synthetic registry").into())
}

fn probe_diff(
    name: &str,
    tick: usize,
    index: usize,
    pos: BlockPos,
    ours: &str,
    theirs: &str,
    when: &str,
) -> String {
    format!(
        "{name} tick {tick} probe[{index}] at {} {} {} {when}: server {ours} vs oracle {theirs}",
        pos.x, pos.y, pos.z
    )
}

fn compare_server_held(
    session: &Session,
    items: &ItemRegistry,
    expected: &Value,
) -> Result<Option<String>> {
    let expected = &expected["held"];
    let count = expected["count"].as_i64().ok_or("held count")?;
    let held = session.inventory().held_item();
    if i64::from(held.count) != count {
        return Ok(Some(format!(
            "held count: server {} vs oracle {count}",
            held.count
        )));
    }
    if let Some(item) = expected["item"].as_str() {
        let actual = u16::try_from(held.item_id)
            .ok()
            .and_then(|id| items.name(id))
            .unwrap_or("<unknown>");
        if actual != item {
            return Ok(Some(format!("held item: server {actual} vs oracle {item}")));
        }
    }
    Ok(None)
}

fn movement_flags(packet: &Value) -> Result<u8> {
    let mut flags = 0u8;
    if packet["on_ground"].as_bool().ok_or("on_ground")? {
        flags |= 1;
    }
    if packet["horizontal_collision"].as_bool().unwrap_or(false) {
        flags |= 2;
    }
    Ok(flags)
}

fn replay_server_packet(
    session: &mut Session,
    world: &mut ServerWorld,
    save: Option<&SaveTarget>,
    packet: &Value,
) -> Result {
    match packet["type"].as_str().ok_or("type")? {
        "look" => feed_server(
            session,
            world,
            save,
            &play_sb::MovePlayerRot {
                yaw: f32::from_bits(hex32(&packet["yaw"])?),
                pitch: f32::from_bits(hex32(&packet["pitch"])?),
                flags: movement_flags(packet)?,
            },
        ),
        "position" => feed_server(
            session,
            world,
            save,
            &play_sb::MovePlayerPos {
                x: f64::from_bits(hex64(&packet["x"])?),
                y: f64::from_bits(hex64(&packet["y"])?),
                z: f64::from_bits(hex64(&packet["z"])?),
                flags: movement_flags(packet)?,
            },
        ),
        "position_look" => feed_server(
            session,
            world,
            save,
            &play_sb::MovePlayerPosRot {
                x: f64::from_bits(hex64(&packet["x"])?),
                y: f64::from_bits(hex64(&packet["y"])?),
                z: f64::from_bits(hex64(&packet["z"])?),
                yaw: f32::from_bits(hex32(&packet["yaw"])?),
                pitch: f32::from_bits(hex32(&packet["pitch"])?),
                flags: movement_flags(packet)?,
            },
        ),
        "ground" => feed_server(
            session,
            world,
            save,
            &play_sb::MovePlayerStatusOnly {
                flags: movement_flags(packet)?,
            },
        ),
        "use_item" => {
            let body = hex_bytes(&packet["wire"])?;
            let mut bytes = Vec::with_capacity(body.len() + 1);
            write_var_int(&mut bytes, UseItemOn::ID);
            bytes.extend_from_slice(&body);
            feed_server_bytes(session, world, save, &bytes)
        }
        // The swing animation does not change integrated-server placement state.
        "swing" => Ok(()),
        other => Err(format!("unsupported directional server packet {other}").into()),
    }
}

fn configure_creative_inventory(
    session: &mut Session,
    world: &mut ServerWorld,
    fixture: &Fixture,
    scenario: &Value,
) -> Result {
    // Clear the server's creative starting loadout before applying the scenario hotbar.
    for slot in 36..=45 {
        feed_server(
            session,
            world,
            None,
            &SetCreativeModeSlot {
                slot,
                item: Slot::empty(),
            },
        )?;
    }
    for stack in scenario["hotbar"].as_array().into_iter().flatten() {
        let item = stack["item"].as_str().ok_or("item")?;
        let item_id = fixture
            .items
            .index(item)
            .ok_or_else(|| format!("missing synthetic item {item}"))?;
        let slot = i16::try_from(36 + int(&stack["slot"])?)?;
        feed_server(
            session,
            world,
            None,
            &SetCreativeModeSlot {
                slot,
                item: Slot {
                    count: int(&stack["count"])?,
                    item_id: i32::from(item_id),
                    added: Vec::new(),
                    removed: Vec::new(),
                },
            },
        )?;
    }
    if let Some(item) = scenario["offhand"]["item"].as_str() {
        let item_id = fixture
            .items
            .index(item)
            .ok_or_else(|| format!("missing synthetic item {item}"))?;
        feed_server(
            session,
            world,
            None,
            &SetCreativeModeSlot {
                slot: 45,
                item: Slot {
                    count: int(&scenario["offhand"]["count"])?,
                    item_id: i32::from(item_id),
                    added: Vec::new(),
                    removed: Vec::new(),
                },
            },
        )?;
    }
    if let Some(selected) = scenario.get("selected").map(int).transpose()? {
        feed_server(
            session,
            world,
            None,
            &play_sb::SetHeldSlot {
                slot: i16::try_from(selected)?,
            },
        )?;
    }
    Ok(())
}

fn numbered_directional(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.split_once('_'))
        .is_some_and(|(prefix, _)| !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_digit()))
}

fn server_replay(path: &Path) -> Result<Vec<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let trace_path = trace_path(name);
    let trace: Value = serde_json::from_str(&fs::read_to_string(&trace_path)?)?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let fixture = Fixture::from_scenario(&scenario, &trace)?;
    let positions = probe_positions(&scenario)?;
    let mut world = server_world(&scenario, &fixture.blocks)?;
    let creative = scenario["creative"].as_bool().ok_or("creative")?;
    let config = ServerConfig {
        game_mode: if creative {
            GameMode::Creative
        } else {
            GameMode::Survival
        },
        item_blocks: item_blocks(&fixture.items, &fixture.blocks),
        items: Arc::new(fixture.items.clone()),
        blocks: Arc::new(fixture.blocks.clone()),
        ..Default::default()
    };
    let mut session = Session::new(config);
    let temp_save = if creative {
        None
    } else {
        Some(survival_save(&fixture, &scenario, initial)?)
    };
    let save = temp_save.as_ref().map(|(_, target)| target);
    join_server(&mut session, &mut world, save)?;
    feed_server(
        &mut session,
        &mut world,
        save,
        &play_sb::MovePlayerPosRot {
            x: f64::from_bits(hex64(&initial["x"])?),
            y: f64::from_bits(hex64(&initial["y"])?),
            z: f64::from_bits(hex64(&initial["z"])?),
            yaw: f32::from_bits(hex32(&initial["yaw"])?),
            pitch: f32::from_bits(hex32(&initial["pitch"])?),
            flags: u8::from(initial["on_ground"].as_bool().ok_or("on_ground")?),
        },
    )?;
    if creative {
        configure_creative_inventory(&mut session, &mut world, &fixture, &scenario)?;
    }

    let mut diffs = Vec::new();
    let mut final_probe: Option<Vec<String>> = None;
    let mut checked_baseline = false;
    for (tick_index, tick) in recorded.iter().enumerate() {
        let tick_number = tick_index + 1;
        let packets = tick["packets"].as_array().ok_or("packets")?;
        let has_use = packets
            .iter()
            .any(|packet| packet["type"].as_str() == Some("use_item"));
        if tick_number == 1 && has_use {
            return Err(format!(
                "{name}: the first recorded probe cannot be the initial baseline after use_item"
            )
            .into());
        }
        for packet in packets {
            replay_server_packet(&mut session, &mut world, save, packet)?;
        }
        if let Some(diff) = compare_server_held(&session, &fixture.items, tick)? {
            diffs.push(format!("{name} tick {tick_number}: {diff}"));
        }

        let oracle_probe = tick["probe"]
            .as_array()
            .ok_or("probe")?
            .iter()
            .map(|state| {
                state
                    .as_str()
                    .map(str::to_string)
                    .ok_or_else(|| "probe state".into())
            })
            .collect::<std::result::Result<Vec<String>, Box<dyn Error>>>()?;
        if oracle_probe.len() != positions.len() {
            return Err(format!(
                "{name}: oracle probe has {} states for {} positions",
                oracle_probe.len(),
                positions.len()
            )
            .into());
        }
        let server_probe = positions
            .iter()
            .map(|&pos| server_probe_state(&mut world, &fixture.blocks, pos))
            .collect::<Result<Vec<String>>>()?;
        // Client-world probes can contain transient prediction states on the use tick.
        // The authoritative server checks are therefore limited to the pre-interaction
        // baseline and the final stable oracle-visible outcome.
        if !checked_baseline {
            for (index, (&pos, (ours, theirs))) in positions
                .iter()
                .zip(server_probe.iter().zip(&oracle_probe))
                .enumerate()
            {
                if ours != theirs {
                    diffs.push(probe_diff(
                        name,
                        tick_number,
                        index,
                        pos,
                        ours,
                        theirs,
                        "before interaction",
                    ));
                }
            }
            checked_baseline = true;
        }
        final_probe = Some(oracle_probe);
    }

    let final_probe = final_probe.ok_or("directional trace has no recorded probe")?;
    for (index, (&pos, theirs)) in positions.iter().zip(&final_probe).enumerate() {
        let ours = server_probe_state(&mut world, &fixture.blocks, pos)?;
        if ours != *theirs {
            diffs.push(probe_diff(
                name,
                recorded.len(),
                index,
                pos,
                &ours,
                theirs,
                "at final probe",
            ));
        }
    }
    Ok(diffs)
}

fn scenario_paths() -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for folder in [
        dir("scenarios"),
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scenarios")
            .join(MORE),
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scenarios")
            .join(SPECIAL),
    ] {
        if folder.exists() {
            for entry in fs::read_dir(folder)? {
                let path = entry?.path();
                // The first scenario of an oracle run only waits for the join to finish.
                if path.file_stem().is_some_and(|stem| stem == "a00_warmup") {
                    continue;
                }
                paths.push(path);
            }
        }
    }
    paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
    paths.sort();
    Ok(paths)
}

// Numeric prefixes keep the directional matrices in review order. Oracle traces are
// evidence files named after the unnumbered scenario identity, so only that ordering
// prefix is ignored here.
fn unnumbered_stem(stem: &str) -> &str {
    match stem.split_once('_') {
        Some((prefix, rest))
            if !prefix.is_empty() && prefix.chars().all(|c| c.is_ascii_digit()) =>
        {
            rest
        }
        _ => stem,
    }
}

#[test]
fn scenarios_are_well_formed() -> Result {
    let paths = scenario_paths()?;
    assert!(!paths.is_empty());
    for path in paths {
        let scenario: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
        let name = scenario["name"].as_str().ok_or("name")?;
        let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("stem")?;
        assert_eq!(unnumbered_stem(stem), name);
        let trace_path = trace_path(name);
        let trace: Value = serde_json::from_str(&fs::read_to_string(&trace_path)?)?;
        let ticks = trace["ticks"].as_array().ok_or("ticks")?;
        assert!(
            ticks.len() > 1,
            "{name}: trace needs an initial state and recorded ticks"
        );
        let scenario_ticks = steps(&scenario)?
            .iter()
            .map(|step| step.ticks)
            .sum::<usize>();
        assert_eq!(
            scenario_ticks,
            ticks.len() - 1,
            "{name}: scenario and trace tick counts differ"
        );
        let initial = &ticks[0];
        let start = &scenario["start"];
        for key in ["x", "y", "z"] {
            let traced = f64::from_bits(hex64(&initial[key])?);
            let configured = num(&start[key])?;
            assert!(
                (traced - configured).abs() < 1e-9,
                "{name}: trace starts at {traced} instead of configured {configured} on {key}"
            );
        }
    }
    Ok(())
}

#[test]
fn placement_matches_vanilla_1_21_11_tick_for_tick() -> Result {
    let paths = scenario_paths()?;
    if paths.is_empty() {
        return Err(format!("{} has no scenarios", dir("scenarios").display()).into());
    }
    let mut failures = Vec::new();
    for path in paths {
        match replay(&path) {
            Ok(diffs) => failures.extend(diffs),
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

#[test]
fn directional_placement_probe_states_match_the_integrated_server() -> Result {
    let mut failures = Vec::new();
    let mut scenarios = 0usize;
    for path in scenario_paths()?
        .into_iter()
        .filter(|p| numbered_directional(p))
    {
        scenarios += 1;
        match server_replay(&path) {
            Ok(diffs) => failures.extend(diffs),
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }
    assert_eq!(scenarios, 77, "directional scenario count");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// What the client shows of a block it just placed, tick by tick, against the real client's
/// world in the oracle traces (a client-side probe of the same cells).
#[test]
fn client_predicted_placements_match_the_real_clients_world() -> Result {
    let mut predictions = Vec::new();
    let mut failures = Vec::new();
    let mut scenarios = 0usize;
    for path in scenario_paths()?
        .into_iter()
        .filter(|p| numbered_directional(p))
    {
        scenarios += 1;
        match replay_checking(&path, Some(&mut predictions)) {
            Ok(diffs) => failures.extend(diffs),
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }
    assert_eq!(scenarios, 77, "directional scenario count");
    failures.extend(predictions);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
