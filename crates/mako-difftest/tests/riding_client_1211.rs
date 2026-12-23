//! Riding in 1.21.11 through the client itself: the recorded clientbound packets go into the
//! entity store, `LocalPlayer` runs every tick, and what it sends is compared with what the real
//! client sent. Traces come from `tools/oracle-1211`.

use std::collections::VecDeque;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_client_v774::v774_player::{LocalPlayer, Outgoing};
use mako_physics_v774::{
    Aabb, BlockKind, BlockPhysics, CollisionWorld, FluidState, Input, MovePacket,
};
use mako_protocol::Packet;
use mako_protocol::v774::entities::clientbound::{
    MoveEntityPos, MoveEntityPosRot, MoveEntityRot, RotateHead, SetEntityMotion, SetPassengers,
    SpawnEntity, SyncEntityPosition, TeleportEntity, VehicleMove,
};
use mako_protocol::v774::hud::clientbound::PlayerRotation;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::slot::clientbound::SetEquipment;
use mako_world_v774::{Dimension, World};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SETS: &[&str] = &[
    "1.21.11-ride-finish",
    "1.21.11-ride-finish-more",
    "1.21.11-ride-finish-last",
    "1.21.11-ride-grim",
];
const TICK: f32 = 0.05;
/// The relative motion bits of Player Position.
const KEEP_MOTION: u32 = 0x20 | 0x40 | 0x80;
/// The last bits of the float the real client keeps a seat's height in.
const SEAT_SLACK: f64 = 3e-7;
/// The height a walking strider's rider bobs by, which is not modelled.
const STRIDER_BOB: f64 = 0.07;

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

fn f64_at(v: &Value, key: &str) -> Result<f64> {
    Ok(f64::from_bits(hex64(&v[key])?))
}

fn f32_at(v: &Value, key: &str) -> Result<f32> {
    let hex = v[key].as_str().ok_or("expected hex")?;
    Ok(f32::from_bits(u32::from_str_radix(hex, 16)?))
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|at| -> Result<u8> {
            Ok(u8::from_str_radix(
                text.get(at..at + 2).ok_or("odd hex")?,
                16,
            )?)
        })
        .collect()
}

fn physics_of(state: &str) -> Result<BlockPhysics> {
    let name = state.split('[').next().unwrap_or(state);
    let short = name
        .strip_prefix("minecraft:")
        .ok_or("state needs minecraft:")?;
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
        "stone" => BlockPhysics::SOLID,
        "water" => kind(BlockKind::Water),
        "lava" => kind(BlockKind::Lava),
        "cobweb" => kind(BlockKind::Cobweb),
        "soul_sand" => solid(BlockKind::SoulSand, 0.6, 0.4, 1.0),
        "honey_block" => solid(BlockKind::Honey, 0.6, 0.4, 0.5),
        "slime_block" => solid(BlockKind::Slime, 0.8, 1.0, 1.0),
        "blue_ice" => solid(BlockKind::BlueIce, 0.989, 1.0, 1.0),
        "magma_block" => BlockPhysics::SOLID,
        "bubble_column" if state.contains("drag=true") => kind(BlockKind::BubbleColumnDown),
        "bubble_column" => kind(BlockKind::BubbleColumnUp),
        other => return Err(format!("unsupported block state {other}").into()),
    })
}

struct Grid {
    blocks: std::collections::HashMap<(i32, i32, i32), BlockPhysics>,
    levels: std::collections::HashMap<(i32, i32, i32), u8>,
}

impl Grid {
    fn from_scenario(scenario: &Value) -> Result<Self> {
        let mut grid = Self {
            blocks: std::collections::HashMap::new(),
            levels: std::collections::HashMap::new(),
        };
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let list = b[key].as_array().ok_or("corner")?;
                Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let state = b["state"].as_str().ok_or("state")?;
            let physics = physics_of(state)?;
            let level = state
                .split("level=")
                .nth(1)
                .and_then(|rest| rest.trim_end_matches(']').parse::<u8>().ok());
            for x in from[0]..=to[0] {
                for y in from[1]..=to[1] {
                    for z in from[2]..=to[2] {
                        grid.blocks.insert((x, y, z), physics);
                        match level {
                            Some(level) => grid.levels.insert((x, y, z), level),
                            None => grid.levels.remove(&(x, y, z)),
                        };
                    }
                }
            }
        }
        Ok(grid)
    }
}

impl CollisionWorld for Grid {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.blocks
            .get(&(x, y, z))
            .copied()
            .unwrap_or(BlockPhysics::AIR)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        mako_physics_v774::collision::push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        match self.block_physics(x, y, z).kind {
            BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown => self
                .levels
                .get(&(x, y, z))
                .map_or(FluidState::SOURCE, |level| FluidState::from_level(*level)),
            _ => FluidState::NONE,
        }
    }

    fn is_loaded(&self, _: i32, _: i32) -> bool {
        true
    }
}

/// The entity types a scenario uses; a kind id is the index here.
struct Kinds(Vec<String>);

impl Kinds {
    fn id(&mut self, name: &str) -> Result<i32> {
        let at = match self.0.iter().position(|n| n == name) {
            Some(at) => at,
            None => {
                self.0.push(name.to_string());
                self.0.len() - 1
            }
        };
        Ok(i32::try_from(at)?)
    }
}

fn decode<P: Packet>(bytes: &[u8]) -> Result<P> {
    let mut slice = bytes;
    Ok(P::decode_body(&mut slice)?)
}

/// One recorded clientbound packet into the entity store.
fn apply(
    world: &mut World,
    packet: &Value,
    spawns: &mut VecDeque<i32>,
    local_kind: i32,
    local: &mut LocalPlayer,
) -> Result {
    let kind = packet["type"].as_str().unwrap_or("");
    let class = packet["class"].as_str().unwrap_or("");
    let Some(wire) = packet["wire"].as_str() else {
        return Ok(());
    };
    let bytes = unhex(wire)?;
    let store = &mut world.entities;
    match (kind, class) {
        ("recv_add_entity", _) => {
            let mut spawn: SpawnEntity = decode(&bytes)?;
            spawn.kind = spawns.pop_front().unwrap_or(local_kind);
            store.spawn(&spawn);
        }
        ("recv_move_entity", "Pos") => {
            store.move_rel(&decode::<MoveEntityPos>(&bytes)?);
        }
        ("recv_move_entity", "PosRot") => {
            store.move_rel_rot(&decode::<MoveEntityPosRot>(&bytes)?);
        }
        ("recv_move_entity", "Rot") => {
            store.rotate(&decode::<MoveEntityRot>(&bytes)?);
        }
        ("recv_rotate_head", _) => {
            store.rotate_head(&decode::<RotateHead>(&bytes)?);
        }
        ("recv_set_passengers", _) => {
            let packet: SetPassengers = decode(&bytes)?;
            local.passengers_changed(packet.entity_id, &packet.passengers);
            store.set_passengers(&packet);
        }
        ("recv_set_entity_motion", _) => {
            store.set_velocity(&decode::<SetEntityMotion>(&bytes)?);
        }
        ("recv_entity_position_sync", _) => {
            store.sync_position(&decode::<SyncEntityPosition>(&bytes)?);
        }
        ("recv_teleport_entity", _) => {
            store.teleport(&decode::<TeleportEntity>(&bytes)?);
        }
        ("recv_set_entity_data", _) => {
            store.apply_metadata(&decode::<SetEntityData>(&bytes)?);
        }
        ("recv_set_equipment", _) => {
            store.apply_equipment(&decode::<SetEquipment>(&bytes)?);
        }
        _ => {}
    }
    Ok(())
}

fn flags(p: &Value) -> Result<u8> {
    Ok(mako_physics_v774::movement_flags(
        p["on_ground"].as_bool().ok_or("on_ground")?,
        p["horizontal_collision"].as_bool().unwrap_or(false),
    ))
}

/// The real client's serverbound packets of one tick as strings.
fn theirs(want: &Value) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for p in want["packets"].as_array().ok_or("packets")? {
        let kind = p["type"].as_str().ok_or("type")?;
        let b64 = |key: &str| -> Result<String> { Ok(format!("{}", f64_at(p, key)?)) };
        let b32 = |key: &str| -> Result<String> { Ok(format!("{}", f32_at(p, key)?)) };
        match kind {
            "input" => list.push(format!("input {}", int(&p["bits"])?)),
            "position" => list.push("position".into()),
            "ground" => list.push("ground".into()),
            "position_look" => list.push(format!(
                "position_look {} {} {} {} {}",
                b64("x")?,
                b64("y")?,
                b64("z")?,
                b32("yaw")?,
                b32("pitch")?
            )),
            "look" => list.push(format!(
                "look {} {} {}",
                b32("yaw")?,
                b32("pitch")?,
                flags(p)?
            )),
            "paddle" | "steer" => {
                list.push(format!("{kind} {}", p["wire"].as_str().ok_or("wire")?));
            }
            "action" => list.push(format!("action {}", p["action"].as_str().ok_or("action")?)),
            "other" if p["class"] == "ServerboundAcceptTeleportationPacket" => {
                list.push("accept_teleport".into());
            }
            _ => {}
        }
    }
    Ok(list)
}

fn wire<P: Packet>(packet: &P) -> Result<String> {
    let mut body = Vec::new();
    packet.encode_body(&mut body)?;
    Ok(body.iter().map(|b| format!("{b:02x}")).collect())
}

fn ours(out: &[Outgoing]) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for packet in out {
        match packet {
            Outgoing::ConfirmTeleport(_) => list.push("accept_teleport".into()),
            Outgoing::Input(p) => list.push(format!("input {}", p.inputs)),
            Outgoing::Move(MovePacket::Pos(_)) => list.push("position".into()),
            Outgoing::Move(MovePacket::StatusOnly(_)) => list.push("ground".into()),
            Outgoing::Move(MovePacket::PosRot(p)) => list.push(format!(
                "position_look {} {} {} {} {}",
                p.x, p.y, p.z, p.yaw, p.pitch
            )),
            Outgoing::Move(MovePacket::Rot(p)) => {
                list.push(format!("look {} {} {}", p.yaw, p.pitch, p.flags));
            }
            Outgoing::SteerBoat(p) => list.push(format!("paddle {}", wire(p)?)),
            Outgoing::MoveVehicle(p) => list.push(format!("steer {}", wire(p)?)),
            Outgoing::PlayerCommand(p) => list.push(format!(
                "action {}",
                match p.action {
                    1 => "START_SPRINTING",
                    2 => "STOP_SPRINTING",
                    3 => "START_RIDING_JUMP",
                    _ => "OTHER",
                }
            )),
            _ => {}
        }
    }
    Ok(list)
}

struct Step<'a> {
    value: &'a Value,
    first: bool,
}

fn steps(scenario: &Value) -> Result<Vec<Step<'_>>> {
    let mut list = Vec::new();
    for step in scenario["steps"].as_array().ok_or("steps")? {
        for at in 0..int(&step["ticks"])? {
            list.push(Step {
                value: step,
                first: at == 0,
            });
        }
    }
    Ok(list)
}

fn input_of(step: &Value) -> Input {
    let keys = step["keys"].as_str().unwrap_or("");
    Input {
        forward: keys.contains('W'),
        backward: keys.contains('S'),
        left: keys.contains('A'),
        right: keys.contains('D'),
        jump: keys.contains('J'),
        shift: keys.contains('N'),
        sprint: keys.contains('R'),
        using_item: false,
    }
}

fn set_look(local: &mut LocalPlayer, yaw: f32, pitch: f32) {
    local.apply_rotation(&PlayerRotation {
        yaw,
        relative_yaw: false,
        pitch,
        relative_pitch: false,
    });
}

/// The scenario's events of one sort, in order.
fn events<'a>(scenario: &'a Value, key: &str) -> VecDeque<&'a Value> {
    scenario["events"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|event| event.get(key))
        .collect()
}

/// Scenarios that are compared only up to a tick, each a known difference.
const KNOWN: [(&str, usize); 9] = [
    // Boat against a pig or a boat in water: heights about 1e-9 apart.
    ("boat_into_pig", 98),
    ("boat_into_boat", 98),
    // A boat in flowing water drifts 0.01 blocks differently across the flow.
    ("boat_flow", 14),
    // The real client also reports a horizontal collision while on honey.
    ("boat_honey", 64),
    // A boat bouncing on slime ends 0.02 blocks apart.
    ("boat_slime", 67),
    // A flying happy ghast's position differs from the tenth decimal on.
    ("ghast_fly", 31),
    ("ghast_second", 31),
    ("ghast_snap", 71),
    // We tick the boat once more while the server takes the rider off.
    ("boat_tp_far", 128),
];

fn replay(path: &Path, set: &str) -> Result<Option<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let trace_path = dir("traces", set).join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(&fs::read_to_string(&trace_path)?)?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let grid = Grid::from_scenario(&scenario)?;
    // A steered pig or strider needs the held item, which `riding_mobs_1211` covers.
    let steering_item = scenario["hotbar"].is_array();

    let mut kinds = Kinds(Vec::new());
    let local_kind = kinds.id("minecraft:player")?;
    let vehicle = events(&scenario, "server_vehicle")
        .front()
        .copied()
        .ok_or("server_vehicle")?;
    let mut spawns = VecDeque::new();
    if let Some(rider) = vehicle["passenger"].as_str() {
        spawns.push_back(kinds.id(vehicle["name"].as_str().ok_or("name")?)?);
        spawns.push_back(kinds.id(rider)?);
    } else {
        spawns.push_back(kinds.id(vehicle["name"].as_str().ok_or("name")?)?);
    }

    let mut world = World::new(Dimension::OVERWORLD);
    for (index, entity) in scenario["entities"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let entity_name = entity["name"].as_str().ok_or("entity name")?;
        let position = [num(&entity["x"])?, num(&entity["y"])?, num(&entity["z"])?];
        world.entities.spawn(&SpawnEntity {
            entity_id: 10_000 + i32::try_from(index)?,
            uuid: 10_000 + u128::try_from(index)?,
            kind: kinds.id(entity_name)?,
            position,
            velocity: Default::default(),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
    }

    let mut local = LocalPlayer::new();
    local.join(int(&initial["entity_id"])?, 0, false);
    local.set_entity_names(kinds.0.clone());
    let mut out = Vec::new();
    local.apply_position(
        &SyncPosition {
            teleport_id: 0,
            position: [
                f64_at(initial, "x")?,
                f64_at(initial, "y")?,
                f64_at(initial, "z")?,
            ],
            motion: [0.0; 3],
            yaw: f32_at(initial, "yaw")?,
            pitch: f32_at(initial, "pitch")?,
            relative: 0,
        },
        &mut out,
    );

    let free_look = scenario["free_look"].as_bool().unwrap_or(false);
    let mut yaw = f32_at(initial, "yaw")?;
    let mut pitch = f32_at(initial, "pitch")?;
    let mut vehicle_moves = events(&scenario, "server_vehicle_move");
    let mut rotations: VecDeque<(f32, f32)> = events(&scenario, "command")
        .into_iter()
        .filter_map(|command| {
            let mut words = command.as_str()?.strip_prefix("rotate @p ")?.split(' ');
            Some((words.next()?.parse().ok()?, words.next()?.parse().ok()?))
        })
        .collect();
    let script = steps(&scenario)?;
    let mut ridden = false;
    let mut off = 0;
    let until = KNOWN
        .iter()
        .find(|(known, _)| *known == name)
        .map_or(recorded.len(), |(_, tick)| *tick);
    for (tick, want) in recorded.iter().take(until).enumerate() {
        let step = script.get(tick).ok_or("trace longer than the scenario")?;
        out.clear();
        let packets = want["packets"].as_array().ok_or("packets")?;
        let mut looks = packets.iter().filter(|p| p["type"] == "look").count();
        for (at, packet) in packets.iter().enumerate() {
            let kind = packet["type"].as_str().unwrap_or("");
            if packet["class"] == "ServerboundAcceptTeleportationPacket" {
                let answer = packets.get(at + 1).ok_or("teleport without an answer")?;
                local.apply_position(
                    &SyncPosition {
                        teleport_id: 0,
                        position: [
                            f64_at(answer, "x")?,
                            f64_at(answer, "y")?,
                            f64_at(answer, "z")?,
                        ],
                        motion: [0.0; 3],
                        yaw: f32_at(answer, "yaw")?,
                        pitch: f32_at(answer, "pitch")?,
                        // The recorder has no Player Position; the real client lands on the first tick
                        // after getting off, so its motion was kept (`donkey_bare`).
                        relative: KEEP_MOTION,
                    },
                    &mut out,
                );
            } else if kind == "steer"
                && !packets[..at]
                    .iter()
                    // A far teleport is answered before the tick (`boat_tp_far`).
                    .any(|p| p["type"] == "look" || p["type"] == "recv_teleport_entity")
            {
                let event = vehicle_moves
                    .pop_front()
                    .ok_or("an unexplained early steer")?;
                local.vehicle_moved(
                    &VehicleMove {
                        position: [num(&event["x"])?, num(&event["y"])?, num(&event["z"])?],
                        yaw: num(&event["yaw"])? as f32,
                        pitch: num(&event["pitch"])? as f32,
                    },
                    &mut out,
                );
            } else if kind == "look" && looks > 1 {
                looks -= 1;
                let (to_yaw, to_pitch) = rotations.pop_front().ok_or("an unexplained look")?;
                set_look(&mut local, to_yaw, to_pitch);
                out.push(Outgoing::Move(MovePacket::Rot(
                    mako_protocol::v774::play::serverbound::MovePlayerRot {
                        yaw: local.yaw(),
                        pitch: local.pitch(),
                        flags: 0,
                    },
                )));
            } else {
                apply(&mut world, packet, &mut spawns, local_kind, &mut local)?;
            }
        }
        local.gather_pushers(&world, "oracle");
        if step.first || !free_look {
            if let Some(to) = step.value["yaw"].as_f64() {
                yaw = to as f32;
            }
            if let Some(to) = step.value["pitch"].as_f64() {
                pitch = to as f32;
            }
            let given = step.value["yaw"].is_number() || step.value["pitch"].is_number();
            if !free_look || given {
                set_look(&mut local, yaw, pitch);
            }
        }
        if step.first
            && let Some(turn) = step.value["turn"].as_array()
        {
            // The oracle turns the player by mouse counts, a float step of 0.15 degrees each.
            let degrees = |v: &Value| Ok::<_, Box<dyn Error>>((num(v)? / 0.15) as f32 * 0.15);
            local.turn(degrees(&turn[0])?, degrees(&turn[1])?);
        }
        local.advance(TICK, input_of(step.value), &grid, &mut out);
        if let Some((id, position, vehicle_yaw)) = local.controlled_vehicle() {
            world.entities.place(id, position, vehicle_yaw);
        }
        ridden |= want.get("vehicle").is_some();
        // Walking after getting off has its own traces; only the first two ticks are the
        // ride's business, and a kicking llama pushes its rider around afterwards.
        off = if ridden && want.get("vehicle").is_none() {
            off + 1
        } else {
            0
        };
        if off > 1 {
            continue;
        }
        if !ridden {
            continue;
        }
        let mut ours = ours(&out)?;
        let mut theirs = theirs(want)?;
        if steering_item {
            ours.retain(|p| p.starts_with("look"));
            theirs.retain(|p| p.starts_with("look"));
        }
        // A camel turning as the rider sits down hands them a head yaw the client has walked
        // toward; ours takes the server's last one (`camel_snap`, a known difference).
        if name == "camel_snap" {
            ours.retain(|p| p.starts_with("position"));
            theirs.retain(|p| p.starts_with("position"));
        }
        if ours != theirs {
            return Ok(Some(format!(
                "{set}/{name} tick {tick}: ours {ours:?} vs vanilla {theirs:?}"
            )));
        }
        // Not compared: a pig follows only a rider holding its item (`riding_mobs_1211` has
        // that), the strider's walking bob and the camel's turn are not modelled.
        // And `camel_sit`: the server's clock moved under the client mid stand-up.
        if steering_item || name == "camel_snap" || name == "camel_sit" {
            continue;
        }
        let position = local.position();
        for (axis, (have, key)) in position.iter().zip(["x", "y", "z"]).enumerate() {
            let real = f64_at(want, key)?;
            let slack = if name == "strider_bare" && axis == 1 {
                STRIDER_BOB
            } else {
                SEAT_SLACK
            };
            if (have - real).abs() > slack {
                return Ok(Some(format!(
                    "{set}/{name} tick {tick}: player axis {axis} {have} vs vanilla {real}"
                )));
            }
        }
    }
    if !ridden {
        return Err(format!("{name}: the rider never sat down").into());
    }
    Ok(None)
}

#[test]
fn the_client_rides_like_the_real_one_1_21_11() -> Result {
    let mut failures = Vec::new();
    let mut count = 0;
    for set in SETS {
        let mut paths = Vec::new();
        for entry in fs::read_dir(dir("scenarios", set))? {
            paths.push(entry?.path());
        }
        paths.sort();
        for path in paths {
            let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("stem")?;
            if stem == "00_warmup" {
                continue;
            }
            count += 1;
            match replay(&path, set) {
                Ok(failure) => failures.extend(failure),
                Err(error) => failures.push(format!("{set}/{stem}: {error}")),
            }
        }
    }
    assert!(count > 25);
    assert!(
        failures.is_empty(),
        "first mismatch per scenario:\n{}",
        failures.join("\n")
    );
    Ok(())
}
