//! Riding in 1.21.11 against the real client: boats the rider steers (paddles, drag on water,
//! land, ice and in the air, walls, sinking, splashing down), the rider's seat, look and
//! packets, mounting and dismounting by the server, and a minecart that follows the server.
//! Traces come from `tools/oracle-1211` (see docs/17-minecraft-1-21-11.md).

use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_client_v774::ride_ready::Waiting;
use mako_physics_v774::{
    Aabb, BlockKind, BlockPhysics, Boat, BoatStatus, CollisionWorld, Input, Mount, MountKind,
    MountStats, MovePacket, PLAYER_RIDING_OFFSET, Player, SentState, TickOutput, WithEntityBoxes,
    movement_flags, passenger_attachment, rider_keys, turn_with_boat, vehicle,
};
use mako_protocol::Packet;
use mako_protocol::v774::entities::clientbound::{
    MoveEntityPos, MoveEntityPosRot, MoveEntityRot, SetEntityMotion, SetPassengers, SpawnEntity,
    SyncEntityPosition,
};
use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::play::serverbound::MovePlayerPosRot;
use mako_world_v774::{Entity, EntityStore};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SETS: &[&str] = &["1.21.11-ride", "1.21.11-ride-boat-pool"];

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

fn f64_at(v: &Value, key: &str) -> Result<f64> {
    Ok(f64::from_bits(hex64(&v[key])?))
}

fn f32_at(v: &Value, key: &str) -> Result<f32> {
    Ok(f32::from_bits(hex32(&v[key])?))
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
    Ok(match short {
        "air" => BlockPhysics::AIR,
        "stone" => BlockPhysics::SOLID,
        "water" => kind(BlockKind::Water),
        "lava" => kind(BlockKind::Lava),
        "rail" => kind(BlockKind::Passable),
        "ice" => BlockPhysics {
            kind: BlockKind::Ice,
            friction: 0.98,
            ..BlockPhysics::SOLID
        },
        other => return Err(format!("unsupported block state {other}").into()),
    })
}

struct GridWorld {
    blocks: HashMap<(i32, i32, i32), BlockPhysics>,
}

impl GridWorld {
    fn from_scenario(scenario: &Value) -> Result<Self> {
        let mut blocks = HashMap::new();
        for b in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let list = b[key].as_array().ok_or("corner")?;
                Ok([int(&list[0])?, int(&list[1])?, int(&list[2])?])
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let physics = physics_of(b["state"].as_str().ok_or("state")?)?;
            for x in from[0].min(to[0])..=from[0].max(to[0]) {
                for y in from[1].min(to[1])..=from[1].max(to[1]) {
                    for z in from[2].min(to[2])..=from[2].max(to[2]) {
                        blocks.insert((x, y, z), physics);
                    }
                }
            }
        }
        Ok(Self { blocks })
    }
}

impl CollisionWorld for GridWorld {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.blocks
            .get(&(x, y, z))
            .copied()
            .unwrap_or(BlockPhysics::AIR)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        mako_physics_v774::collision::push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        (-8..=8).contains(&chunk_x) && (-8..=8).contains(&chunk_z)
    }
}

struct Step {
    ticks: usize,
    input: Input,
    yaw: Option<f32>,
    pitch: Option<f32>,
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
            })
        })
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn move_string(packet: &MovePacket) -> String {
    match packet {
        MovePacket::Pos(p) => format!(
            "position {:x} {:x} {:x} {}",
            p.x.to_bits(),
            p.y.to_bits(),
            p.z.to_bits(),
            p.flags
        ),
        MovePacket::PosRot(p) => format!(
            "position_look {:x} {:x} {:x} {:x} {:x} {}",
            p.x.to_bits(),
            p.y.to_bits(),
            p.z.to_bits(),
            p.yaw.to_bits(),
            p.pitch.to_bits(),
            p.flags
        ),
        MovePacket::Rot(p) => format!(
            "look {:x} {:x} {}",
            p.yaw.to_bits(),
            p.pitch.to_bits(),
            p.flags
        ),
        MovePacket::StatusOnly(p) => format!("ground {}", p.flags),
    }
}

fn walk_packets(out: &TickOutput, list: &mut Vec<String>) {
    if let Some(input) = out.input_packet {
        list.push(format!("input {}", input.inputs));
    }
    if let Some(packet) = &out.move_packet {
        list.push(move_string(packet));
    }
}

/// The trace's serverbound packets as strings; the tick end is left out.
fn java_packets(expected: &Value) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for p in expected["packets"].as_array().ok_or("packets")? {
        let kind = p["type"].as_str().ok_or("type")?;
        let flags = || -> Result<u8> {
            Ok(movement_flags(
                p["on_ground"].as_bool().ok_or("on_ground")?,
                p["horizontal_collision"].as_bool().unwrap_or(false),
            ))
        };
        let b64 = |key: &str| -> Result<String> { Ok(format!("{:x}", hex64(&p[key])?)) };
        let b32 = |key: &str| -> Result<String> { Ok(format!("{:x}", hex32(&p[key])?)) };
        match kind {
            "input" => list.push(format!("input {}", int(&p["bits"])?)),
            "position" => list.push(format!(
                "position {} {} {} {}",
                b64("x")?,
                b64("y")?,
                b64("z")?,
                flags()?
            )),
            "position_look" => list.push(format!(
                "position_look {} {} {} {} {} {}",
                b64("x")?,
                b64("y")?,
                b64("z")?,
                b32("yaw")?,
                b32("pitch")?,
                flags()?
            )),
            "look" => list.push(format!(
                "look {} {} {}",
                b32("yaw")?,
                b32("pitch")?,
                flags()?
            )),
            "ground" => list.push(format!("ground {}", flags()?)),
            "paddle" | "steer" => {
                list.push(format!("{kind} {}", p["wire"].as_str().ok_or("wire")?))
            }
            "action" => list.push(format!("action {}", p["action"].as_str().ok_or("action")?)),
            "other" => match p["class"].as_str().ok_or("class")? {
                "ServerboundClientTickEndPacket" | "ServerboundChunkBatchReceivedPacket" => {}
                "ServerboundAcceptTeleportationPacket" => list.push("accept_teleport".into()),
                other => list.push(other.to_string()),
            },
            // What the client received is recorded too; only what it sent is compared.
            other if other.starts_with("recv_") => {}
            other => list.push(other.to_string()),
        }
    }
    Ok(list)
}

/// A teleport the server sent before this tick: the position the client answered with.
fn teleport_in(expected: &Value) -> Result<Option<([f64; 3], f32, f32)>> {
    let packets = expected["packets"].as_array().ok_or("packets")?;
    let accepted = packets
        .iter()
        .position(|p| p["class"].as_str() == Some("ServerboundAcceptTeleportationPacket"));
    let Some(at) = accepted else {
        return Ok(None);
    };
    let answer = packets.get(at + 1).ok_or("teleport without an answer")?;
    Ok(Some((
        [
            f64_at(answer, "x")?,
            f64_at(answer, "y")?,
            f64_at(answer, "z")?,
        ],
        f32_at(answer, "yaw")?,
        f32_at(answer, "pitch")?,
    )))
}

fn build_player(initial: &Value) -> Result<Player> {
    let mut player = Player::new(
        f64_at(initial, "x")?,
        f64_at(initial, "y")?,
        f64_at(initial, "z")?,
        f32_at(initial, "yaw")?,
        f32_at(initial, "pitch")?,
    );
    player.velocity = [
        f64_at(initial, "motion_x")?,
        f64_at(initial, "motion_y")?,
        f64_at(initial, "motion_z")?,
    ];
    player.on_ground = initial["on_ground"].as_bool().ok_or("on_ground")?;
    let last = &initial["last_sent"];
    player.sent = SentState {
        position: [f64_at(last, "x")?, f64_at(last, "y")?, f64_at(last, "z")?],
        yaw: f32_at(last, "yaw")?,
        pitch: f32_at(last, "pitch")?,
        on_ground: last["on_ground"].as_bool().ok_or("on_ground")?,
        horizontal_collision: last["horizontal_collision"].as_bool().unwrap_or(false),
        ticks_since_position: int(&last["ticks_since_position"])?,
        inputs: Some(u8::try_from(int(&last["input"])?)?),
    };
    Ok(player)
}

fn boat_from_trace(v: &Value, world: &GridWorld) -> Result<Boat> {
    let mut boat = Boat::new(
        [f64_at(v, "x")?, f64_at(v, "y")?, f64_at(v, "z")?],
        f32_at(v, "yaw")?,
    );
    boat.velocity = [
        f64_at(v, "motion_x")?,
        f64_at(v, "motion_y")?,
        f64_at(v, "motion_z")?,
    ];
    boat.on_ground = v["on_ground"].as_bool().ok_or("on_ground")?;
    boat.settle(world);
    Ok(boat)
}

/// The vehicle the server seats the player on in a scenario: entity type, feet and yaw.
fn server_mount(scenario: &Value) -> Result<Option<(String, [f64; 3], f32)>> {
    for event in scenario["events"].as_array().into_iter().flatten() {
        let m = &event["server_mount"];
        if m.is_object() {
            return Ok(Some((
                m["name"].as_str().ok_or("name")?.to_string(),
                [num(&m["x"])?, num(&m["y"])?, num(&m["z"])?],
                m.get("yaw").map(num).transpose()?.unwrap_or(0.0) as f32,
            )));
        }
    }
    Ok(None)
}

enum Ride {
    None,
    /// A boat the rider steers on the client.
    Boat(Box<Boat>),
    /// A vehicle the server moves (a minecart): the trace says where it is.
    Server(String),
}

fn compare(what: &str, ours: u64, theirs: u64, diffs: &mut Vec<String>) {
    let both_zero = ours << 1 == 0 && theirs << 1 == 0;
    if ours != theirs && !both_zero {
        diffs.push(format!(
            "{what}: ours {:e} vs vanilla {:e}",
            f64::from_bits(ours),
            f64::from_bits(theirs)
        ));
    }
}

fn compare_boat(boat: &Boat, v: &Value, diffs: &mut Vec<String>) -> Result {
    for (i, axis) in ["x", "y", "z"].iter().enumerate() {
        compare(
            &format!("vehicle {axis}"),
            boat.position[i].to_bits(),
            hex64(&v[*axis])?,
            diffs,
        );
        let key = format!("motion_{axis}");
        compare(
            &format!("vehicle {key}"),
            boat.velocity[i].to_bits(),
            hex64(&v[key.as_str()])?,
            diffs,
        );
    }
    if boat.yaw.to_bits() != hex32(&v["yaw"])? {
        diffs.push(format!(
            "vehicle yaw: ours {} vs vanilla {}",
            boat.yaw,
            f32_at(v, "yaw")?
        ));
    }
    if boat.on_ground != v["on_ground"].as_bool().ok_or("on_ground")? {
        diffs.push(format!("vehicle on_ground: ours {}", boat.on_ground));
    }
    Ok(())
}

fn compare_player(player: &Player, want: &Value, diffs: &mut Vec<String>) -> Result {
    for (i, axis) in ["x", "y", "z"].iter().enumerate() {
        compare(
            axis,
            player.position[i].to_bits(),
            hex64(&want[*axis])?,
            diffs,
        );
        let key = format!("motion_{axis}");
        compare(
            &key,
            player.velocity[i].to_bits(),
            hex64(&want[key.as_str()])?,
            diffs,
        );
    }
    for (what, ours, key) in [("yaw", player.yaw, "yaw"), ("pitch", player.pitch, "pitch")] {
        if ours.to_bits() != hex32(&want[key])? {
            diffs.push(format!(
                "{what}: ours {ours} vs vanilla {}",
                f32_at(want, key)?
            ));
        }
    }
    if player.on_ground != want["on_ground"].as_bool().ok_or("on_ground")? {
        diffs.push(format!("on_ground: ours {}", player.on_ground));
    }
    Ok(())
}

fn replay(path: &Path) -> Result<Vec<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let set = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .ok_or("scenario set")?;
    let trace_path = dir("traces", set).join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(
        &fs::read_to_string(&trace_path)
            .map_err(|e| format!("missing trace {} ({e})", trace_path.display()))?,
    )?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let world = GridWorld::from_scenario(&scenario)?;
    let mut player = build_player(initial)?;
    let mut ride = match initial.get("vehicle") {
        Some(v) => Ride::Boat(Box::new(boat_from_trace(v, &world)?)),
        None => Ride::None,
    };
    let mounting = server_mount(&scenario)?;
    let mut left: Option<Aabb> = None;
    let mut yaw = f32::from_bits(hex32(&initial["yaw"])?);
    let mut pitch = f32::from_bits(hex32(&initial["pitch"])?);
    let mut expected = recorded.iter();
    let mut tick = 0usize;
    for step in steps(&scenario)? {
        for _ in 0..step.ticks {
            let want = expected
                .next()
                .ok_or_else(|| format!("{name}: trace has fewer ticks than the scenario"))?;
            let mut ours = Vec::new();
            // Set Passengers from the server, handled before the tick.
            let has_vehicle = want.get("vehicle").is_some();
            if has_vehicle && matches!(ride, Ride::None) {
                let (kind, feet, vehicle_yaw) = mounting
                    .clone()
                    .ok_or("a vehicle appeared without server_mount")?;
                ride = if vehicle::is_boat(&kind) {
                    Ride::Boat(Box::new(Boat::new(feet, vehicle_yaw)))
                } else {
                    Ride::Server(kind)
                };
            }
            let left_now = !has_vehicle && !matches!(ride, Ride::None);
            if left_now {
                if let Ride::Boat(boat) = &ride {
                    left = Some(boat.aabb());
                }
                ride = Ride::None;
            }
            if let Some((position, to_yaw, to_pitch)) = teleport_in(want)? {
                player.apply_sync_position(&SyncPosition {
                    teleport_id: 0,
                    position,
                    motion: [0.0; 3],
                    yaw: to_yaw,
                    pitch: to_pitch,
                    // The trace has no motion: the teleport that gets the player off keeps it
                    // (the player falls through a boat it overlaps), later pull-backs clear it.
                    relative: if left_now { 0xe0 } else { 0 },
                });
                ours.push("accept_teleport".to_string());
                ours.push(move_string(&MovePacket::PosRot(MovePlayerPosRot {
                    x: position[0],
                    y: position[1],
                    z: position[2],
                    yaw: to_yaw,
                    pitch: to_pitch,
                    flags: movement_flags(false, false),
                })));
                yaw = to_yaw;
                pitch = to_pitch;
            }
            if let Some(y) = step.yaw {
                yaw = y;
            }
            if let Some(p) = step.pitch {
                pitch = p;
            }
            player.yaw = yaw;
            player.pitch = pitch;
            let mut diffs = Vec::new();
            match &mut ride {
                Ride::Boat(boat) => {
                    let paddles = boat.tick(&world);
                    ours.push(format!("paddle {}", hex(&paddles.encode_body_vec()?)));
                    let out = player.ride(
                        step.input,
                        boat.rider_position(),
                        boat.keeps_rider_dry(),
                        &world,
                    );
                    player.yaw = turn_with_boat(player.yaw, boat);
                    boat.set_keys(step.input);
                    if let Some(input) = out.input_packet {
                        ours.push(format!("input {}", input.inputs));
                    }
                    ours.push(move_string(&MovePacket::Rot(out.look)));
                    ours.push(format!(
                        "steer {}",
                        hex(&boat.move_packet().encode_body_vec()?)
                    ));
                    compare_boat(boat, &want["vehicle"], &mut diffs)?;
                }
                Ride::Server(kind) => {
                    let v = &want["vehicle"];
                    let attachment =
                        passenger_attachment(kind).ok_or_else(|| format!("no seat on {kind}"))?;
                    let seat = [
                        f64_at(v, "x")?,
                        f64_at(v, "y")? + attachment - PLAYER_RIDING_OFFSET,
                        f64_at(v, "z")?,
                    ];
                    let out = player.ride(step.input, seat, false, &world);
                    if let Some(input) = out.input_packet {
                        ours.push(format!("input {}", input.inputs));
                    }
                    ours.push(move_string(&MovePacket::Rot(out.look)));
                }
                Ride::None => {
                    let boxes: Vec<Aabb> = left.into_iter().collect();
                    let view = WithEntityBoxes {
                        world: &world,
                        boxes: &boxes,
                    };
                    let out = player.tick(step.input, &view);
                    walk_packets(&out, &mut ours);
                }
            }
            compare_player(&player, want, &mut diffs)?;
            let theirs = java_packets(want)?;
            if ours != theirs {
                diffs.push(format!("packets: ours {ours:?} vs vanilla {theirs:?}"));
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
    Ok(Vec::new())
}

trait EncodeBody {
    fn encode_body_vec(&self) -> Result<Vec<u8>>;
}

impl<P: Packet> EncodeBody for P {
    fn encode_body_vec(&self) -> Result<Vec<u8>> {
        let mut body = Vec::new();
        self.encode_body(&mut body)?;
        Ok(body)
    }
}

fn scenario_paths() -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for set in SETS {
        for entry in fs::read_dir(dir("scenarios", set))? {
            paths.push(entry?.path());
        }
    }
    paths.retain(|p| p.extension().is_some_and(|e| e == "json"));
    paths.sort();
    Ok(paths)
}

#[test]
fn riding_scenarios_are_well_formed() -> Result {
    let paths = scenario_paths()?;
    assert!(paths.len() > 1);
    for path in paths {
        let scenario: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
        let name = scenario["name"].as_str().ok_or("name")?;
        let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("stem")?;
        assert!(stem.ends_with(name), "{stem} must end with its name {name}");
        GridWorld::from_scenario(&scenario)?;
        steps(&scenario)?;
        if let Some(mount) = scenario.get("mount") {
            let kind = mount["name"].as_str().ok_or("mount name")?;
            assert!(passenger_attachment(kind).is_some(), "no seat on {kind}");
        }
    }
    Ok(())
}

#[test]
fn riding_matches_vanilla_1_21_11_tick_for_tick() -> Result {
    let paths = scenario_paths()?
        .into_iter()
        .filter(|path| !path.file_stem().is_some_and(|s| s == "00_warmup"))
        .collect::<Vec<_>>();
    if paths.is_empty() {
        return Err("no behavior scenarios".into());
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

const LATE_SET: &str = "1.21.11-ride-late-mount";
/// How many ticks after the mount are compared: the walk the vehicle was in and the server's
/// motion packets are over long before.
const LATE_RIDDEN_TICKS: usize = 20;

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

/// Hands the tick's clientbound packets about entities to the entity store, in order, and
/// returns the id of an entity that was spawned.
fn apply_packets(store: &mut EntityStore, want: &Value) -> Result<Option<i32>> {
    let mut spawned = None;
    for p in want["packets"].as_array().ok_or("packets")? {
        let kind = p["type"].as_str().unwrap_or("");
        let class = p["class"].as_str().unwrap_or("");
        let wire = || -> Result<Vec<u8>> { unhex(p["wire"].as_str().ok_or("wire")?) };
        match (kind, class) {
            ("recv_add_entity", _) => {
                let bytes = wire()?;
                let packet = SpawnEntity::decode_body(&mut bytes.as_slice())?;
                spawned = Some(packet.entity_id);
                store.spawn(&packet);
            }
            ("recv_move_entity", "Pos") => {
                let bytes = wire()?;
                store.move_rel(&MoveEntityPos::decode_body(&mut bytes.as_slice())?);
            }
            ("recv_move_entity", "PosRot") => {
                let bytes = wire()?;
                store.move_rel_rot(&MoveEntityPosRot::decode_body(&mut bytes.as_slice())?);
            }
            ("recv_move_entity", "Rot") => {
                let bytes = wire()?;
                store.rotate(&MoveEntityRot::decode_body(&mut bytes.as_slice())?);
            }
            ("recv_set_passengers", _) => {
                let bytes = wire()?;
                store.set_passengers(&SetPassengers::decode_body(&mut bytes.as_slice())?);
            }
            ("recv_set_entity_motion", _) => {
                let bytes = wire()?;
                store.set_velocity(&SetEntityMotion::decode_body(&mut bytes.as_slice())?);
            }
            ("recv_entity_position_sync", _) => {
                let bytes = wire()?;
                store.sync_position(&SyncEntityPosition::decode_body(&mut bytes.as_slice())?);
            }
            _ => {}
        }
    }
    Ok(spawned)
}

fn status_name(status: BoatStatus) -> &'static str {
    match status {
        BoatStatus::InWater => "IN_WATER",
        BoatStatus::UnderWater => "UNDER_WATER",
        BoatStatus::UnderFlowingWater => "UNDER_FLOWING_WATER",
        BoatStatus::OnLand => "ON_LAND",
        BoatStatus::InAir => "IN_AIR",
    }
}

fn compare_waiting(waiting: &Waiting, seen: &Value, boat: bool, diffs: &mut Vec<String>) -> Result {
    for (i, axis) in ["x", "y", "z"].iter().enumerate() {
        compare(
            &format!("client vehicle {axis}"),
            waiting.position()[i].to_bits(),
            hex64(&seen[*axis])?,
            diffs,
        );
        let key = format!("motion_{axis}");
        compare(
            &format!("client vehicle {key}"),
            waiting.velocity()[i].to_bits(),
            hex64(&seen[key.as_str()])?,
            diffs,
        );
    }
    if boat {
        let ours = waiting.status().map(status_name);
        let theirs = seen["status"].as_str();
        if ours != theirs {
            diffs.push(format!(
                "client vehicle status: ours {ours:?} vs vanilla {theirs:?}"
            ));
        }
    }
    Ok(())
}

fn compare_late_mount(mount: &Mount, v: &Value, diffs: &mut Vec<String>) -> Result {
    for (i, axis) in ["x", "y", "z"].iter().enumerate() {
        compare(
            &format!("vehicle {axis}"),
            mount.position[i].to_bits(),
            hex64(&v[*axis])?,
            diffs,
        );
        let key = format!("motion_{axis}");
        compare(
            &format!("vehicle {key}"),
            mount.velocity[i].to_bits(),
            hex64(&v[key.as_str()])?,
            diffs,
        );
    }
    for (what, ours) in [("yaw", mount.yaw), ("pitch", mount.pitch)] {
        if ours.to_bits() != hex32(&v[what])? {
            diffs.push(format!(
                "vehicle {what}: ours {ours} vs vanilla {}",
                f32_at(v, what)?
            ));
        }
    }
    if mount.on_ground != v["on_ground"].as_bool().ok_or("on_ground")? {
        diffs.push(format!("vehicle on_ground: ours {}", mount.on_ground));
    }
    Ok(())
}

fn late_mount(v: &Value, entity: &Entity, name: &str) -> Result<Mount> {
    let kind = MountKind::of(name).ok_or_else(|| format!("{name} is not a mount"))?;
    let size = mako_world_v774::sizes::entity_size(name).ok_or("entity size")?;
    let stats = MountStats {
        speed: f64_at(v, "movement_speed")?,
        jump_strength: v
            .get("jump_strength")
            .map(|_| f64_at(v, "jump_strength"))
            .transpose()?
            .unwrap_or(0.0),
        step_height: f64_at(v, "step_height")?,
    };
    let mut mount = Mount::new(
        kind,
        entity.position,
        [0.0; 3],
        entity.yaw,
        0.0,
        (size.width, size.height),
        stats,
    );
    mount.on_ground = entity.on_ground;
    Ok(mount)
}

/// The place the real client's Move Vehicle of this tick carried, as bits.
fn steered_place(want: &Value) -> Result<Option<[u64; 3]>> {
    let Some(packet) = want["packets"]
        .as_array()
        .ok_or("packets")?
        .iter()
        .find(|p| p["type"].as_str() == Some("steer"))
    else {
        return Ok(None);
    };
    let bytes = unhex(packet["wire"].as_str().ok_or("wire")?)?;
    let at = |i: usize| -> Result<u64> {
        let slice = bytes.get(i * 8..i * 8 + 8).ok_or("short Move Vehicle")?;
        Ok(u64::from_be_bytes(slice.try_into()?))
    };
    Ok(Some([at(0)?, at(1)?, at(2)?]))
}

enum LateSeat {
    Boat(Boat),
    Mount(Mount, Option<String>),
}

/// A vehicle the server spawns, lets the client see for a while and then seats the rider on:
/// the entity store and the waiting vehicle follow the recorded packets, and once the rider
/// sits down the vehicle is compared with the real client's every tick. With `carry` false the
/// vehicle starts from nothing at the mount, like the client did before it followed vehicles.
fn replay_late(path: &Path, carry: bool) -> Result<Vec<String>> {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let name = scenario["name"].as_str().ok_or("name")?;
    let trace_path = dir("traces", LATE_SET).join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(
        &fs::read_to_string(&trace_path)
            .map_err(|e| format!("missing trace {} ({e})", trace_path.display()))?,
    )?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let (initial, recorded) = ticks.split_first().ok_or("empty trace")?;
    let world = GridWorld::from_scenario(&scenario)?;
    let vehicle_name = scenario["events"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|event| event["server_vehicle"]["name"].as_str())
        .ok_or("server_vehicle")?;
    let is_boat = vehicle::is_boat(vehicle_name);
    let inputs: Vec<(Input, Option<f32>, Option<f32>)> = steps(&scenario)?
        .into_iter()
        .flat_map(|step| std::iter::repeat_n((step.input, step.yaw, step.pitch), step.ticks))
        .collect();
    let mut yaw = f32_at(initial, "yaw")?;
    let mut pitch = f32_at(initial, "pitch")?;
    let mut store = EntityStore::new();
    let mut vehicle_id = None;
    let mut waiting: Option<Waiting> = None;
    let mut seat: Option<LateSeat> = None;
    let mut last_motions = 0;
    let mut ridden = 0usize;
    for (tick, want) in recorded.iter().enumerate() {
        if let Some(id) = apply_packets(&mut store, want)? {
            vehicle_id = Some(id);
        }
        let (input, step_yaw, step_pitch) = *inputs
            .get(tick)
            .ok_or_else(|| format!("{name}: trace has more ticks than the scenario"))?;
        if let Some((_, to_yaw, to_pitch)) = teleport_in(want)? {
            yaw = to_yaw;
            pitch = to_pitch;
        }
        if let Some(y) = step_yaw {
            yaw = y;
        }
        if let Some(p) = step_pitch {
            pitch = p;
        }
        let Some(entity) = vehicle_id.and_then(|id| store.get(id)) else {
            continue;
        };
        let mut diffs = Vec::new();
        let v = want.get("vehicle");
        if v.is_none() {
            if let Some(w) = &mut waiting {
                w.observe(entity, !entity.passengers.is_empty());
            } else {
                waiting = Some(Waiting::new(entity, is_boat));
            }
            let w = waiting.as_mut().ok_or("waiting")?;
            w.tick(&world);
            if let Some(seen) = want.get("client_vehicle") {
                compare_waiting(w, seen, is_boat, &mut diffs)?;
            }
        } else if let Some(v) = v {
            let mut place = None;
            if seat.is_none() {
                if let Some(w) = &mut waiting {
                    w.observe(entity, !entity.passengers.is_empty());
                } else {
                    waiting = Some(Waiting::new(entity, is_boat));
                }
                let w = waiting.take().ok_or("waiting")?;
                last_motions = entity.motions;
                seat = Some(if is_boat {
                    LateSeat::Boat(if carry {
                        w.boat()
                    } else {
                        Boat::new(entity.position, entity.yaw)
                    })
                } else {
                    let mut mount = late_mount(v, entity, vehicle_name)?;
                    if carry {
                        w.carry_into(&mut mount);
                    }
                    mount.set_cold(v["data"]["18"].as_str() == Some("true"));
                    LateSeat::Mount(mount, v["data"]["18"].as_str().map(str::to_string))
                });
            } else if carry && entity.motions != last_motions {
                last_motions = entity.motions;
                match &mut seat {
                    Some(LateSeat::Boat(boat)) => boat.velocity = entity.velocity,
                    Some(LateSeat::Mount(mount, _)) => mount.velocity = entity.velocity,
                    None => {}
                }
            }
            match &mut seat {
                Some(LateSeat::Boat(boat)) => {
                    boat.tick(&world);
                    place = Some(boat.move_packet().position);
                    compare_boat(boat, v, &mut diffs)?;
                    boat.set_keys(input);
                }
                Some(LateSeat::Mount(mount, cold)) => {
                    let now = v["data"]["18"].as_str();
                    if now != cold.as_deref()
                        && let Some(now) = now
                    {
                        mount.set_cold(now == "true");
                        *cold = Some(now.to_string());
                    }
                    mount.tick(&world, yaw, pitch);
                    place = Some(mount.move_packet().position);
                    compare_late_mount(mount, v, &mut diffs)?;
                    mount.set_keys(rider_keys(input));
                }
                None => {}
            }
            if carry
                && let Some(place) = place
                && let Some(sent) = steered_place(want)?
            {
                for (axis, (ours, theirs)) in ["x", "y", "z"].iter().zip(place.iter().zip(sent)) {
                    compare(
                        &format!("sent vehicle {axis}"),
                        ours.to_bits(),
                        theirs,
                        &mut diffs,
                    );
                }
            }
            ridden += 1;
        }
        if let Some(first) = diffs.first() {
            return Ok(vec![format!("{name} tick {tick}: {first}")]);
        }
        if ridden >= LATE_RIDDEN_TICKS {
            return Ok(Vec::new());
        }
    }
    Err(format!("{name}: the rider never sat down").into())
}

fn late_paths() -> Result<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(dir("scenarios", LATE_SET))? {
        paths.push(entry?.path());
    }
    paths.retain(|p| {
        p.extension().is_some_and(|e| e == "json")
            && !p.file_stem().is_some_and(|s| s == "00_warmup")
    });
    paths.sort();
    Ok(paths)
}

#[test]
fn late_mount_scenarios_are_well_formed() -> Result {
    let paths = late_paths()?;
    assert!(paths.len() >= 13);
    for path in paths {
        let scenario: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
        let name = scenario["name"].as_str().ok_or("name")?;
        let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("stem")?;
        assert!(stem.ends_with(name), "{stem} must end with its name {name}");
        GridWorld::from_scenario(&scenario)?;
        steps(&scenario)?;
        let events = scenario["events"].as_array().ok_or("events")?;
        let summoned = events
            .iter()
            .find(|e| e["server_vehicle"].is_object())
            .ok_or("server_vehicle")?;
        let ridden = events
            .iter()
            .find(|e| e["server_ride"].as_bool() == Some(true))
            .ok_or("server_ride")?;
        assert!(ridden["tick"].as_i64() > summoned["tick"].as_i64());
    }
    Ok(())
}

#[test]
fn a_vehicle_boarded_late_keeps_what_the_client_did_to_it() -> Result {
    let mut failures = Vec::new();
    for path in late_paths()? {
        failures.extend(replay_late(&path, true).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    assert!(
        failures.is_empty(),
        "first mismatch per scenario:\n{}",
        failures.join("\n")
    );
    Ok(())
}

#[test]
fn boarding_late_from_nothing_is_not_what_vanilla_does() -> Result {
    for name in [
        "boat_late_5",
        "boat_late_14",
        "strider_ground_late_14",
        "pig_late_14",
    ] {
        let found = late_paths()?
            .into_iter()
            .find(|path| {
                path.file_stem()
                    .is_some_and(|s| s.to_string_lossy().ends_with(name))
            })
            .ok_or("scenario")?;
        let failures = replay_late(&found, false)?;
        assert!(
            !failures.is_empty(),
            "{name} matches without the carried state"
        );
    }
    Ok(())
}
