//! View bobbing of 1.21.11 against the real client: the walk phase (`walkDist`, `walkDistO`) and the
//! bob amount (`bob`, `oBob`) the camera and the hand read, recorded every tick by `tools/oracle-1211`
//! with the scenario flag `hand` (`scenarios/1.21.11-hand-bob`: walking, sprinting, jumping, sneaking,
//! walking into a wall and through water). The model gets the same facts our player gives it (how far
//! the player moved in the tick, its horizontal speed with the fluid push, on ground, swimming).

use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::Path;

use glam::Vec3;
use mako_assets::ItemDisplay;
use mako_client_v774::v774_bob::{BobTick, ViewBob};
use mako_physics_v774::collision::push_block_boxes;
use mako_physics_v774::{Aabb, BlockPhysics, CollisionWorld, FluidState, Input, Player, Pose};
use mako_render::first_person::{Bobbing, HandPose, hand_projection};
use mako_render::v774::hand::display_matrix;
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-hand-bob";

fn f32_of(v: &Value) -> Result<f32> {
    Ok(f32::from_bits(u32::from_str_radix(
        v.as_str().ok_or("expected hex float")?,
        16,
    )?))
}

fn f64_of(v: &Value) -> Result<f64> {
    Ok(f64::from_bits(u64::from_str_radix(
        v.as_str().ok_or("expected hex double")?,
        16,
    )?))
}

/// The scenario's stone and water. The pool has spread: its upper layers pour over the edge, so
/// the ring around it holds falling water, and from there the floor gets one level lower for every
/// block of distance, up to seven.
struct Pool {
    stone: HashMap<(i32, i32, i32), bool>,
    water: HashMap<(i32, i32, i32), FluidState>,
}

impl Pool {
    fn load(name: &str) -> Result<Self> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("scenarios")
            .join(SET)
            .join(format!("{name}.json"));
        let scenario: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
        let mut stone = HashMap::new();
        let mut water = HashMap::new();
        for block in scenario["blocks"].as_array().ok_or("blocks")? {
            let corner = |key: &str| -> Result<[i32; 3]> {
                let v: [i32; 3] = serde_json::from_value(block[key].clone())?;
                Ok(v)
            };
            let (from, to) = (corner("from")?, corner("to")?);
            let is_water = block["state"].as_str() == Some("minecraft:water");
            for x in from[0]..=to[0] {
                for y in from[1]..=to[1] {
                    for z in from[2]..=to[2] {
                        if is_water {
                            water.insert((x, y, z), FluidState::SOURCE);
                        } else {
                            stone.insert((x, y, z), true);
                        }
                    }
                }
            }
        }
        let floor = 4;
        let falling = FluidState {
            amount: 8,
            falling: true,
        };
        let mut edge: Vec<_> = water.keys().filter(|c| c.1 == floor).copied().collect();
        for distance in 0u8..=7 {
            let mut next = Vec::new();
            for (x, y, z) in edge {
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let cell = (x + dx, y, z + dz);
                    if !stone.contains_key(&cell) && !water.contains_key(&cell) {
                        let state = if distance == 0 {
                            falling
                        } else {
                            FluidState::from_level(distance)
                        };
                        water.insert(cell, state);
                        next.push(cell);
                    }
                }
            }
            edge = next;
        }
        Ok(Self { stone, water })
    }
}

impl CollisionWorld for Pool {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        if self.stone.contains_key(&(x, y, z)) {
            BlockPhysics::SOLID
        } else {
            BlockPhysics::AIR
        }
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> FluidState {
        self.water
            .get(&(x, y, z))
            .copied()
            .unwrap_or(FluidState::NONE)
    }

    fn is_loaded(&self, _: i32, _: i32) -> bool {
        true
    }
}

/// The horizontal speed the bob reads in the tick after `before`: our physics runs that tick and
/// reports the motion with the water's push.
fn start_speed(before: &Value, pool: &Pool) -> Result<f64> {
    let mut player = Player::new(
        f64_of(&before["x"])?,
        f64_of(&before["y"])?,
        f64_of(&before["z"])?,
        f32_of(&before["yaw"])?,
        f32_of(&before["pitch"])?,
    );
    player.velocity = [
        f64_of(&before["motion_x"])?,
        f64_of(&before["motion_y"])?,
        f64_of(&before["motion_z"])?,
    ];
    player.on_ground = before["on_ground"].as_bool().ok_or("on_ground")?;
    player.pose = match before["pose"].as_str() {
        Some("CROUCHING") => Pose::Crouching,
        Some("SWIMMING") => Pose::Swimming,
        _ => Pose::Standing,
    };
    player.tick(Input::default(), pool);
    Ok(player.start_motion[0].hypot(player.start_motion[2]))
}

struct Report {
    ticks: usize,
    moving: usize,
    worst_phase: f32,
    worst_amount: f32,
    problems: Vec<String>,
}

fn replay(name: &str) -> Result<Report> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces")
        .join(SET)
        .join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(&fs::read_to_string(&path)?)?;
    let ticks = trace["ticks"].as_array().ok_or("ticks")?;
    let pool = Pool::load(name)?;
    let mut report = Report {
        ticks: 0,
        moving: 0,
        worst_phase: 0.0,
        worst_amount: 0.0,
        problems: Vec::new(),
    };
    let mut bob: Option<ViewBob> = None;
    let mut previous = [0.0f64; 2];
    let mut on_ground = true;
    let mut swimming = false;
    for (i, tick) in ticks.iter().enumerate() {
        let hand = &tick["hand"];
        let walked = f32_of(&hand["walk_dist"])?;
        let amount = f32_of(&hand["bob"])?;
        let x = f64_of(&tick["x"])?;
        let z = f64_of(&tick["z"])?;
        let Some(model) = bob.as_mut() else {
            bob = Some(ViewBob::started_at(walked, amount));
            previous = [x, z];
            on_ground = tick["on_ground"].as_bool().ok_or("on_ground")?;
            swimming = tick["pose"].as_str() == Some("SWIMMING");
            continue;
        };
        let speed = start_speed(&ticks[i - 1], &pool)?;
        let moved = (x - previous[0]).hypot(z - previous[1]);
        previous = [x, z];
        model.tick(BobTick {
            moved,
            speed,
            on_ground,
            swimming,
            dead: false,
            riding: false,
        });
        // The real client reads the ground flag and the pose the tick started with (the previous
        // tick's end).
        on_ground = tick["on_ground"].as_bool().ok_or("on_ground")?;
        swimming = tick["pose"].as_str() == Some("SWIMMING");
        let ours = model.sample(0.0);
        let real_amount_before = f32_of(&hand["bob_o"])?;
        let sample_end = model.sample(1.0);
        let dp = (ours.walked - walked).abs();
        let da = (sample_end.amount - amount)
            .abs()
            .max((ours.amount - real_amount_before).abs());
        report.ticks += 1;
        if moved > 1e-9 {
            report.moving += 1;
        }
        report.worst_phase = report.worst_phase.max(dp);
        report.worst_amount = report.worst_amount.max(da);
        if dp > 0.0 || da > 0.0 {
            report.problems.push(format!(
                "{name} tick {i}: phase ours {} real {walked}, amount ours {} real {amount}, previous amount real {real_amount_before}",
                ours.walked, sample_end.amount
            ));
        }
    }
    Ok(report)
}

#[test]
fn walk_phase_and_bob_amount_match_the_real_client() -> Result {
    let mut all = Vec::new();
    let mut moving = 0;
    for name in ["01_walk", "02_jump_sneak", "03_wall", "04_water"] {
        let r = replay(name)?;
        eprintln!(
            "{name}: {} ticks ({} moving), worst phase {:e}, worst amount {:e}",
            r.ticks, r.moving, r.worst_phase, r.worst_amount
        );
        moving += r.moving;
        all.extend(r.problems);
    }
    assert!(moving > 150, "only {moving} moving ticks");
    assert!(
        all.is_empty(),
        "{} differences, first:\n{}",
        all.len(),
        all.iter().take(8).cloned().collect::<Vec<_>>().join("\n")
    );
    Ok(())
}

/// The sprinting sword on two real 854x480 frames (`1.21.11-shots-bob` `02_sprint`, Oracle run
/// 50589605172): its leftmost and topmost pixels. The amount is the recorded 0.1; the walk phase is
/// the one the frame was drawn with, which lags the recorded tick because the real client runs
/// several ticks between two frames there, so it is fitted: one number for two measured ones.
#[test]
fn the_sprinting_hand_fits_the_real_frames() {
    let display = ItemDisplay {
        rotation: [0.0, -90.0, 25.0],
        translation: [1.13 / 16.0, 3.2 / 16.0, 1.13 / 16.0],
        scale: [0.68; 3],
    };
    let projection = hand_projection(854.0 / 480.0);
    for (walked, left, top) in [(2.640, 637.0, 177.0), (2.773, 642.0, 200.0)] {
        let pose = HandPose {
            bobbing: Bobbing {
                walked,
                amount: 0.1,
                tilt: 0.0,
            },
            ..HandPose::default()
        };
        let matrix = projection * pose.item_modern() * display_matrix(&display);
        let pixel = |x: f32, y: f32| {
            let p = matrix.project_point3(Vec3::new(x / 16.0, y / 16.0, 8.5 / 16.0));
            [(p.x + 1.0) * 427.0, (1.0 - p.y) * 240.0]
        };
        let (ours_left, ours_top) = (pixel(2.0, 10.0)[0], pixel(16.0, 16.0)[1]);
        assert!(
            (ours_left - left).abs() <= 1.0,
            "left {ours_left} vs {left}"
        );
        assert!((ours_top - top).abs() <= 1.0, "top {ours_top} vs {top}");
    }
}
