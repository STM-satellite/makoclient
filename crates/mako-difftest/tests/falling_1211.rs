//! Primed TNT and falling blocks compared with what the real 1.21.11 client drew.
//!
//! `tools/oracle-1211` records the matrix, overlay and block of every block an entity hands to
//! the renderer (`record_model: true`), for each frame. The scenarios are in
//! `crates/mako-difftest/scenarios/1.21.11-shots-tnt-falling` (oracle run 51201288844).
//!
//! The recording has no partial tick, so a frame's part of the tick is read from the height of
//! something that falls in the same frame. Positions are recorded with six decimals and the spawn
//! motion is quantised by the protocol, hence the tolerances.

use std::error::Error;
use std::fs;
use std::path::Path;

use mako_physics_v774::{Aabb, BlockPhysics, CollisionWorld, Falling, FallingState};
use mako_render::v774::primed;
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

/// The camera of the scenes, and the overlay value of a white block.
const EYE: [f64; 3] = [0.5, 5.62, 0.5];
const WHITE: i64 = 655_375;
/// The first tick the world runs again after `tick unfreeze`.
const FIRST: i64 = 12;

/// One drawn block: its feet, its size, whether it is white.
#[derive(Debug, Clone, Copy)]
struct Drawn {
    feet: [f64; 3],
    size: f64,
    white: bool,
}

fn trace(name: &str) -> Result<Vec<Value>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-tnt-falling")
        .join(format!("{name}.json"));
    let json: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    Ok(json["ticks"].as_array().ok_or("ticks")?.clone())
}

fn drawn(tick: &Value, block: &str) -> Vec<Drawn> {
    let submitted = tick["submitted"].as_array().map_or(&[][..], Vec::as_slice);
    submitted
        .iter()
        .filter(|s| s["block"].as_str().is_some_and(|b| b.contains(block)))
        .map(|s| {
            let m = |i: usize| s["matrix"][i].as_f64().unwrap_or(f64::NAN);
            let size = m(0);
            Drawn {
                feet: [
                    m(12) + EYE[0] + size / 2.0,
                    m(13) + EYE[1] - 0.5 + size / 2.0,
                    m(14) + EYE[2] + size / 2.0,
                ],
                size,
                white: s["overlay"].as_i64() == Some(WHITE),
            }
        })
        .collect()
}

/// The scenes' concrete floor, its top at y 4.
struct Floor;

impl CollisionWorld for Floor {
    fn is_loaded(&self, _x: i32, _z: i32) -> bool {
        true
    }

    fn block_physics(&self, _x: i32, y: i32, _z: i32) -> BlockPhysics {
        if y == 3 {
            BlockPhysics::SOLID
        } else {
            BlockPhysics::AIR
        }
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        mako_physics_v774::collision::push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
    }
}

/// Where a block is after each client tick.
fn path(position: [f64; 3], velocity: [f64; 3], ticks: usize) -> Vec<[f64; 3]> {
    let mut block = Falling::new(FallingState {
        position,
        velocity,
        no_gravity: false,
    });
    let mut scratch = Vec::new();
    let mut out = vec![position];
    for _ in 0..ticks {
        block.tick(&Floor, &mut scratch);
        out.push(block.position());
    }
    out
}

/// The time, in ticks, at which `path` is at height `y` on its way down.
fn time_at(path: &[[f64; 3]], y: f64) -> Option<f64> {
    path.windows(2).enumerate().find_map(|(n, pair)| {
        let [from, to] = [pair[0][1], pair[1][1]];
        (from > to && (to - 1e-6..=from + 1e-6).contains(&y))
            .then(|| n as f64 + (from - y) / (from - to))
    })
}

#[test]
fn the_fuse_swells_and_flashes_with_the_part_of_the_tick() -> Result {
    let fall = path([2.0, 9.0, 11.0], [0.0; 3], 14);
    let mut frames = 0;
    for tick in trace("t03_fuse_runs")? {
        if tick["tick"].as_i64() < Some(FIRST) {
            continue;
        }
        for tnt in drawn(&tick, "tnt") {
            let time = time_at(&fall, tnt.feet[1]).ok_or("off the path")?;
            // The left one was summoned with 14 ticks, the right one with 17.
            let fuse = if tnt.feet[0] < 0.0 { 14.0 } else { 17.0 };
            let left = (fuse - time) as f32;
            assert!(
                (f64::from(primed::swell(left)) - tnt.size).abs() < 2e-4,
                "{left}: {tnt:?}"
            );
            // Too close to the change to tell the side from six decimals.
            let edge = (left / 5.0 - (left / 5.0).round()).abs() * 5.0;
            if edge > 0.01 {
                assert_eq!(primed::flashes(left), tnt.white, "{left}: {tnt:?}");
            }
            frames += 1;
        }
    }
    assert!(frames > 60, "{frames}");
    Ok(())
}

#[test]
fn a_thrown_tnt_and_sand_take_the_real_path() -> Result {
    let sand_path = path([0.5, 9.0, 9.5], [0.0; 3], 20);
    let tnt_path = path([-3.0, 5.0, 9.0], [0.2, 0.3, 0.0], 60);
    let other_path = path([3.5, 7.0, 9.0], [0.0, 0.0, 0.1], 60);
    let near = |path: &[[f64; 3]], time: f64, feet: [f64; 3]| {
        let n = time.floor() as usize;
        let t = time - time.floor();
        (0..3).all(|i| {
            let at = path[n][i] + (path[n + 1][i] - path[n][i]) * t;
            (at - feet[i]).abs() < 4e-3
        })
    };
    let mut frames = 0;
    let mut rest = None;
    for tick in trace("t05_landing")? {
        let tnts = drawn(&tick, "tnt");
        if tick["tick"].as_i64() < Some(FIRST) {
            continue;
        }
        for sand in drawn(&tick, "sand") {
            let Some(time) = time_at(&sand_path, sand.feet[1]) else {
                return Err(format!("sand off its path: {sand:?}").into());
            };
            // Each frame hands over both TNT in the place that belongs to its time.
            for path in [&tnt_path, &other_path] {
                assert!(
                    tnts.iter().any(|t| near(path, time, t.feet)),
                    "{time}: {tnts:?}"
                );
            }
            frames += 1;
        }
        rest = tnts.iter().find(|t| t.feet[0] < 1.0).copied().or(rest);
    }
    assert!(frames > 40, "{frames}");
    let rest = rest.ok_or("no TNT at the end")?.feet;
    let ours = tnt_path[60];
    assert!(
        (0..3).all(|i| (rest[i] - ours[i]).abs() < 4e-3),
        "{rest:?} {ours:?}"
    );
    Ok(())
}
