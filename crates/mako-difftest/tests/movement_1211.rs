use mako_world_v774::registry::holds_water;
use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_integrated_server::v774::{HURT_MOTION, Vitals, fall_damage_scale, resets_fall};
use mako_physics_v774::{
    Aabb, BlockKind, BlockPhysics, CollisionWorld, EntityUse, EntityUseState, FluidState, Input,
    InteractionPacket, Interactor, ItemCooldowns, ItemUser, MAIN_HAND, MovePacket, OFF_HAND,
    PickTarget, Player, Pose, Pusher, SentState, SpinTarget, StairShape, TRIDENT_MIN_HOLD_TICKS,
    TickOutput, UseAction, UseContext, UseEffects, UseKey, attack_knocks_back, entity_hit_point,
    movement_flags, pick_entity, raycast_pick_block, shield_blocks, sprint_change, view_vector,
};
use mako_protocol::Packet;
use mako_protocol::v774::entities::clientbound::SetEntityMotion;
use mako_protocol::v774::entities::serverbound::{
    COMMAND_START_SPRINTING, COMMAND_STOP_SPRINTING, Interact, PlayerCommand,
};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::play::clientbound::Explosion;
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const TRACE_HINT: &str = "record it with tools/oracle-1211 (see docs/17-minecraft-1-21-11.md)";

/// Scenario sets replayed here: movement, combat (attack clicks, slot changes, knockback) and
/// item use while moving (eat, drink, bow, crossbow, shield, spyglass, trident), and effects
/// (speed, slowness, jump boost, levitation, slow falling, blindness), and shields (raise
/// delay, off hand, blocked and unblocked hits, axe cooldown), right clicks on entities, and
/// entity pushing, elytra gliding with firework rockets, Riptide tridents, and swimming and
/// crawling.
const SETS: &[&str] = &[
    "1.21.11",
    "1.21.11-combat",
    "1.21.11-use",
    "1.21.11-effects",
    "1.21.11-shield",
    "1.21.11-interact",
    "1.21.11-push",
    "1.21.11-elytra",
    "1.21.11-elytra-more",
    "1.21.11-riptide",
    "1.21.11-riptide-rain",
    "1.21.11-creative-flight",
    "1.21.11-swim",
    "1.21.11-swim-more",
    "1.21.11-flow",
    "1.21.11-poses",
    "1.21.11-eye",
    "1.21.11-climb",
    "1.21.11-stairs",
    "1.21.11-terrain",
    "1.21.11-fall",
    "1.21.11-commands",
    "1.21.11-trident",
    "1.21.11-explode",
    "1.21.11-blocks",
    "1.21.11-crawl",
    "1.21.11-scale",
    "1.21.11-explode-after",
    "1.21.11-freeze",
    "1.21.11-lava",
    "1.21.11-dimension-lava",
    "1.21.11-lava-more",
    "1.21.11-freeze-more",
    "1.21.11-freeze-edge",
    "1.21.11-dimension-lava-more",
    "1.21.11-sneak-edge",
];

/// Ticks a shield needs to be held before it blocks (`blocks_attacks` block delay 0.25 s).
const SHIELD_BLOCK_DELAY: u32 = 5;

/// The shield cooldown an axe hit causes (5 seconds), from the server's Cooldown packet.
const SHIELD_DISABLE_TICKS: i32 = 100;

fn dir(kind: &str, set: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(kind).join(set)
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

fn physics_of(state: &str) -> Result<BlockPhysics> {
    let (name, props) = match state.split_once('[') {
        Some((name, rest)) => (name, rest.trim_end_matches(']')),
        None => (state, ""),
    };
    let short = name
        .strip_prefix("minecraft:")
        .ok_or("state needs minecraft:")?;
    let prop = |key: &str| {
        props
            .split(',')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
    };
    let kind = |kind| BlockPhysics {
        kind,
        ..BlockPhysics::AIR
    };
    let solid = |kind, friction, speed_factor, jump_factor| BlockPhysics {
        kind,
        friction,
        speed_factor,
        jump_factor,
    };
    Ok(match short {
        "air" => BlockPhysics::AIR,
        "stone" | "obsidian" => BlockPhysics::SOLID,
        "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass" | "tube_coral" | "sea_pickle" => {
            kind(BlockKind::Passable)
        }
        "water" => kind(BlockKind::Water),
        "bubble_column" => kind(if prop("drag") == Some("true") {
            BlockKind::BubbleColumnDown
        } else {
            BlockKind::BubbleColumnUp
        }),
        "magma_block" => BlockPhysics::SOLID,
        "lava" => kind(BlockKind::Lava),
        "cobweb" => kind(BlockKind::Cobweb),
        "powder_snow" => kind(BlockKind::PowderSnow),
        "ladder" => kind(match prop("facing") {
            Some("south") => BlockKind::LadderSouth,
            Some("east") => BlockKind::LadderEast,
            Some("west") => BlockKind::LadderWest,
            _ => BlockKind::LadderNorth,
        }),
        "vine" => kind(BlockKind::Climbable),
        "ice" => solid(BlockKind::Ice, 0.98, 1.0, 1.0),
        "packed_ice" => solid(BlockKind::PackedIce, 0.98, 1.0, 1.0),
        "blue_ice" => solid(BlockKind::BlueIce, 0.989, 1.0, 1.0),
        "soul_sand" => solid(BlockKind::SoulSand, 0.6, 0.4, 1.0),
        "honey_block" => solid(BlockKind::Honey, 0.6, 0.4, 0.5),
        "slime_block" => solid(BlockKind::Slime, 0.8, 1.0, 1.0),
        "stone_slab" => BlockPhysics {
            kind: match prop("type") {
                Some("double") => BlockKind::Solid,
                Some("top") => BlockKind::SlabTop,
                _ => BlockKind::SlabBottom,
            },
            ..BlockPhysics::SOLID
        },
        "hay_block" => BlockPhysics::SOLID,
        "snow" => kind(BlockKind::SnowLayer(
            prop("layers").ok_or("snow layers")?.parse()?,
        )),
        "oak_fence" => {
            let joined = |key: &str, bit: u8| if prop(key) == Some("true") { bit } else { 0 };
            let arms =
                joined("north", 1) | joined("east", 2) | joined("south", 4) | joined("west", 8);
            solid(
                if arms == 0 {
                    BlockKind::Fence
                } else {
                    BlockKind::FenceArms(arms)
                },
                0.6,
                1.0,
                1.0,
            )
        }
        "cobblestone_wall" => solid(BlockKind::Wall, 0.6, 1.0, 1.0),
        "stone_stairs" | "oak_stairs" => BlockPhysics {
            kind: BlockKind::Stairs(
                StairShape::from_properties(
                    prop("facing").ok_or("stairs facing")?,
                    prop("half").ok_or("stairs half")?,
                    prop("shape").ok_or("stairs shape")?,
                )
                .ok_or("stairs state")?,
            ),
            ..BlockPhysics::SOLID
        },
        other => return Err(format!("unsupported block state {other}").into()),
    })
}

struct GridWorld {
    names: HashMap<(i32, i32, i32), String>,
    blocks: HashMap<(i32, i32, i32), BlockPhysics>,
    fluids: HashMap<(i32, i32, i32), FluidState>,
    lavas: HashMap<(i32, i32, i32), FluidState>,
}

/// The water in a block state string: its `level` for `water`, a source for a bubble column.
fn fluid_of(state: &str) -> FluidState {
    let short = state.strip_prefix("minecraft:").unwrap_or(state);
    match short.split_once('[') {
        Some(("water", props)) => {
            let level = props
                .trim_end_matches(']')
                .split(',')
                .filter_map(|p| p.split_once('='))
                .find(|(k, _)| *k == "level")
                .and_then(|(_, v)| v.parse().ok())
                .unwrap_or(0);
            FluidState::from_level(level)
        }
        None if short == "water" => FluidState::SOURCE,
        _ if short.starts_with("bubble_column") => FluidState::SOURCE,
        wet => {
            let (name, props) = wet.unwrap_or((short, ""));
            let props: Vec<(Box<str>, Box<str>)> = props
                .trim_end_matches(']')
                .split(',')
                .filter_map(|p| p.split_once('='))
                .map(|(k, v)| (k.into(), v.into()))
                .collect();
            if holds_water(name, &props) {
                FluidState::SOURCE
            } else {
                FluidState::NONE
            }
        }
    }
}

fn lava_of(state: &str) -> FluidState {
    let short = state.strip_prefix("minecraft:").unwrap_or(state);
    match short.split_once('[') {
        Some(("lava", props)) => {
            let level = props
                .trim_end_matches(']')
                .split(',')
                .filter_map(|p| p.split_once('='))
                .find(|(k, _)| *k == "level")
                .and_then(|(_, v)| v.parse().ok())
                .unwrap_or(0);
            FluidState::from_level(level)
        }
        None if short == "lava" => FluidState::SOURCE,
        _ => FluidState::NONE,
    }
}

impl GridWorld {
    fn from_scenario(scenario: &Value) -> Result<Self> {
        let mut blocks = HashMap::new();
        let mut names = HashMap::new();
        let mut fluids = HashMap::new();
        let mut lavas = HashMap::new();
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let list = b[key].as_array().ok_or("corner")?;
                Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let physics = physics_of(b["state"].as_str().ok_or("state")?)?;
            let fluid = fluid_of(b["state"].as_str().ok_or("state")?);
            let name = b["state"]
                .as_str()
                .and_then(|state| state.split('[').next())
                .ok_or("state")?;
            for x in from[0].min(to[0])..=from[0].max(to[0]) {
                for y in from[1].min(to[1])..=from[1].max(to[1]) {
                    for z in from[2].min(to[2])..=from[2].max(to[2]) {
                        blocks.insert((x, y, z), physics);
                        names.insert((x, y, z), name.to_string());
                        fluids.insert((x, y, z), fluid);
                        lavas.insert((x, y, z), lava_of(b["state"].as_str().ok_or("state")?));
                    }
                }
            }
        }
        Ok(Self {
            names,
            blocks,
            fluids,
            lavas,
        })
    }
}

impl GridWorld {
    /// The block name (no properties) in a cell, `minecraft:air` where nothing was placed.
    fn name_at(&self, x: i32, y: i32, z: i32) -> &str {
        self.names
            .get(&(x, y, z))
            .map_or("minecraft:air", String::as_str)
    }
}

impl CollisionWorld for GridWorld {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.blocks
            .get(&(x, y, z))
            .copied()
            .unwrap_or(BlockPhysics::AIR)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<mako_physics_v774::Aabb>) {
        mako_physics_v774::collision::push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.lavas
            .get(&(x, y, z))
            .copied()
            .unwrap_or(FluidState::NONE)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.fluids
            .get(&(x, y, z))
            .copied()
            .unwrap_or(FluidState::NONE)
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        (-20..=20).contains(&chunk_x) && (-20..=20).contains(&chunk_z)
    }
}

struct Step {
    ticks: usize,
    input: Input,
    yaw: Option<f32>,
    pitch: Option<f32>,
    /// An attack click on the first tick of the step (`L` held or `C`).
    click: bool,
    /// The use key is held (`U`).
    use_down: bool,
    /// A use click on the first tick of the step (`V`, or the first tick of `U`).
    use_click: bool,
    slot: Option<i16>,
    velocity: Option<[f64; 3]>,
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
                click: keys.contains('L') || keys.contains('C'),
                use_down: keys.contains('U'),
                use_click: keys.contains('V') || keys.contains('U'),
                slot: s.get("slot").map(int).transpose()?.map(|v| v as i16),
                velocity: match s.get("velocity").and_then(Value::as_array) {
                    Some(v) => Some([num(&v[0])?, num(&v[1])?, num(&v[2])?]),
                    None => None,
                },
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

fn rust_packets(out: &TickOutput, sprint: Option<bool>, wire: bool) -> Result<Vec<String>> {
    let mut list = Vec::new();
    if out.start_gliding {
        list.push("start_fall_flying".to_string());
    }
    if let Some(input) = out.input_packet {
        list.push(format!("input {}", input.inputs));
    }
    if let Some(start) = sprint {
        let packet = PlayerCommand {
            entity_id: 1,
            action: if start {
                COMMAND_START_SPRINTING
            } else {
                COMMAND_STOP_SPRINTING
            },
            jump_boost: 0,
        };
        let mut body = Vec::new();
        packet.encode_body(&mut body)?;
        let hex: String = body.iter().map(|b| format!("{b:02x}")).collect();
        list.push(format!(
            "{}_sprinting {}",
            if start { "start" } else { "stop" },
            if wire { skip_var_int(&hex)? } else { "" }
        ));
    }
    match out.move_packet {
        Some(MovePacket::Pos(p)) => list.push(format!(
            "position {:x} {:x} {:x} {}",
            p.x.to_bits(),
            p.y.to_bits(),
            p.z.to_bits(),
            p.flags
        )),
        Some(MovePacket::PosRot(p)) => list.push(format!(
            "position_look {:x} {:x} {:x} {:x} {:x} {}",
            p.x.to_bits(),
            p.y.to_bits(),
            p.z.to_bits(),
            p.yaw.to_bits(),
            p.pitch.to_bits(),
            p.flags
        )),
        Some(MovePacket::Rot(p)) => list.push(format!(
            "look {:x} {:x} {}",
            p.yaw.to_bits(),
            p.pitch.to_bits(),
            p.flags
        )),
        Some(MovePacket::StatusOnly(p)) => list.push(format!("ground {}", p.flags)),
        None => {}
    }
    Ok(list)
}

fn java_packets(expected: &Value, exact_use: bool) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for p in expected["packets"].as_array().ok_or("packets")? {
        let kind = p["type"].as_str().ok_or("type")?;
        let flags = || -> Result<u8> {
            Ok(movement_flags(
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
            "use_entity" => {
                let sneak = p["sneak"].as_bool().ok_or("sneak")?;
                match p["wire"].as_str() {
                    Some(wire) => list.push(format!("use_entity {sneak} {}", skip_var_int(wire)?)),
                    None => list.push(format!("use_entity {sneak}")),
                }
            }
            "action" if p["action"].as_str() == Some("START_FALL_FLYING") => {
                list.push("start_fall_flying".to_string())
            }
            "action"
                if matches!(
                    p["action"].as_str(),
                    Some("START_SPRINTING" | "STOP_SPRINTING")
                ) =>
            {
                let start = p["action"].as_str() == Some("START_SPRINTING");
                let body = match p["wire"].as_str() {
                    Some(wire) => skip_var_int(wire)?,
                    None => "",
                };
                list.push(format!(
                    "{}_sprinting {body}",
                    if start { "start" } else { "stop" }
                ))
            }
            "swing" => list.push("swing".to_string()),
            "held_item" => list.push("held_item".to_string()),
            "use" if exact_use => {
                list.push(format!("use {}", p["wire"].as_str().ok_or("use wire")?))
            }
            "use" => list.push("use".to_string()),
            "dig" if p["action"].as_str() == Some("RELEASE_USE_ITEM") => {
                list.push("release".to_string())
            }
            _ => {}
        }
    }
    Ok(list)
}

/// A packet body in hex without its leading VarInt (the entity id, which differs between
/// the oracle and the harness).
fn skip_var_int(hex: &str) -> Result<&str> {
    let mut at = 0;
    loop {
        let byte = u8::from_str_radix(hex.get(at..at + 2).ok_or("short wire")?, 16)?;
        at += 2;
        if byte & 0x80 == 0 {
            return Ok(&hex[at..]);
        }
    }
}

/// An Interact packet as `java_packets` lists it.
fn interact_string(packet: &Interact, wire: bool) -> Result<String> {
    if !wire {
        return Ok(format!("use_entity {}", packet.sneaking));
    }
    let mut body = Vec::new();
    packet.encode_body(&mut body)?;
    let hex: String = body.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "use_entity {} {}",
        packet.sneaking,
        skip_var_int(&hex)?
    ))
}

fn compare_tick(
    player: &Player,
    out: &TickOutput,
    input: Input,
    combat: &Combat,
    sprint: Option<bool>,
    expected: &Value,
) -> Result<Vec<String>> {
    let mut diffs = Vec::new();
    let mut bits = |what: &str, ours: u64, key: &str| -> Result {
        let theirs = hex64(&expected[key])?;
        let both_zero = ours << 1 == 0 && theirs << 1 == 0;
        if ours != theirs && !both_zero {
            diffs.push(format!(
                "{what}: ours {:e} ({ours:x}) vs vanilla {:e} ({theirs:x})",
                f64::from_bits(ours),
                f64::from_bits(theirs)
            ));
        }
        Ok(())
    };
    bits("x", player.position[0].to_bits(), "x")?;
    bits("y", player.position[1].to_bits(), "y")?;
    bits("z", player.position[2].to_bits(), "z")?;
    bits("motion_x", player.velocity[0].to_bits(), "motion_x")?;
    bits("motion_y", player.velocity[1].to_bits(), "motion_y")?;
    bits("motion_z", player.velocity[2].to_bits(), "motion_z")?;
    let mut bits32 = |what: &str, ours: u32, key: &str| -> Result {
        let theirs = hex32(&expected[key])?;
        if ours != theirs {
            diffs.push(format!("{what}: ours {ours:x} vs vanilla {theirs:x}"));
        }
        Ok(())
    };
    bits32("yaw", player.yaw.to_bits(), "yaw")?;
    bits32("pitch", player.pitch.to_bits(), "pitch")?;
    bits32("eye_height", player.eye_height().to_bits(), "eye_height")?;
    // The camera's eased eye height (recorded when the scenario sets "camera_eye").
    if expected.get("camera_eye_height").is_some() {
        bits32(
            "camera_eye_height",
            player.camera_eye_height().to_bits(),
            "camera_eye_height",
        )?;
        bits32(
            "camera_eye_height_old",
            player.camera_eye_height_old().to_bits(),
            "camera_eye_height_old",
        )?;
    }
    let flags = [
        ("on_ground", player.on_ground, "on_ground"),
        ("sprinting", player.sprinting, "sprinting"),
        (
            "collided_horizontally",
            player.horizontal_collision,
            "collided_horizontally",
        ),
    ];
    for (what, ours, key) in flags {
        let theirs = expected[key].as_bool().ok_or("flag")?;
        if ours != theirs {
            diffs.push(format!("{what}: ours {ours} vs vanilla {theirs}"));
        }
    }
    let pose = expected["pose"].as_str().ok_or("pose")?;
    if pose_name(player.pose) != pose {
        diffs.push(format!(
            "pose: ours {} vs vanilla {pose}",
            pose_name(player.pose)
        ));
    }
    if let Some(gliding) = expected.get("fall_flying").and_then(Value::as_bool)
        && gliding != player.fall_flying
    {
        diffs.push(format!(
            "fall_flying: ours {} vs vanilla {gliding}",
            player.fall_flying
        ));
    }
    if i32::from(input.to_wire_bits()) != int(&expected["input"])? {
        diffs.push("input bits differ".to_string());
    }
    if let Some(fall) = expected.get("fall_distance") {
        let ours = player.fall_distance.to_bits();
        let theirs = hex64(fall)?;
        if ours != theirs {
            diffs.push(format!(
                "fall_distance: ours {:e} vs vanilla {:e}",
                f64::from_bits(ours),
                f64::from_bits(theirs)
            ));
        }
    }
    if let Some(using) = expected.get("using").and_then(Value::as_bool)
        && using != combat.user.is_using()
    {
        diffs.push(format!(
            "using: ours {} vs vanilla {using}",
            combat.user.is_using()
        ));
    }
    if let Some(blocking) = expected.get("blocking").and_then(Value::as_bool) {
        if blocking != combat.user.blocking() {
            diffs.push(format!(
                "blocking: ours {} vs vanilla {blocking}",
                combat.user.blocking()
            ));
        }
        let ticks = u32::try_from(int(&expected["use_ticks"])?)?;
        if ticks != combat.user.use_ticks() {
            diffs.push(format!(
                "use_ticks: ours {} vs vanilla {ticks}",
                combat.user.use_ticks()
            ));
        }
        let cooling = expected["cooldown"].as_bool().ok_or("cooldown")?;
        let ours = combat.cooldowns.is_cooling("minecraft:shield");
        if cooling != ours {
            diffs.push(format!("cooldown: ours {ours} vs vanilla {cooling}"));
        }
    }
    let strength = combat.interactor.attack_strength(0.5).to_bits();
    let theirs_strength = hex32(&expected["attack_progress"])?;
    if strength != theirs_strength {
        diffs.push(format!(
            "attack_progress: ours {} vs vanilla {}",
            f32::from_bits(strength),
            f32::from_bits(theirs_strength)
        ));
    }
    let mut ours = combat.sent.clone();
    let wired = expected["packets"].as_array().is_some_and(|list| {
        list.iter()
            .any(|p| p["type"] == "action" && p.get("wire").is_some())
    });
    ours.extend(rust_packets(out, sprint, wired)?);
    let theirs = java_packets(expected, combat.exact_use)?;
    if ours != theirs {
        diffs.push(format!("packets: ours {ours:?} vs vanilla {theirs:?}"));
    }
    Ok(diffs)
}

/// An effect level (amplifier + 1, 0 = none) on the physics player, as the client keeps it.
fn set_effect(player: &mut Player, id: &str, level: u8) {
    let effects = &mut player.effects;
    match id.strip_prefix("minecraft:").unwrap_or(id) {
        "speed" => effects.speed = level,
        "slowness" => effects.slowness = level,
        "jump_boost" => effects.jump_boost = level,
        "levitation" => effects.levitation = level,
        "slow_falling" => effects.slow_falling = level,
        "dolphins_grace" => effects.dolphins_grace = level,
        "blindness" => effects.blindness = level,
        "darkness" => effects.darkness = level,
        _ => {}
    }
}

/// Ticks between an effect change on the oracle's integrated server and the client applying
/// Update or Remove Mob Effect (`levitation_removed`); the attribute update for speed and
/// slowness lands one tick later (`speed_added_while_walking`).
const EFFECT_EVENT_DELAY: usize = 1;
const ATTRIBUTE_EVENT_DELAY: usize = 2;

/// `movement_speed` modifier per level of speed and slowness, float amounts widened to double.
const SPEED_PER_LEVEL: f32 = 0.2;
const SLOWNESS_PER_LEVEL: f32 = -0.15;

/// Scenario events that add or remove an effect, applied when the client would see them.
fn apply_effect_events(scenario: &Value, tick: usize, player: &mut Player) -> Result {
    for event in scenario["events"].as_array().into_iter().flatten() {
        let at = usize::try_from(int(&event["tick"])?)?;
        if at + ATTRIBUTE_EVENT_DELAY == tick {
            player.attributes.movement_speed = movement_speed(player);
        }
        if at + EFFECT_EVENT_DELAY != tick {
            continue;
        }
        if let Some(effect) = event.get("effect") {
            let id = effect["effect"].as_str().ok_or("effect")?;
            let level =
                u8::try_from(effect.get("amplifier").map(int).transpose()?.unwrap_or(0) + 1)?;
            set_effect(player, id, level);
        }
        if let Some(id) = event.get("remove_effect").and_then(Value::as_str) {
            set_effect(player, id, 0);
        }
    }
    Ok(())
}

/// The base walking speed with the speed and slowness modifiers (ADD_MULTIPLIED_TOTAL, speed
/// first like the attribute map's insertion order in `speed_and_slowness`).
fn movement_speed(player: &Player) -> f64 {
    let mut value = f64::from(0.1f32);
    for (level, per_level) in [
        (player.effects.speed, SPEED_PER_LEVEL),
        (player.effects.slowness, SLOWNESS_PER_LEVEL),
    ] {
        if level > 0 {
            value *= 1.0 + f64::from(per_level * f32::from(level));
        }
    }
    value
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
    // A scenario may start inside a low gap, where the real client already crawls.
    player.pose = match initial["pose"].as_str() {
        Some("CROUCHING") => Pose::Crouching,
        Some("SWIMMING") => Pose::Swimming,
        _ => Pose::Standing,
    };
    if let Some(abilities) = initial.get("abilities") {
        player.abilities.may_fly = abilities["allow_flying"].as_bool().unwrap_or(false);
        player.abilities.flying = abilities["flying"].as_bool().unwrap_or(false);
        if let Some(speed) = abilities.get("fly_speed") {
            player.abilities.flying_speed = f32::from_bits(hex32(speed)?);
        }
    }
    if let Some(fall) = initial.get("fall_distance") {
        player.fall_distance = f64::from_bits(hex64(fall)?);
    }
    if let Some(speed) = initial.pointer("/attributes/movement_speed/value") {
        player.attributes.movement_speed = f64::from_bits(hex64(speed)?);
    }
    for effect in initial["effects"].as_array().into_iter().flatten() {
        let id = effect["id"].as_str().ok_or("effect id")?;
        let level = u8::try_from(int(&effect["amplifier"])? + 1)?;
        set_effect(&mut player, id, level);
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

/// Ticks between a held item change and the server's attack speed update reaching the
/// client in the oracle's integrated server (`cd_sword_swap`).
const ATTACK_SPEED_DELAY: usize = 3;

/// Attack speed of the held item for the items the scenarios use: the player's base 4.0 plus
/// the item's modifier (Minecraft Wiki values). The modifier is a float widened to a double,
/// so a sword is 4.0 + (-2.4f) = 1.5999999046, not 1.6; the traces pin those bits.
fn item_attack_speed(item: Option<&str>) -> f64 {
    let modifier: f32 = match item.map(|i| i.strip_prefix("minecraft:").unwrap_or(i)) {
        Some(name) if name.ends_with("_sword") => -2.4,
        Some("iron_axe") => -3.1,
        Some("trident") => -2.9,
        _ => 0.0,
    };
    4.0 + f64::from(modifier)
}

/// What using an item in the scenarios does: its use action, the hunger it fills and the item
/// left in the hand when the server finishes it (Minecraft Wiki values).
struct UseItem {
    action: UseAction,
    nutrition: i32,
    remainder: Option<&'static str>,
}

/// The Riptide level of the trident a scenario's hotbar holds, 0 for none.
fn riptide_level(scenario: &Value) -> Result<u8> {
    for stack in scenario["hotbar"].as_array().into_iter().flatten() {
        for enchantment in stack["ench"].as_array().into_iter().flatten() {
            if enchantment["id"].as_str() == Some("minecraft:riptide") {
                return Ok(u8::try_from(int(&enchantment["level"])?)?);
            }
        }
    }
    Ok(0)
}

/// Durability of a trident (Minecraft Wiki, "Trident"): 250 uses.
const TRIDENT_MAX_DAMAGE: i32 = 250;

/// Whether the trident a scenario's hotbar holds has taken at least max damage - 1 (the
/// client never predicts that last point: no hold, no release).
fn trident_last_point(scenario: &Value) -> Result<bool> {
    for stack in scenario["hotbar"].as_array().into_iter().flatten() {
        if stack["item"].as_str() == Some("minecraft:trident") {
            let damage = stack.get("damage").map(int).transpose()?.unwrap_or(0);
            return Ok(damage >= TRIDENT_MAX_DAMAGE - 1);
        }
    }
    Ok(false)
}

/// Ticks a full attack charge takes at the base attack speed of 4.
const ATTACK_PERIOD_TICKS: f32 = 5.0;

/// Ticks between releasing a trident and the client seeing its slot empty.
const THROW_SLOT_DELAY: usize = 2;

/// Ticks the server takes to finish a consumable with the default `consume_seconds` of 1.6.
const CONSUME_TICKS: u32 = 32;

fn use_item(item: Option<&str>) -> UseItem {
    let food = |nutrition, can_always_eat| UseItem {
        action: UseAction::Consume {
            food: true,
            can_always_eat,
        },
        nutrition,
        remainder: None,
    };
    let other = |action| UseItem {
        action,
        nutrition: 0,
        remainder: None,
    };
    match item.map(|i| i.strip_prefix("minecraft:").unwrap_or(i)) {
        Some("cooked_beef") => food(8, false),
        Some("golden_apple") => food(4, true),
        Some("potion") => UseItem {
            action: UseAction::Consume {
                food: false,
                can_always_eat: false,
            },
            nutrition: 0,
            remainder: Some("minecraft:glass_bottle"),
        },
        Some("firework_rocket") => other(UseAction::Rocket),
        Some("bow") => other(UseAction::Bow),
        Some("crossbow") => other(UseAction::Crossbow { charged: false }),
        Some("shield" | "spyglass" | "trident") => other(UseAction::Hold),
        _ => other(UseAction::None),
    }
}

/// Attack state a scenario drives next to the movement physics.
struct Combat {
    interactor: Interactor,
    targets: Vec<PickTarget>,
    /// Entity type names and feet of `targets`, in the same order.
    target_names: Vec<(String, [f64; 3])>,
    /// The scenario records packet bytes (`wire`).
    wire: bool,
    /// The recording knows its interaction sequence, so Use Item packets are compared byte
    /// for byte: hand, sequence number and the look they carry.
    exact_use: bool,
    hotbar: HashMap<i16, String>,
    held: Option<String>,
    /// Attack speeds waiting for the server round trip: (tick it applies, speed).
    pending_speed: Vec<(usize, f64)>,
    /// Interaction packets sent this tick, in order.
    sent: Vec<String>,
    user: ItemUser,
    /// Ticks the current use has run, to finish consumables like the server.
    use_ticks: u32,
    food_level: i32,
    has_ammo: bool,
    /// A thrown trident leaves the hand: (tick the client sees the empty slot, slot).
    thrown: Option<(usize, i16)>,
    offhand: Option<String>,
    /// The current use runs on the off-hand item.
    using_offhand: bool,
    cooldowns: ItemCooldowns,
    /// The Riptide level of the scenario's trident, 0 for a plain one.
    riptide: u8,
    /// The scenario's trident is down to its last durability point.
    trident_last_point: bool,
    /// Ticks between releasing a trident and the client seeing its slot empty. The server's
    /// tick phase makes it 1 or 2, so a recording that holds the Set Slot packet gives it.
    throw_delay: usize,
    /// Ticks from the emptied slot to the attack speed update of the bare hand: 2 in
    /// `trident_walk`, 1 in the `1.21.11-trident` recordings (`loyalty_1_wall`, `loyalty_3_wall`,
    /// `damage_248`), which hold the Set Slot packet.
    throw_speed_delay: usize,
    /// A returning trident is picked up again: (tick the client sees the slot refilled, slot).
    pickup: Option<(usize, i16)>,
    /// Ticks from the refilled slot to the trident's attack speed reaching the client (the
    /// server's tick phase makes it 2 or 3; read from the recorded attack charge).
    pickup_speed_delay: usize,
    /// Rain falls on the player; the game works this out from the weather packets and the
    /// biome, so the replay takes it from the trace.
    in_rain: bool,
}

impl Combat {
    fn from_scenario(scenario: &Value, sequence: Option<i32>) -> Result<Self> {
        let mut targets = Vec::new();
        let mut target_names = Vec::new();
        for (i, e) in scenario["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let name = match e["type"].as_str().ok_or("entity type")? {
                "player" => "minecraft:player",
                _ => e["name"].as_str().ok_or("entity name")?,
            };
            let size = mako_world_v774::sizes::entity_size(name)
                .ok_or_else(|| format!("no size for {name}"))?;
            target_names.push((
                name.to_string(),
                [num(&e["x"])?, num(&e["y"])?, num(&e["z"])?],
            ));
            targets.push(PickTarget {
                id: 1000 + i as i32,
                bounds: Aabb::from_feet(
                    num(&e["x"])?,
                    num(&e["y"])?,
                    num(&e["z"])?,
                    size.width,
                    size.height,
                ),
            });
        }
        let mut hotbar = HashMap::new();
        for stack in scenario["hotbar"].as_array().into_iter().flatten() {
            hotbar.insert(
                int(&stack["slot"])? as i16,
                stack["item"].as_str().ok_or("item")?.to_string(),
            );
        }
        let selected = scenario.get("selected").map(int).transpose()?.unwrap_or(0) as i16;
        let mut interactor = sequence.map_or_else(Interactor::new, Interactor::with_sequence);
        let _ = interactor.select_slot(selected);
        let held = hotbar.get(&selected).cloned();
        interactor.set_attack_speed(item_attack_speed(held.as_deref()));
        Ok(Self {
            interactor,
            targets,
            target_names,
            wire: scenario["wire"].as_bool().unwrap_or(false),
            exact_use: sequence.is_some() && scenario["wire"].as_bool().unwrap_or(false),
            hotbar,
            held,
            pending_speed: Vec::new(),
            sent: Vec::new(),
            user: ItemUser::new(),
            use_ticks: 0,
            food_level: scenario.get("food").map(int).transpose()?.unwrap_or(20),
            has_ammo: scenario["inventory"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|stack| stack["item"].as_str() == Some("minecraft:arrow")),
            thrown: None,
            using_offhand: false,
            offhand: scenario["offhand"]["item"].as_str().map(str::to_string),
            cooldowns: ItemCooldowns::new(),
            riptide: riptide_level(scenario)?,
            trident_last_point: trident_last_point(scenario)?,
            throw_delay: THROW_SLOT_DELAY,
            throw_speed_delay: THROW_SLOT_DELAY,
            pickup: None,
            pickup_speed_delay: ATTACK_SPEED_DELAY,
            in_rain: false,
        })
    }

    /// What using `item` does; a trident carries the scenario's Riptide level.
    fn action_of(&self, item: Option<&str>) -> UseAction {
        match item {
            Some("minecraft:trident") => UseAction::Trident {
                riptide: self.riptide,
                last_point: self.trident_last_point,
            },
            _ => use_item(item).action,
        }
    }

    /// Starts using `item` if it can start and is not cooling down.
    fn try_start(&mut self, item: Option<&str>, context: UseContext, player: &mut Player) -> bool {
        if !self.action_of(item).starts(context)
            || item.is_some_and(|item| self.cooldowns.is_cooling(item))
        {
            return false;
        }
        let block_delay = (item == Some("minecraft:shield")).then_some(SHIELD_BLOCK_DELAY);
        self.user.start_blocking(UseEffects::DEFAULT, block_delay);
        player.use_effects = UseEffects::DEFAULT;
        self.use_ticks = 0;
        true
    }

    /// An axe hit on the raised shield: the server ends the use and sends the cooldown.
    fn shield_disabled(&mut self) {
        self.user.server_flag(false, UseEffects::DEFAULT);
        self.cooldowns.set("minecraft:shield", SHIELD_DISABLE_TICKS);
    }

    /// Key handling at the start of a tick, before the player moves (vanilla order).
    fn before_tick(
        &mut self,
        tick: usize,
        step: &Step,
        first: bool,
        player: &mut Player,
        world: &GridWorld,
    ) {
        self.sent.clear();
        self.use_key(tick, step, first, player, world);
        if !first {
            return;
        }
        if let Some(slot) = step.slot
            && self.interactor.select_slot(slot).is_some()
        {
            self.sent.push("held_item".to_string());
        }
        if !step.click {
            return;
        }
        let eye = [
            player.position[0],
            player.position[1] + f64::from(player.eye_height()),
            player.position[2],
        ];
        let look = view_vector(player.yaw, player.pitch);
        let block = raycast_pick_block(world, eye, look, player.attributes.block_interaction_range);
        let block_distance = block.as_ref().map(|hit| {
            let d = [
                hit.hit[0] - eye[0],
                hit.hit[1] - eye[1],
                hit.hit[2] - eye[2],
            ];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        });
        let entity = pick_entity(
            eye,
            look,
            player.attributes.entity_interaction_range,
            block_distance,
            self.targets.iter().copied(),
        );
        let strength = self.interactor.attack_strength(0.5);
        let mut packets = Vec::new();
        self.interactor.press_attack(
            entity,
            block.as_ref(),
            step.input.shift,
            player.abilities.instabuild,
            0.0,
            &mut packets,
        );
        for packet in packets {
            match packet {
                InteractionPacket::Attack(p) => {
                    let text = interact_string(&p, self.wire).unwrap_or_default();
                    self.sent.push(text);
                }
                InteractionPacket::Swing(_) => self.sent.push("swing".to_string()),
                _ => {}
            }
        }
        if entity.is_some()
            && attack_knocks_back(
                player.attributes.attack_knockback,
                player.sprinting,
                strength,
            )
        {
            player.slow_after_hit();
        }
    }

    /// The server finishing a meal or drink, then the use key (vanilla `handleKeybinds`).
    fn use_key(
        &mut self,
        tick: usize,
        step: &Step,
        first: bool,
        player: &mut Player,
        world: &GridWorld,
    ) {
        let used = if self.using_offhand {
            self.offhand.as_deref()
        } else {
            self.held.as_deref()
        };
        let item = use_item(used);
        if self.user.is_using()
            && matches!(item.action, UseAction::Consume { .. })
            && self.use_ticks >= CONSUME_TICKS
        {
            self.user.server_flag(false, UseEffects::DEFAULT);
            self.food_level = (self.food_level + item.nutrition).min(20);
            if let Some(remainder) = item.remainder {
                if self.using_offhand {
                    self.offhand = Some(remainder.to_string());
                } else {
                    self.hotbar
                        .insert(self.interactor.selected_slot(), remainder.to_string());
                }
            }
        }
        match self.user.key(step.use_down, first && step.use_click) {
            UseKey::Nothing => {}
            UseKey::Release(_) => {
                self.sent.push("release".to_string());
                let context = UseContext {
                    food_level: self.food_level,
                    instabuild: player.abilities.instabuild,
                    has_ammo: self.has_ammo,
                    wet: player.in_water || self.in_rain,
                };
                let action = self.action_of(self.held.as_deref());
                if let Some(level) = action.riptide_launch(self.use_ticks, context) {
                    player.start_riptide(level, world);
                } else if self.held.as_deref() == Some("minecraft:trident")
                    && self.riptide == 0
                    && self.use_ticks >= TRIDENT_MIN_HOLD_TICKS
                {
                    // The server throws a trident held for at least 10 ticks; the empty slot
                    // reaches the client two ticks later (`trident_walk`).
                    self.thrown = Some((tick + self.throw_delay, self.interactor.selected_slot()));
                }
            }
            UseKey::Use => {
                let held = self.hotbar.get(&self.interactor.selected_slot()).cloned();
                let context = UseContext {
                    food_level: self.food_level,
                    instabuild: player.abilities.instabuild,
                    has_ammo: self.has_ammo,
                    wet: player.in_water || self.in_rain,
                };
                if let Some(target) = self.entity_to_use(player, world) {
                    let offhand = self.offhand.clone();
                    self.use_on_entity(target, [held, offhand], step.input.shift, context, player);
                    return;
                }
                // Main hand first; the off hand gets its own Use Item when the main hand
                // item did not start (`offhand_sword`). Empty hands send nothing (`boat`).
                if let Some(held) = held {
                    self.push_use(MAIN_HAND, player);
                    if self.try_start(Some(held.as_str()), context, player) {
                        self.using_offhand = false;
                        return;
                    }
                    if self.action_of(Some(held.as_str())) == UseAction::Rocket
                        && player.fall_flying
                    {
                        self.sent.push("swing".to_string());
                    }
                }
                if let Some(offhand) = self.offhand.clone() {
                    self.push_use(OFF_HAND, player);
                    self.using_offhand = self.try_start(Some(offhand.as_str()), context, player);
                }
            }
        }
    }

    /// The scenario entity under the crosshair, the hit point relative to its feet and what a
    /// right click does to it, like the client's `entity_to_use`.
    fn entity_to_use(
        &self,
        player: &Player,
        world: &GridWorld,
    ) -> Option<(usize, [f32; 3], EntityUse)> {
        let eye = [
            player.position[0],
            player.position[1] + f64::from(player.eye_height()),
            player.position[2],
        ];
        let look = view_vector(player.yaw, player.pitch);
        let block = raycast_pick_block(world, eye, look, player.attributes.block_interaction_range);
        let block_distance = block.as_ref().map(|hit| {
            let d = [
                hit.hit[0] - eye[0],
                hit.hit[1] - eye[1],
                hit.hit[2] - eye[2],
            ];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
        });
        let hit = pick_entity(
            eye,
            look,
            player.attributes.entity_interaction_range,
            block_distance,
            self.targets.iter().copied(),
        )?;
        let index = self.targets.iter().position(|t| t.id == hit.id)?;
        let bounds = self.targets[index].bounds;
        let length = block_distance.unwrap_or(
            player
                .attributes
                .block_interaction_range
                .max(player.attributes.entity_interaction_range),
        );
        let point = entity_hit_point(eye, look, length, &bounds);
        let (name, feet) = &self.target_names[index];
        let location = [
            (point[0] - feet[0]) as f32,
            (point[1] - feet[1]) as f32,
            (point[2] - feet[2]) as f32,
        ];
        Some((
            index,
            location,
            EntityUse::of_state(name, &EntityUseState::default(), "empty"),
        ))
    }

    /// A Use Item packet for `hand`: its bytes when the recording lets us compare them.
    fn push_use(&mut self, hand: i32, player: &Player) {
        let packet = self.interactor.use_item_in(hand, player.yaw, player.pitch);
        let text = match (self.exact_use, &packet) {
            (true, InteractionPacket::UseItem(p)) => {
                let mut body = Vec::new();
                let _ = p.encode_body(&mut body);
                let hex: String = body.iter().map(|b| format!("{b:02x}")).collect();
                format!("use {hex}")
            }
            _ => "use".to_string(),
        };
        self.sent.push(text);
    }

    /// A right click on an entity: each hand interacts, then uses its item (`hold_zombie`,
    /// `villager`, `armor_stand`).
    fn use_on_entity(
        &mut self,
        (index, location, kind): (usize, [f32; 3], EntityUse),
        items: [Option<String>; 2],
        sneaking: bool,
        context: UseContext,
        player: &mut Player,
    ) {
        let target = self.targets[index].id;
        for (hand, item) in [MAIN_HAND, OFF_HAND].into_iter().zip(items) {
            let (packets, consumed) = self
                .interactor
                .use_on_entity(hand, target, location, sneaking, kind);
            for packet in packets {
                match packet {
                    InteractionPacket::Attack(p) => {
                        let text = interact_string(&p, self.wire).unwrap_or_default();
                        self.sent.push(text);
                    }
                    InteractionPacket::Swing(_) => self.sent.push("swing".to_string()),
                    _ => {}
                }
            }
            if consumed {
                return;
            }
            let Some(item) = item else {
                continue;
            };
            self.push_use(hand, player);
            if self.try_start(Some(item.as_str()), context, player) {
                self.using_offhand = hand == OFF_HAND;
                return;
            }
        }
    }

    /// The charge counter after the player tick, the held item check and the delayed
    /// attack speed from the server.
    fn after_tick(&mut self, tick: usize) {
        if self.user.is_using() {
            self.use_ticks += 1;
        }
        self.user.tick();
        self.cooldowns.tick();
        self.interactor.tick_attack();
        // A slot the server emptied (a thrown trident) gets its attack speed update two
        // ticks later (`trident_walk`); a client slot change waits for the round trip.
        let mut delay = ATTACK_SPEED_DELAY;
        if let Some((at, slot)) = self.thrown
            && at == tick
        {
            self.hotbar.remove(&slot);
            self.thrown = None;
            delay = self.throw_speed_delay;
            if let Some((_, pick)) = &mut self.pickup {
                *pick = slot;
            }
        }
        if let Some((at, slot)) = self.pickup
            && at == tick
        {
            self.hotbar.insert(slot, "minecraft:trident".to_string());
            self.pickup = None;
            delay = self.pickup_speed_delay;
        }
        let held = self.hotbar.get(&self.interactor.selected_slot()).cloned();
        if held != self.held {
            self.held = held;
            self.interactor.reset_attack();
            self.pending_speed
                .push((tick + delay, item_attack_speed(self.held.as_deref())));
        }
        while let Some(&(at, speed)) = self.pending_speed.first() {
            if at > tick {
                break;
            }
            self.interactor.set_attack_speed(speed);
            self.pending_speed.remove(0);
        }
    }
}

/// The server's half of a fall: the vitals (fall distance, damage, scale of the block landed
/// on) fed with the movement packets the client sends, checked against the health the real
/// client saw and the motion packet the real server sent after the damage.
struct FallHandOff {
    vitals: Vitals,
    last: [f64; 3],
    health: Option<f32>,
    /// The damage the last tick's packet caused; the real client sees it one tick later.
    pending: Option<(f32, u32)>,
}

fn health_of(v: &Value) -> Result<f32> {
    match v.as_f64() {
        Some(health) => Ok(health as f32),
        None => Ok(f32::from_bits(hex32(v)?)),
    }
}

impl FallHandOff {
    fn new(initial: &Value) -> Result<Self> {
        Ok(Self {
            vitals: Vitals::new(),
            last: [
                f64::from_bits(hex64(&initial["x"])?),
                f64::from_bits(hex64(&initial["y"])?),
                f64::from_bits(hex64(&initial["z"])?),
            ],
            health: None,
            pending: None,
        })
    }

    /// Before the tick: the health the real client has now must be the health we took off, and
    /// the server's motion packet must be the one our server sends after a damage. The real
    /// server answers a landing packet one or two client ticks later (its tick is not in step
    /// with the client's), so a damage of ours may wait one tick.
    fn check(&mut self, want: &Value) -> Result<Option<String>> {
        let now = health_of(&want["health"])?;
        let motion = want.get("motion_after_packet").and_then(Value::as_array);
        let mut problem = None;
        if let Some(before) = self.health {
            let lost = before - now;
            if lost > 1.0e-3 {
                match self.pending.take() {
                    Some((damage, _)) if (lost - damage).abs() <= 1.0e-3 => match motion {
                        // Only the horizontal motion is the server's to set: the vertical part
                        // is whatever its own player step left, and means nothing standing.
                        Some(motion) => {
                            for axis in [0, 2] {
                                if f64::from_bits(hex64(&motion[axis])?) != HURT_MOTION[axis] {
                                    problem = Some(format!(
                                        "motion packet axis {axis}: ours {} vs vanilla {}",
                                        HURT_MOTION[axis], motion[axis]
                                    ));
                                }
                            }
                        }
                        None => {
                            problem = Some("vanilla sent no motion packet after the damage".into())
                        }
                    },
                    Some((damage, _)) => {
                        problem = Some(format!("damage: ours {damage} vs vanilla {lost}"));
                    }
                    None => problem = Some(format!("vanilla lost {lost} hp, ours none")),
                }
            } else if let Some((damage, age)) = self.pending {
                if age >= 2 {
                    problem = Some(format!("ours lost {damage} hp, vanilla none"));
                } else {
                    self.pending = Some((damage, age + 1));
                }
            } else if motion.is_some() {
                problem = Some("vanilla sent a motion packet, ours none".into());
            }
        }
        self.health = Some(now);
        Ok(problem)
    }

    /// After the tick: what the server does with the movement packet.
    fn after_tick(&mut self, world: &GridWorld, out: &TickOutput) {
        let (to, flags) = match out.move_packet {
            Some(MovePacket::Pos(p)) => ([p.x, p.y, p.z], p.flags),
            Some(MovePacket::PosRot(p)) => ([p.x, p.y, p.z], p.flags),
            Some(MovePacket::Rot(p)) => (self.last, p.flags),
            Some(MovePacket::StatusOnly(p)) => (self.last, p.flags),
            None => return,
        };
        let cell = |dy: f64| {
            (
                to[0].floor() as i32,
                (to[1] + dy).floor() as i32,
                to[2].floor() as i32,
            )
        };
        let (x, y, z) = cell(0.0);
        let resets = resets_fall(world.name_at(x, y, z));
        let (x, y, z) = cell(-0.2);
        let scale = fall_damage_scale(world.name_at(x, y, z));
        let before = self.vitals.health;
        let change = self
            .vitals
            .on_move_scaled(self.last, to, flags & 1 != 0, resets, scale);
        if change.damaged {
            self.pending = Some((before - self.vitals.health, 0));
        }
        self.last = to;
    }
}

/// The tick of the second Set Slot packet, where a returning trident is picked up again.
fn recorded_pickup(ticks: &[Value]) -> Option<usize> {
    ticks
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            t["packets"].as_array().is_some_and(|p| {
                p.iter()
                    .any(|p| p["type"].as_str() == Some("recv_container_set_slot"))
            })
        })
        .nth(1)
        .map(|(i, _)| i)
}

/// Ticks after `pickup` until the recorded attack charge stops following the bare hand's speed
/// of 4 (its charge after `k` ticks is `(k + 0.5) * 4 / 20`).
fn recorded_speed_delay(ticks: &[Value], pickup: usize) -> Option<usize> {
    for k in 1..8 {
        let charge = f32::from_bits(hex32(&ticks.get(pickup + k)?["attack_progress"]).ok()?);
        let bare = (k as f32 + 0.5) * 4.0 / ATTACK_PERIOD_TICKS / 4.0;
        if (charge - bare).abs() > 1e-4 {
            return Some(k);
        }
    }
    None
}

/// Ticks from the first Release Use Item to the Set Slot packet that empties the hand, when
/// the recording kept the packets the client received.
fn recorded_throw_delay(ticks: &[Value]) -> Option<usize> {
    let tick_of = |kind: &str| {
        ticks.iter().position(|t| {
            t["packets"]
                .as_array()
                .is_some_and(|p| p.iter().any(|p| p["type"].as_str() == Some(kind)))
        })
    };
    let release = tick_of("dig")?;
    let slot = tick_of("recv_container_set_slot")?;
    slot.checked_sub(release).filter(|d| (1..=3).contains(d))
}

fn hex_bytes(wire: &str) -> Result<Vec<u8>> {
    Ok((0..wire.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&wire[i..i + 2], 16))
        .collect::<std::result::Result<Vec<u8>, _>>()?)
}

/// The entity data index of the player's freeze counter.
const FROZEN_TICKS_INDEX: u8 = 7;

fn replay(path: &Path, set: &str) -> Result<Vec<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let trace_path = dir("traces", set).join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(
        &fs::read_to_string(&trace_path)
            .map_err(|e| format!("missing trace {} ({e}); {TRACE_HINT}", trace_path.display()))?,
    )?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let world = GridWorld::from_scenario(&scenario)?;
    let mut player = build_player(initial)?;
    // The Nether is ultra warm: lava flows faster there.
    player.ultrawarm = scenario["dimension"].as_str() == Some("minecraft:the_nether");
    if let (Some(now), Some(old)) = (
        initial.get("camera_eye_height"),
        initial.get("camera_eye_height_old"),
    ) {
        // The camera may still be easing from the pose before the scenario started.
        player.set_camera_eye(f32::from_bits(hex32(now)?), f32::from_bits(hex32(old)?));
    }
    if scenario["creative"].as_bool().unwrap_or(false) {
        // The server's creative mode attribute modifiers: +0.5 block and +2 entity range.
        player.abilities.instabuild = true;
        player.attributes.block_interaction_range = 5.0;
        player.attributes.entity_interaction_range = 5.0;
    }
    let mut combat = Combat::from_scenario(
        &scenario,
        initial.get("interaction_sequence").map(int).transpose()?,
    )?;
    if let Some(delay) = recorded_throw_delay(recorded) {
        combat.throw_delay = delay;
        combat.throw_speed_delay = 1;
        // The second Set Slot packet puts the returned trident back in the hand.
        combat.pickup = recorded_pickup(recorded).map(|at| (at, 0));
        if let Some((at, _)) = combat.pickup {
            combat.pickup_speed_delay =
                recorded_speed_delay(recorded, at).unwrap_or(ATTACK_SPEED_DELAY);
        }
    }
    // An inventory reset during setup leaves the attack charge part way up.
    let charge = f32::from_bits(hex32(&initial["attack_progress"])?);
    if charge < 1.0 {
        combat.interactor.reset_attack();
        for _ in 0..(charge * ATTACK_PERIOD_TICKS - 0.5).round() as u32 {
            combat.interactor.tick_attack();
        }
    }
    player.has_glider = scenario["elytra"].as_bool().unwrap_or(false);
    player.wears_leather_boots = scenario["armor"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|slot| {
            slot["slot"].as_i64() == Some(0)
                && slot["item"].as_str() == Some("minecraft:leather_boots")
        });
    player.wears_leather_armour = scenario["armor"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|slot| {
            slot["item"]
                .as_str()
                .is_some_and(|item| item.starts_with("minecraft:leather_"))
        });
    let spin_targets: Vec<SpinTarget> = combat
        .targets
        .iter()
        .map(|target| SpinTarget {
            bounds: target.bounds,
            living: true,
        })
        .collect();
    let mut was_gliding = false;
    let mut sent_sprinting = false;
    let mut hand_off = (set == "1.21.11-fall")
        .then(|| FallHandOff::new(initial))
        .transpose()?;
    let abilities_event = scenario["events"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|event| event.get("abilities").is_some());
    combat.in_rain = initial["wet"].as_bool().unwrap_or(false);
    // A scenario may be proven only up to a tick (`lava_flow`: the push of flowing lava).
    let proven_ticks = scenario["proven_ticks"].as_u64().map(|n| n as usize);
    let freezing = scenario["freeze"].as_bool().unwrap_or(false);
    if let Some(frozen) = initial.get("frozen").and_then(Value::as_i64) {
        player.ticks_frozen = i32::try_from(frozen)?;
        player.prime_powder_contact(&world);
    }
    let mut expected = recorded.iter();
    let mut tick = 0usize;
    let mut cooling = false;
    let mut block_check = None;
    let attack_tick = server_attack_tick(&scenario)?;
    let mut explosion_done = false;
    let own_id = initial.get("entity_id").and_then(Value::as_i64);
    for step in steps(&scenario)? {
        for n in 0..step.ticks {
            if proven_ticks.is_some_and(|limit| tick >= limit) {
                return Ok(Vec::new());
            }
            if explosion_done && set == "1.21.11-explode" {
                // The first recording kept only the tick that takes the knockback;
                // `1.21.11-explode-after` replays the ticks after it.
                return Ok(Vec::new());
            }
            let want = expected
                .next()
                .ok_or_else(|| format!("{name}: trace has fewer ticks than the scenario"))?;
            // Server packets the client handled before this tick: knockback from a hit and
            // the shield cooldown after an axe hit.
            // An explosion's knockback is added to the motion the client has: the sum must be
            // the motion the real client had right after the packet (`1.21.11-explode`).
            let mut pushed = player.velocity;
            let mut exploded = false;
            for packet in want["packets"].as_array().into_iter().flatten() {
                if packet["type"].as_str() != Some("recv_explode") {
                    continue;
                }
                let wire = packet["wire"].as_str().ok_or("wire")?;
                let explosion = Explosion::decode_body(&mut hex_bytes(wire)?.as_slice())?;
                if let Some(push) = explosion.player_knockback {
                    for (v, add) in pushed.iter_mut().zip(push) {
                        *v += add;
                    }
                }
                exploded = true;
            }
            if exploded {
                // The oracle's own hook sees no motion change for this packet, so the proof
                // is the tick that follows: it must land where the real client did.
                if let Some(motion) = want.get("motion_after_packet").and_then(Value::as_array) {
                    for (axis, ours) in pushed.iter().enumerate() {
                        if ours.to_bits() != hex64(&motion[axis])? {
                            return Ok(vec![format!(
                                "{name} tick {tick}: explosion motion {axis}: ours {ours:e}"
                            )]);
                        }
                    }
                }
                player.velocity = pushed;
                explosion_done = true;
            }
            // The server's own motion for the player (sent after it was hurt) replaces the
            // client's: the packet's low precision vector, about 3e-5 from the client's.
            for packet in want["packets"].as_array().into_iter().flatten() {
                if packet["type"].as_str() != Some("recv_set_entity_motion") {
                    continue;
                }
                let wire = packet["wire"].as_str().ok_or("wire")?;
                let motion = SetEntityMotion::decode_body(&mut hex_bytes(wire)?.as_slice())?;
                if Some(i64::from(motion.entity_id)) == own_id {
                    player.velocity = motion.velocity.0;
                }
            }
            if let Some(motion) = want.get("motion_after_packet").and_then(Value::as_array) {
                player.velocity = [
                    f64::from_bits(hex64(&motion[0])?),
                    f64::from_bits(hex64(&motion[1])?),
                    f64::from_bits(hex64(&motion[2])?),
                ];
            }
            if let Some(hand_off) = hand_off.as_mut()
                && let Some(problem) = hand_off.check(want)?
            {
                return Ok(vec![format!("{name} tick {tick}: {problem}")]);
            }
            let cooling_now = want["cooldown"].as_bool().unwrap_or(false);
            if cooling_now && !cooling {
                combat.shield_disabled();
            }
            cooling = cooling_now;
            // The server's abilities packet (the scenario's own events, in the first ticks)
            // sets the flight flag and its speed. The double jump and the landing are the
            // player's own: they are checked against the recorded flag after the tick.
            let flying_after = want.get("flying").and_then(Value::as_bool);
            if tick < 5
                && abilities_event
                && let Some(flying) = flying_after
            {
                player.abilities.flying = flying;
            }
            if let Some(speed) = want.get("fly_speed") {
                player.abilities.flying_speed = f32::from_bits(hex32(speed)?);
            }
            if let Some(yaw) = step.yaw {
                player.yaw = yaw;
            }
            if let Some(pitch) = step.pitch {
                player.pitch = pitch;
            }
            if n == 0
                && let Some(v) = step.velocity
            {
                player.velocity = v;
            }
            // The server's freeze counter replaces the client's when its entity data arrives.
            for packet in want["packets"].as_array().into_iter().flatten() {
                if packet["type"].as_str() == Some("recv_set_entity_data")
                    && let Some(wire) = packet["wire"].as_str()
                {
                    let data = SetEntityData::decode_body(&mut hex_bytes(wire)?.as_slice())?;
                    for entry in data.entries {
                        if entry.index == FROZEN_TICKS_INDEX
                            && let EntityDataValue::Int(frozen) = entry.value
                        {
                            player.set_ticks_frozen(frozen);
                        }
                    }
                }
            }
            apply_effect_events(&scenario, tick, &mut player)?;
            // Freezing in powder snow changes the speed attribute on the server's schedule:
            // the traces that record it carry the value the client had.
            if freezing && let Some(speed) = want.get("speed") {
                player.attributes.movement_speed = f64::from_bits(hex64(speed)?);
            }
            // The physics attributes the client had this tick (recorded when the scenario sets
            // "attrs"): what Update Attributes leaves in the attribute map.
            if let Some(attrs) = want.get("attrs") {
                let value = |key: &str| -> Result<f64> { Ok(f64::from_bits(hex64(&attrs[key])?)) };
                player.attributes.gravity = value("gravity")?;
                player.attributes.jump_strength = value("jump_strength")?;
                player.attributes.step_height = value("step_height")?;
                player.attributes.scale = value("scale")?;
                player.attributes.safe_fall_distance = value("safe_fall_distance")?;
                player.attributes.sneaking_speed = value("sneaking_speed")?;
            }
            // The server's glide and spin flags reach the client in entity data: the glide ends
            // when the server clears it, the spin pose follows the server's flag.
            let gliding = want.get("fall_flying").and_then(Value::as_bool);
            if was_gliding && gliding == Some(false) {
                player.fall_flying = false;
            }
            was_gliding = gliding.unwrap_or(false);
            if let Some(spinning) = want.get("spin_attack").and_then(Value::as_bool) {
                player.spin_attack = spinning;
            }
            // Weather reaches the client before the player's tick: rain that starts on a tick
            // lets a trident start that tick (`rain_edge_19`, `rain_edge_20`).
            combat.in_rain = want["wet"].as_bool().unwrap_or(false);
            combat.before_tick(tick, &step, n == 0, &mut player, &world);
            let mut input = step.input;
            input.using_item = combat.user.is_using();
            let pushing = pushers(&scenario, tick)?;
            let out = player.tick_pushed(input, &world, &pushing, &spin_targets);
            if let Some(hand_off) = hand_off.as_mut() {
                hand_off.after_tick(&world, &out);
            }
            for _ in 0..want["rockets"].as_i64().unwrap_or(0) {
                player.apply_rocket_boost();
            }
            combat.after_tick(tick);
            if let Some(flying) = flying_after
                && flying != player.abilities.flying
            {
                return Ok(vec![format!(
                    "{name} tick {tick}: flying: ours {} vs vanilla {flying}",
                    player.abilities.flying
                )]);
            }
            if Some(tick) == attack_tick {
                block_check = Some((combat.user.blocking(), player.position, player.yaw));
            }
            let sprint = sprint_change(&mut sent_sprinting, player.sprinting);
            let mut diffs = compare_tick(&player, &out, step.input, &combat, sprint, want)?;
            if let Some(frozen) = want.get("frozen").and_then(Value::as_i64)
                && i64::from(player.ticks_frozen) != frozen
            {
                diffs.push(format!(
                    "frozen: ours {} vs vanilla {frozen}",
                    player.ticks_frozen
                ));
            }
            if let Some(first) = diffs.first() {
                return Ok(vec![format!("{name} tick {tick}: {first}")]);
            }
            tick += 1;
        }
    }
    if expected.next().is_some() {
        return Err(format!("{name}: trace has more ticks than the scenario").into());
    }
    if let Some((raised, position, yaw)) = block_check {
        let attacker = server_attacker(&scenario)?;
        let ours = raised && shield_blocks(position, yaw, attacker);
        let last = recorded.last().ok_or("empty trace")?;
        let health = f32::from_bits(hex32(&last["health"])?);
        let theirs = health >= 20.0;
        if ours != theirs {
            return Ok(vec![format!(
                "{name}: shield blocked ours {ours} vs vanilla {theirs} (health {health})"
            )]);
        }
    }
    Ok(Vec::new())
}

fn pusher(name: &str, feet: [f64; 3]) -> Result<Option<Pusher>> {
    if !mako_world_v774::sizes::pushes_player(name) {
        return Ok(None);
    }
    let size =
        mako_world_v774::sizes::entity_size(name).ok_or_else(|| format!("no size for {name}"))?;
    let [x, y, z] = feet;
    Ok(Some(Pusher {
        x,
        z,
        bounds: Aabb::from_feet(x, y, z, size.width, size.height),
    }))
}

fn entity_feet(e: &Value) -> Result<[f64; 3]> {
    Ok([num(&e["x"])?, num(&e["y"])?, num(&e["z"])?])
}

/// The entities that push the player on `tick`: the scenario's client-side
/// entities (they stand still) and server mobs spawned on an earlier tick.
fn pushers(scenario: &Value, tick: usize) -> Result<Vec<Pusher>> {
    let mut out = Vec::new();
    for e in scenario["entities"].as_array().into_iter().flatten() {
        let name = match e["type"].as_str().ok_or("entity type")? {
            "player" => "minecraft:player",
            _ => e["name"].as_str().ok_or("entity name")?,
        };
        out.extend(pusher(name, entity_feet(e)?)?);
    }
    for event in scenario["events"].as_array().into_iter().flatten() {
        let Some(mob) = event.get("server_mob") else {
            continue;
        };
        if usize::try_from(int(&event["tick"])?).is_ok_and(|at| at < tick) {
            let name = mob["name"].as_str().ok_or("server mob name")?;
            out.extend(pusher(name, entity_feet(mob)?)?);
        }
    }
    Ok(out)
}

/// The tick of a scenario's `server_mob_attack` event, if it has one.
fn server_attack_tick(scenario: &Value) -> Result<Option<usize>> {
    for event in scenario["events"].as_array().into_iter().flatten() {
        if event["server_mob_attack"].as_bool() == Some(true) {
            return Ok(Some(usize::try_from(int(&event["tick"])?)?));
        }
    }
    Ok(None)
}

/// Where the scenario's server mob stands.
fn server_attacker(scenario: &Value) -> Result<[f64; 3]> {
    for event in scenario["events"].as_array().into_iter().flatten() {
        let mob = &event["server_mob"];
        if mob.is_object() {
            return Ok([num(&mob["x"])?, num(&mob["y"])?, num(&mob["z"])?]);
        }
    }
    Err("server_mob_attack without a server_mob".into())
}

fn scenario_paths(set: &str) -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir("scenarios", set))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
    paths.sort();
    Ok(paths)
}

#[test]
fn scenarios_are_well_formed_and_run_on_the_rust_player() -> Result {
    for set in SETS {
        let paths = scenario_paths(set)?;
        assert!(!paths.is_empty());
        for path in paths {
            let scenario: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
            let name = scenario["name"].as_str().ok_or("name")?;
            let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("stem")?;
            assert!(stem.ends_with(name), "{stem} must end with its name {name}");
            let world = GridWorld::from_scenario(&scenario)?;
            let start = &scenario["start"];
            let mut player = Player::new(
                num(&start["x"])?,
                num(&start["y"])?,
                num(&start["z"])?,
                num(&start["yaw"])? as f32,
                num(&start["pitch"])? as f32,
            );
            for step in steps(&scenario)? {
                for _ in 0..step.ticks {
                    if let Some(yaw) = step.yaw {
                        player.yaw = yaw;
                    }
                    if let Some(pitch) = step.pitch {
                        player.pitch = pitch;
                    }
                    player.tick(step.input, &world);
                    assert!(
                        player.position.iter().all(|v| v.is_finite()),
                        "{name}: position left the finite range"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn movement_matches_vanilla_1_21_11_tick_for_tick() -> Result {
    let mut failures = Vec::new();
    for set in SETS {
        let paths = scenario_paths(set)?
            .into_iter()
            .filter(|path| !path.file_stem().is_some_and(|s| s == "00_warmup"))
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return Err(format!("{set} has no behavior scenarios").into());
        }
        for path in paths {
            failures.extend(replay(&path, set).map_err(|e| format!("{}: {e}", path.display()))?);
        }
    }
    assert!(
        failures.is_empty(),
        "first mismatch per scenario:\n{}",
        failures.join("\n")
    );
    Ok(())
}
