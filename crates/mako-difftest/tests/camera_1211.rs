//! The F5 camera of 1.21.11 against the real client: per scenario where the third-person camera
//! ends up (`camera_pos` in the oracle trace) for the player's eye, look and the blocks around
//! (`crates/mako-difftest/scenarios/1.21.11-camera`, traces recorded by `tools/oracle-1211`).

use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use mako_client_v774::v774_view::{CameraWorld, Perspective, view_for};
use mako_physics_v774::{Aabb, BlockPhysics, BlockPhysicsTable, CollisionWorld, WorldCollider};
use mako_protocol::Packet;
use mako_protocol::codec::{write_i16, write_i32, write_i64, write_u8, write_var_int};
use mako_protocol::v774::chunk::{ChunkData, LIGHT_ARRAY_BYTES};
use mako_world_v774::{BlockRegistry, Dimension, World};
use serde_json::{Map, Value, json};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-camera";
const TRACE_HINT: &str = "record it with tools/oracle-1211 (see docs/17-minecraft-1-21-11.md)";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn double(v: &Value) -> Result<f64> {
    Ok(f64::from_bits(u64::from_str_radix(
        v.as_str().ok_or("expected hex double")?,
        16,
    )?))
}

fn float(v: &Value) -> Result<f32> {
    Ok(f32::from_bits(u32::from_str_radix(
        v.as_str().ok_or("expected hex float")?,
        16,
    )?))
}

/// The boxes of one block shape, in block-local coordinates.
type Shape = Vec<[f64; 6]>;

/// `None` for shapes this test does not model (stairs, doors, open trapdoors, small blocks).
fn shape_of(state: &str) -> Option<Shape> {
    let name = state.split('[').next().unwrap_or(state);
    Some(match name {
        "minecraft:stone" | "minecraft:barrier" | "minecraft:ice" | "minecraft:oak_leaves" => {
            vec![[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]]
        }
        // Glass blocks the player but not the camera.
        "minecraft:glass" | "minecraft:red_stained_glass" | "minecraft:tinted_glass" => vec![],
        // A pane or bars without neighbours is a thin post.
        "minecraft:glass_pane" | "minecraft:iron_bars" => {
            vec![[0.4375, 0.0, 0.4375, 0.5625, 1.0, 0.5625]]
        }
        "minecraft:oak_fence" => {
            vec![[0.375, 0.0, 0.375, 0.625, 1.5, 0.625]]
        }
        "minecraft:oak_fence_gate" if state.contains("open=false") => {
            vec![[0.375, 0.0, 0.375, 0.625, 1.5, 0.625]]
        }
        "minecraft:oak_fence_gate" => vec![],
        "minecraft:cobblestone_wall" => vec![[0.25, 0.0, 0.25, 0.75, 1.5, 0.75]],
        "minecraft:stone_slab" => {
            if state.contains("type=top") {
                vec![[0.0, 0.5, 0.0, 1.0, 1.0, 1.0]]
            } else {
                vec![[0.0, 0.0, 0.0, 1.0, 0.5, 1.0]]
            }
        }
        "minecraft:oak_trapdoor" if state.contains("open=false") => {
            vec![[0.0, 0.0, 0.0, 1.0, 0.1875, 1.0]]
        }
        "minecraft:snow" | "minecraft:white_carpet" | "minecraft:cobweb" => vec![],
        _ => return None,
    })
}

struct Grid {
    cells: HashMap<(i32, i32, i32), Shape>,
}

impl CollisionWorld for Grid {
    fn block_physics(&self, _x: i32, _y: i32, _z: i32) -> BlockPhysics {
        BlockPhysics::AIR
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        for b in self.cells.get(&(x, y, z)).into_iter().flatten() {
            let (fx, fy, fz) = (f64::from(x), f64::from(y), f64::from(z));
            out.push(Aabb::new(
                fx + b[0],
                fy + b[1],
                fz + b[2],
                fx + b[3],
                fy + b[4],
                fz + b[5],
            ));
        }
    }

    fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
        true
    }
}

fn grid(scenario: &Value) -> Result<Option<Grid>> {
    let mut cells = HashMap::new();
    for b in scenario["blocks"].as_array().ok_or("blocks")? {
        let corner = |key: &str| -> Result<[i32; 3]> {
            let list = b[key].as_array().ok_or("corner")?;
            let at =
                |i: usize| -> Result<i32> { Ok(i32::try_from(list[i].as_i64().ok_or("int")?)?) };
            Ok([at(0)?, at(1)?, at(2)?])
        };
        let (from, to) = (corner("from")?, corner("to")?);
        let Some(shape) = shape_of(b["state"].as_str().ok_or("state")?) else {
            return Ok(None);
        };
        for x in from[0].min(to[0])..=from[0].max(to[0]) {
            for y in from[1].min(to[1])..=from[1].max(to[1]) {
                for z in from[2].min(to[2])..=from[2].max(to[2]) {
                    cells.insert((x, y, z), shape.clone());
                }
            }
        }
    }
    Ok(Some(Grid { cells }))
}

/// Whether the scenario was checked (`false`: it holds a shape this test does not model).
fn check(name: &str) -> Result<bool> {
    let scenario_path = root()
        .join("scenarios")
        .join(SET)
        .join(format!("{name}.json"));
    let scenario: Value = serde_json::from_str(&fs::read_to_string(&scenario_path)?)?;
    let trace_path = root().join("traces").join(SET).join(format!("{name}.json"));
    let text = fs::read_to_string(&trace_path)
        .map_err(|e| format!("cannot read {}: {e}; {TRACE_HINT}", trace_path.display()))?;
    let trace: Value = serde_json::from_str(&text)?;
    let tick = trace["ticks"]
        .as_array()
        .and_then(|t| t.last())
        .ok_or("ticks")?;
    let eye = [
        double(&tick["x"])?,
        double(&tick["y"])? + f64::from(float(&tick["eye_height"])?),
        double(&tick["z"])?,
    ];
    let (yaw, pitch) = (float(&tick["yaw"])?, float(&tick["pitch"])?);
    let perspective = match tick["camera_type"].as_str().ok_or("camera_type")? {
        "THIRD_PERSON_BACK" => Perspective::Back,
        "THIRD_PERSON_FRONT" => Perspective::Front,
        other => return Err(format!("unexpected camera type {other}").into()),
    };
    let Some(world) = grid(&scenario)? else {
        return Ok(false);
    };
    let mut boxes = Vec::new();
    let view = view_for(perspective, &world, eye, yaw, pitch, &mut boxes);
    let want: Vec<f64> = tick["camera_pos"]
        .as_array()
        .ok_or("camera_pos")?
        .iter()
        .map(double)
        .collect::<Result<_>>()?;
    for axis in 0..3 {
        assert!(
            (view.eye[axis] - want[axis]).abs() < 1e-3,
            "{name}: axis {axis} ours {:?} real {want:?}",
            view.eye
        );
    }
    let want_yaw = float(&tick["camera_yaw"])?;
    let want_pitch = float(&tick["camera_pitch"])?;
    assert!(
        (view.yaw - want_yaw).abs() < 1e-3 && (view.pitch - want_pitch).abs() < 1e-3,
        "{name}: look ours ({}, {}) real ({want_yaw}, {want_pitch})",
        view.yaw,
        view.pitch
    );
    Ok(true)
}

#[test]
fn the_camera_clips_like_the_real_client() -> Result {
    let dir = root().join("traces").join(SET);
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map_err(|e| format!("cannot read {}: {e}; {TRACE_HINT}", dir.display()))?
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            name.strip_suffix(".json").map(str::to_string)
        })
        .collect();
    names.sort();
    assert!(names.len() >= 40, "only {} camera traces", names.len());
    let mut checked = 0;
    for name in &names {
        checked += usize::from(check(name)?);
    }
    assert!(
        checked >= 30,
        "only {checked} camera scenarios were checked"
    );
    Ok(())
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

/// A block report holding exactly the states the scenario uses (the client's own shape table
/// reads block names and properties, nothing else).
fn block_report(states: &[String]) -> Vec<u8> {
    let mut by_block: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for state in states {
        let name = state.split('[').next().unwrap_or(state).to_string();
        by_block.entry(name).or_default().push(state.clone());
    }
    let mut report = Map::new();
    report.insert(
        "minecraft:air".to_string(),
        json!({"states": [{"id": 0, "default": true}]}),
    );
    let mut next_id = 1u32;
    for (block, variants) in by_block {
        if block == "minecraft:air" {
            continue;
        }
        let list: Vec<Value> = variants
            .iter()
            .enumerate()
            .map(|(i, state)| {
                let props: Map<String, Value> = state
                    .split_once('[')
                    .map(|(_, rest)| rest.trim_end_matches(']'))
                    .unwrap_or("")
                    .split(',')
                    .filter_map(|p| p.split_once('='))
                    .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
                    .collect();
                let id = next_id + i as u32;
                json!({"id": id, "default": i == 0, "properties": props})
            })
            .collect();
        next_id += list.len() as u32;
        report.insert(block, json!({"states": list}));
    }
    serde_json::to_vec(&Value::Object(report)).unwrap_or_default()
}

struct Built {
    world: World,
    blocks: BlockRegistry,
    physics: BlockPhysicsTable,
}

fn build_world(scenario: &Value, name: &str) -> Result<Built> {
    let mut states: Vec<String> = Vec::new();
    for b in scenario["blocks"].as_array().ok_or("blocks")? {
        let state = b["state"].as_str().ok_or("state")?.to_string();
        if !states.contains(&state) {
            states.push(state);
        }
    }
    let blocks = BlockRegistry::from_blocks_report(&block_report(&states))?;
    let physics = BlockPhysicsTable::new(&blocks);
    let mut world = World::new(Dimension::OVERWORLD);
    for chunk_x in -2..=4 {
        for chunk_z in -2..=4 {
            world.load_chunk(&empty_chunk(chunk_x, chunk_z)?)?;
        }
    }
    for b in scenario["blocks"].as_array().ok_or("blocks")? {
        let corner = |key: &str| -> Result<[i32; 3]> {
            let list = b[key].as_array().ok_or("corner")?;
            let at =
                |i: usize| -> Result<i32> { Ok(i32::try_from(list[i].as_i64().ok_or("int")?)?) };
            Ok([at(0)?, at(1)?, at(2)?])
        };
        let (from, to) = (corner("from")?, corner("to")?);
        let state = blocks
            .state_by_name(b["state"].as_str().ok_or("state")?)
            .ok_or("missing state")?;
        for x in from[0].min(to[0])..=from[0].max(to[0]) {
            for y in from[1].min(to[1])..=from[1].max(to[1]) {
                for z in from[2].min(to[2])..=from[2].max(to[2]) {
                    // Blocks outside the loaded square do not matter to the camera.
                    let _ = world.set_block(x, y, z, state);
                }
            }
        }
    }
    let _ = name;
    Ok(Built {
        world,
        blocks,
        physics,
    })
}

/// The same scenarios against the client's own collision shapes (`CameraWorld` over a real
/// `WorldCollider`), so stairs, doors, open trapdoors and the small blocks count too.
fn check_with_client_shapes(name: &str) -> Result {
    let scenario: Value = serde_json::from_str(&fs::read_to_string(
        root()
            .join("scenarios")
            .join(SET)
            .join(format!("{name}.json")),
    )?)?;
    let trace: Value = serde_json::from_str(&fs::read_to_string(
        root().join("traces").join(SET).join(format!("{name}.json")),
    )?)?;
    let built = build_world(&scenario, name)?;
    let (world, blocks, physics) = (&built.world, &built.blocks, &built.physics);
    let tick = trace["ticks"]
        .as_array()
        .and_then(|t| t.last())
        .ok_or("ticks")?;
    let eye = [
        double(&tick["x"])?,
        double(&tick["y"])? + f64::from(float(&tick["eye_height"])?),
        double(&tick["z"])?,
    ];
    let (yaw, pitch) = (float(&tick["yaw"])?, float(&tick["pitch"])?);
    let perspective = match tick["camera_type"].as_str().ok_or("camera_type")? {
        "THIRD_PERSON_BACK" => Perspective::Back,
        "THIRD_PERSON_FRONT" => Perspective::Front,
        other => return Err(format!("unexpected camera type {other}").into()),
    };
    let collider = CameraWorld(WorldCollider::new(world, blocks).with_table(physics));
    let mut boxes = Vec::new();
    let view = view_for(perspective, &collider, eye, yaw, pitch, &mut boxes);
    let want: Vec<f64> = tick["camera_pos"]
        .as_array()
        .ok_or("camera_pos")?
        .iter()
        .map(double)
        .collect::<Result<_>>()?;
    for axis in 0..3 {
        assert!(
            (view.eye[axis] - want[axis]).abs() < 1e-3,
            "{name}: axis {axis} ours {:?} real {want:?}",
            view.eye
        );
    }
    Ok(())
}

#[test]
fn the_camera_clips_like_the_real_client_with_the_clients_own_shapes() -> Result {
    let dir = root().join("traces").join(SET);
    let mut names: Vec<String> = fs::read_dir(&dir)?
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            name.strip_suffix(".json").map(str::to_string)
        })
        .collect();
    names.sort();
    let mut failures = Vec::new();
    for name in &names {
        // The real run's anvil is a falling block: it dropped to the floor under the camera.
        if name.ends_with("_anvil") {
            continue;
        }
        if let Err(e) = std::panic::catch_unwind(|| check_with_client_shapes(name))
            .map_err(|_| format!("{name}: mismatch"))
            .and_then(|r| r.map_err(|e| e.to_string()))
        {
            failures.push(format!("{name}: {e}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} scenarios: {failures:#?}",
        failures.len(),
        names.len()
    );
    Ok(())
}

/// Every chunk counts as loaded (the glide scenarios fly far past the built world).
struct Loaded<W>(W);

impl<W: CollisionWorld> CollisionWorld for Loaded<W> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        self.0.block_physics(x, y, z)
    }
    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.0.block_boxes(x, y, z, out);
    }
    fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
        true
    }
}

const POSES: &str = "1.21.11-camera-poses";

fn hex_f32(v: &Value) -> Option<f32> {
    u32::from_str_radix(v.as_str()?, 16)
        .ok()
        .map(f32::from_bits)
}

/// The camera of the player while crawling, gliding, riding, swimming and sleeping: the real
/// camera lies on the line between the eye of one tick and the next (the frame is drawn between
/// ticks) with the eased eye height, 4 blocks back along the look, clipped by the blocks.
#[test]
fn the_camera_follows_the_poses_of_the_real_client() -> Result {
    let dir = root().join("traces").join(POSES);
    let Ok(entries) = fs::read_dir(&dir) else {
        eprintln!("no pose camera traces in {}", dir.display());
        return Ok(());
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| {
            entry
                .ok()?
                .file_name()
                .into_string()
                .ok()?
                .strip_suffix(".json")
                .map(str::to_string)
        })
        .collect();
    names.sort();
    let mut report = Vec::new();
    for name in names {
        let scenario: Value = serde_json::from_str(&fs::read_to_string(
            root()
                .join("scenarios")
                .join(POSES)
                .join(format!("{name}.json")),
        )?)?;
        let trace: Value =
            serde_json::from_str(&fs::read_to_string(dir.join(format!("{name}.json")))?)?;
        let Some(ticks) = trace["ticks"].as_array() else {
            continue;
        };
        if !ticks.iter().any(|t| t["camera_pos"].is_array()) {
            continue;
        }
        let built = build_world(&scenario, &name)?;
        let collider = Loaded(CameraWorld(
            WorldCollider::new(&built.world, &built.blocks).with_table(&built.physics),
        ));
        let mut worst: f64 = 0.0;
        let mut checked = 0;
        for i in 4..ticks.len().saturating_sub(1) {
            let t = &ticks[i];
            // The real camera catches up with an F5 press one frame later.
            if (1..=3).any(|k| ticks[i - k]["camera_type"] != t["camera_type"]) {
                continue;
            }
            let Some(perspective) = (match t["camera_type"].as_str() {
                Some("THIRD_PERSON_BACK") => Some(Perspective::Back),
                Some("THIRD_PERSON_FRONT") => Some(Perspective::Front),
                _ => None,
            }) else {
                continue;
            };
            let want: Vec<f64> = t["camera_pos"]
                .as_array()
                .ok_or("camera_pos")?
                .iter()
                .map(double)
                .collect::<Result<_>>()?;
            let pos = |k: usize| -> Result<[f64; 3]> {
                Ok([
                    double(&ticks[k]["x"])?,
                    double(&ticks[k]["y"])?,
                    double(&ticks[k]["z"])?,
                ])
            };
            let mut best = f64::MAX;
            for (a, b) in (i - 4..=i).map(|k| (k, k + 1)) {
                let (pa, pb) = (pos(a)?, pos(b)?);
                let (Some(height), Some(old)) = (
                    hex_f32(&ticks[b]["camera_eye_height"]),
                    hex_f32(&ticks[b]["camera_eye_height_old"]),
                ) else {
                    continue;
                };
                for step in 0..=1000 {
                    let f = f64::from(step) / 1000.0;
                    let eye_h = f64::from(old) + (f64::from(height) - f64::from(old)) * f;
                    let eye = [
                        pa[0] + (pb[0] - pa[0]) * f,
                        pa[1] + (pb[1] - pa[1]) * f + eye_h,
                        pa[2] + (pb[2] - pa[2]) * f,
                    ];
                    let mut boxes = Vec::new();
                    let (ya, yb) = (float(&ticks[a]["yaw"])?, float(&ticks[b]["yaw"])?);
                    let (pa_, pb_) = (float(&ticks[a]["pitch"])?, float(&ticks[b]["pitch"])?);
                    let yaw_f = ya + (yb - ya) * f as f32;
                    let pitch_f = pa_ + (pb_ - pa_) * f as f32;
                    let view = view_for(perspective, &collider, eye, yaw_f, pitch_f, &mut boxes);
                    let err = (0..3)
                        .map(|k| (view.eye[k] - want[k]).abs())
                        .fold(0.0, f64::max);
                    best = best.min(err);
                }
            }
            if best > 0.005 {
                eprintln!("  {name} tick {} err {best:.4}", t["tick"]);
            }
            worst = worst.max(best);
            checked += 1;
        }
        report.push(format!(
            "{name}: {checked} ticks, worst best-fit error {worst:.4}"
        ));
        assert!(
            checked > 10 && worst < 0.07,
            "{name}: {checked} ticks, worst error {worst}"
        );
    }
    eprintln!("{}", report.join("\n"));
    Ok(())
}

fn check_sleeping_position(name: &str, tick: &Value, world: &WorldCollider<'_>) -> Result {
    let eye = [
        double(&tick["x"])?,
        double(&tick["y"])? + f64::from(float(&tick["eye_height"])?),
        double(&tick["z"])?,
    ];
    let want: Vec<f64> = tick["camera_pos"]
        .as_array()
        .ok_or("camera_pos")?
        .iter()
        .map(double)
        .collect::<Result<_>>()?;
    let ours = if tick["camera_type"].as_str() == Some("FIRST_PERSON") {
        let lift = mako_client_v774::v774_view::SLEEPING_CAMERA_LIFT;
        [eye[0], eye[1] + lift, eye[2]]
    } else {
        let collider = CameraWorld(*world);
        let (yaw, pitch) = (float(&tick["yaw"])?, float(&tick["pitch"])?);
        let mut boxes = Vec::new();
        view_for(Perspective::Back, &collider, eye, yaw, pitch, &mut boxes).eye
    };
    for axis in 0..3 {
        assert!(
            (ours[axis] - want[axis]).abs() < 1e-3,
            "{name}: sleeping camera ours {ours:?} real {want:?}"
        );
    }
    Ok(())
}

/// The scenario with the blocks its `setblock` commands place (the sleep scenarios put the bed
/// down that way) added to its block list.
fn with_set_blocks(mut scenario: Value) -> Result<Value> {
    let mut placed = Vec::new();
    for event in scenario["events"].as_array().into_iter().flatten() {
        for command in event["commands"].as_array().into_iter().flatten() {
            let words: Vec<&str> = command.as_str().unwrap_or("").split_whitespace().collect();
            if let ["setblock", x, y, z, state] = words[..] {
                let at = [x.parse::<i64>()?, y.parse()?, z.parse()?];
                placed.push(json!({"from": at, "to": at, "state": state}));
            }
        }
    }
    scenario["blocks"]
        .as_array_mut()
        .ok_or("blocks")?
        .extend(placed);
    Ok(scenario)
}

/// The first person camera of a sleeping player looks 180 degrees from the direction the bed
/// faces (real client, `1.21.11-camera-sleep`): ours takes it from `bed_facing_yaw`.
#[test]
fn a_sleeping_camera_looks_from_the_bed_like_the_real_client() -> Result {
    let dir = root().join("traces").join("1.21.11-camera-sleep");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(());
    };
    let mut checked = 0;
    for entry in entries {
        let path = entry?.path();
        let name = path
            .file_stem()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let scenario: Value = serde_json::from_str(&fs::read_to_string(
            root()
                .join("scenarios")
                .join("1.21.11-camera-sleep")
                .join(format!("{name}.json")),
        )?)?;
        let trace: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
        let built = build_world(&with_set_blocks(scenario)?, &name)?;
        let collider = WorldCollider::new(&built.world, &built.blocks).with_table(&built.physics);
        let ticks = trace["ticks"].as_array().ok_or("ticks")?;
        let settled = ticks
            .iter()
            .rev()
            .find(|t| t["pose"].as_str() == Some("SLEEPING"))
            .ok_or("never slept")?;
        check_sleeping_position(&name, settled, &collider)?;
        // A run can begin with the player still in the bed of the scenario before it.
        let fresh = ticks
            .iter()
            .skip_while(|t| t["pose"].as_str() == Some("SLEEPING"));
        for t in fresh {
            if t["pose"].as_str() != Some("SLEEPING") || !name.ends_with("_first") {
                continue;
            }
            let feet = [double(&t["x"])?, double(&t["y"])?, double(&t["z"])?];
            let want = float(&t["camera_yaw"])?;
            // The camera turns to the bed one tick after the pose changes.
            if (want - 0.0).abs() < 1e-3 && name != "north_first" {
                continue;
            }
            let bed = mako_client_v774::v774_view::bed_facing_yaw(&collider, feet)
                .ok_or("no bed under the sleeper")?;
            let mut got = bed + 180.0;
            if got > 180.0 {
                got -= 360.0;
            }
            assert!(
                (got - want).abs() < 1e-3 || ((got - want).abs() - 360.0).abs() < 1e-3,
                "{name}: camera yaw {want}, bed gives {got}"
            );
            checked += 1;
        }
    }
    assert!(checked > 20, "checked {checked}");
    Ok(())
}
