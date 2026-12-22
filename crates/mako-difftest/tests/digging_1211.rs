use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_client::v774_player::{LocalPlayer, Outgoing};
use mako_physics_v774::{
    Input, InteractionPacket, MovePacket, Player, Pose, SentState, WorldCollider,
};
use mako_protocol::Packet;
use mako_protocol::v774::configuration::{Registry, RegistryEntry};
use mako_protocol::v774::entities::clientbound::{
    AttributeModifier, EntityAttribute, UpdateAttributes, UpdateMobEffect,
};
use mako_protocol::v774::entities::serverbound::PlayerAction;
use mako_protocol::v774::hud::clientbound::PlayerRotation;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::{BlockUpdate, GameEvent};
use mako_protocol::v774::session::PlayEvent;
use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_world_v774::{
    AIR, BiomeSection, BlockRegistry, Column, Dimension, ItemRegistry, LightSection,
    RegistryLookups, ReportNames, Section, World, player_inventory_slot_to_menu_index,
};
use serde_json::{Value, json};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-digging";
const TRACE_HINT: &str = "record it with tools/oracle-1211 (see docs/17-minecraft-1-21-11.md)";
const TICK_SECONDS: f32 = 0.05;
const ABILITY_INVULNERABLE: i8 = 1 << 0;
const ABILITY_FLYING: i8 = 1 << 1;
const ABILITY_MAY_FLY: i8 = 1 << 2;
const ABILITY_INSTABUILD: i8 = 1 << 3;
const GAME_EVENT_CHANGE_GAME_MODE: u8 = 3;
// Integrated-server scenario events are visible to the client on the next tick
// (`gamemode_keeps_suspended` tick 6 after event tick 5).
const EVENT_PACKET_DELAY: usize = 1;

// The synthetic report-data registry order used by `install_report_data`.
const ATTR_MINING_EFFICIENCY: i32 = 0;
const ATTR_SUBMERGED_MINING_SPEED: i32 = 1;
const ATTR_BLOCK_BREAK_SPEED: i32 = 2;
const ATTR_BLOCK_INTERACTION_RANGE: i32 = 3;
const ATTR_ENTITY_INTERACTION_RANGE: i32 = 4;
const EFFECT_HASTE: i32 = 0;
const EFFECT_MINING_FATIGUE: i32 = 1;
const EFFECT_CONDUIT_POWER: i32 = 2;
// A packet the real client received at recorded tick `t` shows in its world at tick `t + WIRE_DELAY`.
const WIRE_DELAY: usize = 1;
const ENCH_EFFICIENCY: i32 = 0;

fn dir(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(SET)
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

fn block_registry() -> Result<BlockRegistry> {
    let report = json!({
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:cobblestone": {"states": [{"id": 1, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 2, "default": true}]},
        "minecraft:hay_block": {"states": [{"id": 3, "default": true}]},
        "minecraft:iron_ore": {"states": [{"id": 4, "default": true}]},
        "minecraft:oak_log": {"states": [{"id": 5, "default": true}]},
        "minecraft:slime_block": {"states": [{"id": 6, "default": true}]},
        "minecraft:stone": {"states": [{"id": 7, "default": true}]},
        "minecraft:water": {"states": [{"id": 8, "default": true, "properties": {"level": "0"}}]},
        "minecraft:bedrock": {"states": [{"id": 9, "default": true}]},
        "minecraft:oak_trapdoor": {"states": [{"id": 10, "default": true,
            "properties": {"facing": "north", "half": "bottom", "open": "false"}}]},
        "minecraft:oak_door": {"states": [{"id": 11, "default": true,
            "properties": {"facing": "north", "hinge": "left", "open": "false", "half": "lower"}}]},
        "minecraft:oak_fence": {"states": [{"id": 12, "default": true}]},
        "minecraft:iron_trapdoor": {"states": [{"id": 13, "default": true,
            "properties": {"facing": "north", "half": "bottom", "open": "false"}}]},
    });
    Ok(BlockRegistry::from_blocks_report(
        report.to_string().as_bytes(),
    )?)
}

fn tool_component(kind: &str, incorrect: &str, speed: f32) -> Value {
    json!({
        "components": {
            "minecraft:tool": {
                "rules": [
                    {"blocks": format!("#minecraft:{incorrect}"), "correct_for_drops": false},
                    {"blocks": format!("#minecraft:mineable/{kind}"), "correct_for_drops": true, "speed": speed},
                ]
            }
        }
    })
}

/// Minimal item report input for the client's own `held_tool` lookup. The tier
/// speeds are the Minecraft Wiki tier table; the interpretation of these tool
/// components is entirely in the production digging code.
fn item_registry() -> Result<ItemRegistry> {
    let mut report = serde_json::Map::new();
    report.insert("minecraft:air".to_string(), json!({"components": {}}));
    for (tier, incorrect, speed) in [
        ("wooden", "incorrect_for_wooden_tool", 2.0),
        ("stone", "incorrect_for_stone_tool", 4.0),
        ("copper", "incorrect_for_copper_tool", 5.0),
        ("iron", "incorrect_for_iron_tool", 6.0),
        ("diamond", "incorrect_for_diamond_tool", 8.0),
        ("netherite", "incorrect_for_netherite_tool", 9.0),
        ("golden", "incorrect_for_gold_tool", 12.0),
    ] {
        report.insert(
            format!("minecraft:{tier}_pickaxe"),
            tool_component("pickaxe", incorrect, speed),
        );
    }
    report.insert(
        "minecraft:wooden_axe".to_string(),
        tool_component("axe", "incorrect_for_wooden_tool", 2.0),
    );
    report.insert(
        "minecraft:wooden_hoe".to_string(),
        tool_component("hoe", "incorrect_for_wooden_tool", 2.0),
    );
    report.insert(
        "minecraft:wooden_shovel".to_string(),
        tool_component("shovel", "incorrect_for_wooden_tool", 2.0),
    );
    report.insert(
        "minecraft:diamond_sword".to_string(),
        json!({"components": {}}),
    );
    Ok(ItemRegistry::from_items_report(
        Value::Object(report).to_string().as_bytes(),
    )?)
}

fn item_lookups(items: &ItemRegistry) -> Result<RegistryLookups> {
    let mut entries = Vec::new();
    for index in 0..items.item_count() {
        let item = items
            .item(u16::try_from(index)?)
            .ok_or("item report index missing")?;
        entries.push(RegistryEntry {
            id: item.name.clone(),
            data: None,
        });
    }
    let registries = vec![
        Registry {
            id: "minecraft:item".to_string(),
            entries,
        },
        Registry {
            id: "minecraft:enchantment".to_string(),
            entries: vec![RegistryEntry {
                id: "minecraft:efficiency".to_string(),
                data: None,
            }],
        },
    ];
    Ok(RegistryLookups::from_registries(&registries, &[])?)
}

fn air_column(dimension: Dimension) -> Column {
    Column {
        sections: vec![Section::Uniform(AIR); dimension.sections()],
        biomes: vec![BiomeSection::Uniform(0); dimension.sections()],
        sky_light: vec![LightSection::Uniform(0); dimension.light_sections()],
        block_light: vec![LightSection::Uniform(0); dimension.light_sections()],
        block_entities: Default::default(),
    }
}

struct OracleWorld {
    world: World,
    registry: BlockRegistry,
}

impl OracleWorld {
    fn from_scenario(scenario: &Value, items: &ItemRegistry) -> Result<Self> {
        let registry = block_registry()?;
        let mut world = World::new(Dimension::OVERWORLD);
        world.registries = item_lookups(items)?;
        for x in -8..=8 {
            for z in -8..=8 {
                world.insert_column(x, z, air_column(Dimension::OVERWORLD));
            }
        }
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let list = b[key].as_array().ok_or("corner")?;
                Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let state_name = b["state"].as_str().ok_or("state")?;
            let state = registry
                .state_by_name(state_name)
                .or_else(|| registry.default_state(state_name))
                .ok_or_else(|| format!("unknown test block state {state_name}"))?;
            for x in from[0].min(to[0])..=from[0].max(to[0]) {
                for y in from[1].min(to[1])..=from[1].max(to[1]) {
                    for z in from[2].min(to[2])..=from[2].max(to[2]) {
                        if !world.set_block(x, y, z, state) {
                            return Err(
                                format!("block {x} {y} {z} is outside the test world").into()
                            );
                        }
                    }
                }
            }
        }
        Ok(Self { world, registry })
    }

    fn collider(&self) -> WorldCollider<'_> {
        WorldCollider::new(&self.world, &self.registry)
    }

    fn remove(&mut self, pos: BlockPos) {
        self.world.set_block(pos.x, pos.y, pos.z, AIR);
    }

    fn block_name(&self, pos: [i32; 3]) -> String {
        let state = self.world.block(pos[0], pos[1], pos[2]).unwrap_or(AIR);
        self.registry
            .state_name(state)
            .unwrap_or_else(|| "minecraft:air".to_string())
    }
}

#[derive(Clone, Copy)]
struct Step {
    ticks: usize,
    input: Input,
    yaw: Option<f32>,
    pitch: Option<f32>,
    attack_held: bool,
    attack_click: bool,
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
                attack_held: keys.contains('L'),
                attack_click: keys.contains('C') || keys.contains('L'),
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
    if let Some(speed) = initial.pointer("/attributes/movement_speed/value") {
        player.attributes.movement_speed = f64::from_bits(hex64(speed)?);
    }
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

fn fill_inventory(world: &mut World, scenario: &Value, items: &ItemRegistry) -> Result<()> {
    for stack in scenario["hotbar"].as_array().into_iter().flatten() {
        let player_slot = int(&stack["slot"])?;
        let menu = player_inventory_slot_to_menu_index(player_slot)
            .ok_or_else(|| format!("bad hotbar slot {player_slot}"))?;
        let item = stack["item"].as_str().ok_or("item")?;
        let item_id = i32::from(
            items
                .index(item)
                .ok_or_else(|| format!("item {item} missing from the test report"))?,
        );
        let mut enchantments = Vec::new();
        for ench in stack["ench"].as_array().into_iter().flatten() {
            match ench["id"].as_str() {
                Some("minecraft:efficiency") => {
                    enchantments.push((ENCH_EFFICIENCY, int(&ench["level"])?));
                }
                Some(other) => return Err(format!("unsupported test enchantment {other}").into()),
                None => return Err("enchantment id missing".into()),
            }
        }
        let added = if enchantments.is_empty() {
            Vec::new()
        } else {
            vec![DataComponent::Enchantments(enchantments)]
        };
        *world
            .inventory
            .player_slots
            .get_mut(menu)
            .ok_or("hotbar menu slot missing")? = Slot {
            count: int(&stack["count"]).unwrap_or(1),
            item_id,
            added,
            removed: Vec::new(),
        };
    }
    Ok(())
}

fn install_report_data(local: &mut LocalPlayer, items: &ItemRegistry) {
    let attributes = ReportNames::from_names([
        "minecraft:mining_efficiency",
        "minecraft:submerged_mining_speed",
        "minecraft:block_break_speed",
        "minecraft:block_interaction_range",
        "minecraft:entity_interaction_range",
    ]);
    let effects = ReportNames::from_names([
        "minecraft:haste",
        "minecraft:mining_fatigue",
        "minecraft:conduit_power",
    ]);
    local.set_report_data(items, attributes, effects);
}

fn initial_attribute(
    id: i32,
    initial: &Value,
    name: &str,
    default: f64,
) -> Result<EntityAttribute> {
    let pointer = format!("/attributes/{name}");
    let Some(attribute) = initial.pointer(&pointer) else {
        return Ok(EntityAttribute {
            id,
            base: default,
            modifiers: Vec::new(),
        });
    };
    let mut modifiers = Vec::new();
    for modifier in attribute["modifiers"].as_array().into_iter().flatten() {
        let operation = match modifier["operation"].as_str() {
            Some("ADD_VALUE") => 0,
            Some("ADD_MULTIPLIED_BASE") => 1,
            Some("ADD_MULTIPLIED_TOTAL") => 2,
            Some(other) => return Err(format!("unsupported attribute operation {other}").into()),
            None => return Err("attribute modifier operation missing".into()),
        };
        modifiers.push(AttributeModifier {
            id: modifier["id"].as_str().ok_or("modifier id")?.to_string(),
            amount: f64::from_bits(hex64(&modifier["amount"])?),
            operation,
        });
    }
    Ok(EntityAttribute {
        id,
        base: f64::from_bits(hex64(&attribute["base"])?),
        modifiers,
    })
}

fn apply_initial_attributes(
    local: &mut LocalPlayer,
    initial: &Value,
    creative: bool,
) -> Result<()> {
    let entity_id = local.entity_id();
    let mut attributes = vec![
        initial_attribute(ATTR_MINING_EFFICIENCY, initial, "mining_efficiency", 0.0)?,
        initial_attribute(
            ATTR_SUBMERGED_MINING_SPEED,
            initial,
            "submerged_mining_speed",
            0.2,
        )?,
        initial_attribute(ATTR_BLOCK_BREAK_SPEED, initial, "block_break_speed", 1.0)?,
    ];
    if creative {
        attributes.extend([
            EntityAttribute {
                id: ATTR_BLOCK_INTERACTION_RANGE,
                base: 5.0,
                modifiers: Vec::new(),
            },
            EntityAttribute {
                id: ATTR_ENTITY_INTERACTION_RANGE,
                base: 5.0,
                modifiers: Vec::new(),
            },
        ]);
    }
    let mut out = Vec::new();
    local.apply_event(
        &PlayEvent::Attributes(UpdateAttributes {
            entity_id,
            attributes,
        }),
        &mut out,
    );
    Ok(())
}

fn apply_scenario_events(
    local: &mut LocalPlayer,
    world: &mut OracleWorld,
    scenario: &Value,
    tick: usize,
    out: &mut Vec<Outgoing>,
) -> Result<()> {
    for event in scenario["events"].as_array().into_iter().flatten() {
        if usize::try_from(int(&event["tick"])?)? + EVENT_PACKET_DELAY != tick {
            continue;
        }
        if let Some(mode) = event.get("gamemode").and_then(Value::as_str) {
            let (mode_id, abilities) = match mode {
                "survival" => (0, 0),
                "creative" => (1, ABILITY_MAY_FLY | ABILITY_INSTABUILD),
                "adventure" => (2, 0),
                "spectator" => (3, ABILITY_INVULNERABLE | ABILITY_FLYING | ABILITY_MAY_FLY),
                other => return Err(format!("unsupported test game mode {other}").into()),
            };
            local.apply_event(
                &PlayEvent::GameEvent(GameEvent {
                    reason: GAME_EVENT_CHANGE_GAME_MODE,
                    value: mode_id as f32,
                }),
                out,
            );
            local.apply_abilities(abilities, 0.05, 0.1);
        }
        if let Some(block) = event.get("server_block")
            && !block["silent"].as_bool().unwrap_or(false)
        {
            let pos = block["pos"].as_array().ok_or("server_block pos")?;
            let pos = BlockPos {
                x: int(&pos[0])?,
                y: int(&pos[1])?,
                z: int(&pos[2])?,
            };
            let state_name = block["state"].as_str().unwrap_or("minecraft:air");
            let state = world
                .registry
                .state_by_name(state_name)
                .ok_or_else(|| format!("unknown server_block state {state_name}"))?;
            let update = BlockUpdate {
                location: pos,
                block_state: state as i32,
            };
            local.apply_event(&PlayEvent::BlockUpdate(update), out);
            world.world.set_block(pos.x, pos.y, pos.z, state);
        }
    }
    Ok(())
}

fn in_server_block_arrival_window(scenario: &Value, tick: usize) -> Result<bool> {
    for event in scenario["events"].as_array().into_iter().flatten() {
        if event
            .get("server_block")
            .is_none_or(|block| block["silent"].as_bool().unwrap_or(false))
        {
            continue;
        }
        let event_tick = usize::try_from(int(&event["tick"])?)?;
        // Integrated-server block updates can arrive one or two ticks after the
        // event because they are queued on a separate server thread. That latency
        // is harness scheduling rather than client behavior, so only those two
        // probe ticks are exempt; the dig state and packets are still compared.
        if (event_tick + EVENT_PACKET_DELAY..=event_tick + EVENT_PACKET_DELAY + 1).contains(&tick) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn apply_scenario_effects(local: &mut LocalPlayer, scenario: &Value) -> Result<()> {
    let entity_id = local.entity_id();
    for effect in scenario["effects"].as_array().into_iter().flatten() {
        let effect_id = match effect["effect"].as_str() {
            Some("minecraft:haste") => EFFECT_HASTE,
            Some("minecraft:mining_fatigue") => EFFECT_MINING_FATIGUE,
            Some("minecraft:conduit_power") => EFFECT_CONDUIT_POWER,
            Some(other) => return Err(format!("unsupported test effect {other}").into()),
            None => return Err("effect id missing".into()),
        };
        let duration = effect
            .get("duration")
            .map(int)
            .transpose()?
            .unwrap_or(1_000_000);
        let mut out = Vec::new();
        local.apply_event(
            &PlayEvent::MobEffect(UpdateMobEffect {
                entity_id,
                effect_id,
                amplifier: int(&effect["amplifier"])?,
                duration,
                flags: 0,
            }),
            &mut out,
        );
    }
    Ok(())
}

fn wire_hex(packet: &PlayerAction) -> Result<String> {
    let mut body = Vec::new();
    packet.encode_body(&mut body)?;
    Ok(body.iter().map(|b| format!("{b:02x}")).collect())
}

fn action_name(status: i32) -> &'static str {
    match status {
        0 => "START_DESTROY_BLOCK",
        1 => "ABORT_DESTROY_BLOCK",
        2 => "STOP_DESTROY_BLOCK",
        3 => "DROP_ALL_ITEMS",
        4 => "DROP_ITEM",
        5 => "RELEASE_USE_ITEM",
        6 => "SWAP_ITEM_WITH_OFFHAND",
        _ => "UNKNOWN",
    }
}

fn dig_text(action: &str, pos: BlockPos, face: i32, sequence: i32) -> Result<String> {
    let wire = wire_hex(&PlayerAction {
        status: match action {
            "START_DESTROY_BLOCK" => 0,
            "ABORT_DESTROY_BLOCK" => 1,
            "STOP_DESTROY_BLOCK" => 2,
            _ => -1,
        },
        location: pos,
        face: face as i8,
        sequence,
    })?;
    Ok(format!(
        "dig {action} {} {} {} f{face} s{sequence} {wire}",
        pos.x, pos.y, pos.z
    ))
}

fn interaction_text(packet: &InteractionPacket) -> Result<Option<String>> {
    Ok(match packet {
        InteractionPacket::Swing(_) => Some("swing".to_string()),
        InteractionPacket::Action(action) => Some(dig_text(
            action_name(action.status),
            action.location,
            i32::from(action.face),
            action.sequence,
        )?),
        _ => None,
    })
}

fn sequence_base(trace: &Value) -> Result<i32> {
    // The oracle records a whole client session, so the first sequence in a scenario
    // depends on the scenarios before it. `interaction_sequence` is the client-side
    // counter at the scenario boundary; the harness starts isolated and compares
    // relative sequence numbers instead.
    int(&trace["ticks"][0]["interaction_sequence"])
}

fn outgoing_packets(out: &[Outgoing]) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for outgoing in out {
        match outgoing {
            Outgoing::Input(input) => list.push(format!("input {}", input.inputs)),
            Outgoing::Move(MovePacket::Pos(p)) => list.push(format!(
                "position {:x} {:x} {:x} {}",
                p.x.to_bits(),
                p.y.to_bits(),
                p.z.to_bits(),
                p.flags
            )),
            Outgoing::Move(MovePacket::PosRot(p)) => list.push(format!(
                "position_look {:x} {:x} {:x} {:x} {:x} {}",
                p.x.to_bits(),
                p.y.to_bits(),
                p.z.to_bits(),
                p.yaw.to_bits(),
                p.pitch.to_bits(),
                p.flags
            )),
            Outgoing::Move(MovePacket::Rot(p)) => list.push(format!(
                "look {:x} {:x} {}",
                p.yaw.to_bits(),
                p.pitch.to_bits(),
                p.flags
            )),
            Outgoing::Move(MovePacket::StatusOnly(p)) => {
                list.push(format!("ground {}", p.flags));
            }
            Outgoing::Interact(interaction) => {
                if let Some(text) = interaction_text(interaction)? {
                    list.push(text);
                }
            }
            _ => {}
        }
    }
    Ok(list)
}

fn java_packets(expected: &Value, sequence_base: i32) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for p in expected["packets"].as_array().ok_or("packets")? {
        let kind = p["type"].as_str().ok_or("type")?;
        let flags = || -> Result<u8> {
            Ok(mako_physics_v774::movement_flags(
                p["on_ground"].as_bool().ok_or("on_ground")?,
                p["horizontal_collision"].as_bool().unwrap_or(false),
            ))
        };
        let bits64 = |key: &str| -> Result<String> { Ok(format!("{:x}", hex64(&p[key])?)) };
        let bits32 = |key: &str| -> Result<String> { Ok(format!("{:x}", hex32(&p[key])?)) };
        match kind {
            "input" => list.push(format!("input {}", int(&p["bits"])?)),
            "position" => list.push(format!(
                "position {} {} {} {}",
                bits64("x")?,
                bits64("y")?,
                bits64("z")?,
                flags()?
            )),
            "position_look" => list.push(format!(
                "position_look {} {} {} {} {} {}",
                bits64("x")?,
                bits64("y")?,
                bits64("z")?,
                bits32("yaw")?,
                bits32("pitch")?,
                flags()?
            )),
            "look" => list.push(format!(
                "look {} {} {}",
                bits32("yaw")?,
                bits32("pitch")?,
                flags()?
            )),
            "ground" => list.push(format!("ground {}", flags()?)),
            "swing" => list.push("swing".to_string()),
            "dig" => {
                let action = p["action"].as_str().ok_or("dig action")?;
                if action == "RELEASE_USE_ITEM" {
                    continue;
                }
                let pos = p["pos"].as_array().ok_or("dig pos")?;
                let raw_sequence = int(&p["sequence"])?;
                let sequence = if raw_sequence == 0 {
                    0
                } else {
                    raw_sequence - sequence_base
                };
                list.push(dig_text(
                    action,
                    BlockPos {
                        x: int(&pos[0])?,
                        y: int(&pos[1])?,
                        z: int(&pos[2])?,
                    },
                    int(&p["face"])?,
                    sequence,
                )?);
            }
            _ => {}
        }
    }
    Ok(list)
}

struct TickObservation<'a> {
    local: &'a LocalPlayer,
    input: Input,
    world: &'a OracleWorld,
    probe_positions: &'a [[i32; 3]],
    compare_probes: bool,
}

fn compare_tick(
    observation: TickObservation<'_>,
    out: &[Outgoing],
    expected: &Value,
    sequence_base: i32,
) -> Result<Vec<String>> {
    let TickObservation {
        local,
        input,
        world,
        probe_positions,
        compare_probes,
    } = observation;
    let player = local.physics();
    let mut diffs = Vec::new();
    for (what, ours, key) in [
        ("x", player.position[0].to_bits(), "x"),
        ("y", player.position[1].to_bits(), "y"),
        ("z", player.position[2].to_bits(), "z"),
        ("motion_x", player.velocity[0].to_bits(), "motion_x"),
        ("motion_y", player.velocity[1].to_bits(), "motion_y"),
        ("motion_z", player.velocity[2].to_bits(), "motion_z"),
    ] {
        let theirs = hex64(&expected[key])?;
        let both_zero = ours << 1 == 0 && theirs << 1 == 0;
        if ours != theirs && !both_zero {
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
    ] {
        let theirs = hex32(&expected[key])?;
        if ours != theirs {
            diffs.push(format!("{what}: ours {ours:x} vs vanilla {theirs:x}"));
        }
    }
    for (what, ours, key) in [
        ("on_ground", player.on_ground, "on_ground"),
        ("sprinting", player.sprinting, "sprinting"),
        (
            "collided_horizontally",
            player.horizontal_collision,
            "collided_horizontally",
        ),
    ] {
        let theirs = expected[key].as_bool().ok_or("flag")?;
        if ours != theirs {
            diffs.push(format!("{what}: ours {ours} vs vanilla {theirs}"));
        }
    }
    if let Some(theirs) = expected.get("creative_mode").and_then(Value::as_bool)
        && player.abilities.instabuild != theirs
    {
        diffs.push(format!(
            "creative mode: ours {} vs vanilla {theirs}",
            player.abilities.instabuild
        ));
    }

    if let Some(theirs) = expected.get("game_mode").and_then(Value::as_str) {
        let ours = match local.game_mode() {
            0 => Some("SURVIVAL"),
            1 => Some("CREATIVE"),
            2 => Some("ADVENTURE"),
            3 => Some("SPECTATOR"),
            _ => None,
        };
        if ours != Some(theirs) {
            diffs.push(format!("game mode: ours {ours:?} vs vanilla {theirs}"));
        }
    }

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

    let active = expected["destroying"].as_bool().ok_or("destroying")?;
    let progress = local.dig_progress();
    if active != local.is_destroying() {
        diffs.push(format!(
            "dig active: ours {} vs vanilla {active}",
            local.is_destroying()
        ));
    }
    let delay = u8::try_from(int(&expected["destroy_delay"])?)?;
    if delay != local.dig_destroy_delay() {
        diffs.push(format!(
            "dig delay: ours {} vs vanilla {delay}",
            local.dig_destroy_delay()
        ));
    }
    if active {
        let pos = expected["destroy_pos"].as_array().ok_or("destroy pos")?;
        let want_pos = BlockPos {
            x: int(&pos[0])?,
            y: int(&pos[1])?,
            z: int(&pos[2])?,
        };
        let want_progress = hex32(&expected["destroy_progress"])?;
        match progress {
            Some((ours_pos, ours_progress)) if ours_pos == want_pos => {
                if ours_progress.to_bits() != want_progress {
                    diffs.push(format!(
                        "dig progress: ours {:x} vs vanilla {want_progress:x}",
                        ours_progress.to_bits()
                    ));
                }
            }
            other => diffs.push(format!(
                "dig target: ours {other:?} vs vanilla {want_pos:?}"
            )),
        }
    }

    if compare_probes && let Some(states) = expected.get("probe").and_then(Value::as_array) {
        for (pos, state) in probe_positions.iter().zip(states) {
            let theirs = state.as_str().ok_or("probe state")?;
            let theirs = theirs.split('[').next().unwrap_or(theirs);
            let ours_name = world.block_name(*pos);
            let ours_name = ours_name.split('[').next().unwrap_or(&ours_name);
            if ours_name != theirs {
                diffs.push(format!(
                    "probe {pos:?}: ours {ours_name} vs vanilla {theirs}"
                ));
            }
        }
    }

    let ours = outgoing_packets(out)?;
    let theirs = java_packets(expected, sequence_base)?;
    if ours != theirs {
        diffs.push(format!("packets: ours {ours:?} vs vanilla {theirs:?}"));
    }
    Ok(diffs)
}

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

fn hex_to_bytes(text: &str) -> Result<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|i| {
            Ok(u8::from_str_radix(
                text.get(i..i + 2).ok_or("odd hex")?,
                16,
            )?)
        })
        .collect()
}

/// The block packets of a recording made with `received_wire`: acknowledgements (sequence
/// moved to the harness's numbering) and block updates (the state as its name in the test
/// registry: air by its id, any other id is the scenario's silent server state for that cell).
fn server_block_packets(
    trace: &Value,
    scenario: &Value,
    registry: &BlockRegistry,
    probes: &[[i32; 3]],
    sequence_base: i32,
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
        let bytes = match packet["wire"].as_str() {
            Some(wire) => hex_to_bytes(wire)?,
            None => continue,
        };
        if name.ends_with("block_changed_ack") {
            let mut at = 0;
            list.push((
                tick,
                ServerBlockPacket::Ack(read_var_int(&bytes, &mut at)? - sequence_base),
            ));
        } else if name.ends_with(":block_update") || name.ends_with(":section_blocks_update") {
            for (at, id) in decode_block_updates(name, &bytes)? {
                if !probes.contains(&at) {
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
                    .position(|probe| *probe == at)
                    .and_then(|index| trace["ticks"].as_array()?.last()?["probe"].get(index))
                    .and_then(Value::as_str);
                let state_name = if id == 0 {
                    "minecraft:air".to_string()
                } else if let Some(name) = silent.or(last_probe) {
                    name.split('[').next().unwrap_or(name).to_string()
                } else {
                    // A cell the scenario does not watch.
                    continue;
                };
                let state = registry
                    .state_by_name(&state_name)
                    .ok_or_else(|| format!("unknown server state {state_name}"))?;
                list.push((tick, ServerBlockPacket::Update { at, state }));
            }
        }
    }
    Ok(list)
}

fn apply_server_block_packets(
    local: &mut LocalPlayer,
    world: &mut OracleWorld,
    packets: &[(usize, ServerBlockPacket)],
    tick: usize,
) {
    for (recorded, packet) in packets {
        if recorded + WIRE_DELAY != tick {
            continue;
        }
        match packet {
            ServerBlockPacket::Ack(sequence) => {
                local.acknowledge_block_changes(&mut world.world, *sequence);
            }
            ServerBlockPacket::Update { at, state } => {
                if !local.hold_block_update(*at, *state) {
                    world.world.set_block(at[0], at[1], at[2], *state);
                }
            }
        }
    }
}

fn apply_server_breaks(out: &[Outgoing], immediate: Option<BlockPos>, world: &mut OracleWorld) {
    for action in out.iter().filter_map(|packet| match packet {
        Outgoing::Interact(InteractionPacket::Action(action)) => Some(action),
        _ => None,
    }) {
        if action.status == 2 || action.status == 0 && immediate == Some(action.location) {
            world.remove(action.location);
        }
    }
}

fn replay(path: &Path) -> Result<Vec<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let trace_path = dir("traces").join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(
        &fs::read_to_string(&trace_path)
            .map_err(|e| format!("missing trace {} ({e}); {TRACE_HINT}", trace_path.display()))?,
    )?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let items = item_registry()?;
    let mut world = OracleWorld::from_scenario(&scenario, &items)?;
    fill_inventory(&mut world.world, &scenario, &items)?;

    let creative = scenario["creative"].as_bool().unwrap_or(false);
    let mut player = build_player(initial)?;
    if creative {
        player.abilities.instabuild = true;
        player.attributes.block_interaction_range = 5.0;
        player.attributes.entity_interaction_range = 5.0;
    }
    let entity_id = initial.get("entity_id").map(int).transpose()?.unwrap_or(1);
    let mut local = LocalPlayer::new();
    local.join(entity_id, if creative { 1 } else { 0 }, false);
    install_report_data(&mut local, &items);
    local.replace_physics(player);
    if creative {
        local.apply_abilities(ABILITY_INSTABUILD, 0.05, 0.1);
    }
    apply_initial_attributes(&mut local, initial, creative)?;
    apply_scenario_effects(&mut local, &scenario)?;

    let mut probe_positions = Vec::new();
    for pos in scenario["probe"].as_array().into_iter().flatten() {
        let pos = pos.as_array().ok_or("probe position")?;
        probe_positions.push([int(&pos[0])?, int(&pos[1])?, int(&pos[2])?]);
    }
    let sequence_base = sequence_base(&trace)?;
    let wire_server = scenario["received_wire"].as_bool().unwrap_or(false);
    let server_packets = if wire_server {
        server_block_packets(
            &trace,
            &scenario,
            &world.registry,
            &probe_positions,
            sequence_base,
        )?
    } else {
        Vec::new()
    };
    let mut expected = recorded.iter();
    let mut tick = 0usize;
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
            let first = n == 0;
            let click = step.attack_click && first;
            let mut out = Vec::new();
            apply_scenario_events(&mut local, &mut world, &scenario, tick, &mut out)?;
            apply_server_block_packets(&mut local, &mut world, &server_packets, tick);
            let compare_probes = !in_server_block_arrival_window(&scenario, tick)?;
            let immediate = {
                let collider = world.collider();
                (step.attack_held || click)
                    .then(|| local.immediate_break_target(&collider))
                    .flatten()
            };
            if click {
                let collider = world.collider();
                local.press_attack(&collider, std::iter::empty(), &mut out);
            }
            if !step.attack_held {
                local.release_attack(&mut out);
            }
            {
                let collider = world.collider();
                local.advance(TICK_SECONDS, step.input, &collider, &mut out);
            }
            if wire_server {
                local.commit_predicted_placements(&mut world.world);
            } else {
                local.take_predicted_placement_count();
                apply_server_breaks(&out, immediate, &mut world);
            }

            let diffs = compare_tick(
                TickObservation {
                    local: &local,
                    input: step.input,
                    world: &world,
                    probe_positions: &probe_positions,
                    compare_probes,
                },
                &out,
                want,
                sequence_base,
            )?;
            if let Some(first) = diffs.first() {
                return Ok(vec![format!("{name} tick {tick}: {first}")]);
            }
            tick += 1;
        }
    }
    if expected.next().is_some() {
        return Err(format!("{name}: trace has more ticks than the scenario").into());
    }
    Ok(Vec::new())
}

fn scenario_paths() -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir("scenarios"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
    paths.sort();
    Ok(paths)
}

#[test]
fn digging_matches_vanilla_1_21_11_tick_for_tick() -> Result {
    let paths = scenario_paths()?
        .into_iter()
        .filter(|path| !path.file_stem().is_some_and(|s| s == "00_warmup"))
        .collect::<Vec<_>>();
    if paths.is_empty() {
        return Err(format!("{} has no behavior scenarios", dir("scenarios").display()).into());
    }
    let mut failures = Vec::new();
    for path in paths {
        failures.extend(replay(&path).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    assert!(
        failures.is_empty(),
        "first mismatch per scenario:\n{}",
        failures.join("\n")
    );
    Ok(())
}
