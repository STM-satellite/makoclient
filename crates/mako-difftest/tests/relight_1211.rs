//! Light after block changes against the real 1.21.11 client: the chunk packets it got, then the
//! block states of a box after every step of the `1.21.11-relight-dimension` scenarios, with the
//! sky and block light the client had worked out for them. Ours must be equal cell for cell.

#![allow(clippy::expect_used, clippy::type_complexity)]

use mako_protocol::Packet;
use mako_protocol::v774::chunk::ChunkData;
use mako_world_v774::{Dimension, World};

fn runs(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for run in text.split(',') {
        let (value, count) = run.split_once('*').expect("a run");
        let count: usize = count.parse().expect("a count");
        out.extend(std::iter::repeat_n(
            value.parse::<u32>().expect("a value"),
            count,
        ));
    }
    out
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

fn replay(record: &str, dimension: Dimension, has_sky_light: bool) {
    let mut world = World::new(dimension);
    world.set_has_sky_light(has_sky_light);
    world.track_light_changes();
    let mut step = "";
    let mut bounds = [0i32; 6];
    let mut cells: Vec<[i32; 3]> = Vec::new();
    let mut wrong = Vec::new();
    let mut boxes: Vec<([i32; 6], Vec<u32>, Vec<u32>, Vec<u32>)> = Vec::new();
    let mut lines = record.lines().peekable();
    while let Some(line) = lines.next() {
        let (kind, rest) = line.split_once(' ').expect("a record");
        match kind {
            "chunk" => {
                let chunk = ChunkData::decode(&hex(rest)).expect("a chunk packet");
                world.load_chunk(&chunk).expect("loads");
            }
            "step" => step = rest,
            "box" => {
                for (slot, value) in bounds.iter_mut().zip(rest.split(' ')) {
                    *slot = value.parse().expect("a bound");
                }
                let mut layer = |kind: &str| {
                    let line = lines.next().expect("a layer");
                    runs(line.strip_prefix(kind).expect(kind).trim_start())
                };
                let states = layer("states");
                let sky = layer("sky");
                let block = layer("block");
                boxes.push((bounds, states, sky, block));
            }
            other => panic!("unknown record {other}"),
        }
        if boxes.is_empty() || lines.peek().is_some_and(|next| next.starts_with("box ")) {
            continue;
        }
        // The whole step is read: change the blocks, work out the light, compare.
        for (bounds, states, _, _) in &boxes {
            let [x0, y0, z0, x1, y1, z1] = *bounds;
            cells.clear();
            for y in y0..=y1 {
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        cells.push([x, y, z]);
                    }
                }
            }
            for (&[x, y, z], &state) in cells.iter().zip(states) {
                if world.block(x, y, z).is_some_and(|now| now != state) {
                    assert!(world.set_block(x, y, z, state));
                }
            }
        }
        world.relight(&mut Vec::new());
        for (bounds, _, sky, block) in boxes.drain(..) {
            let [x0, y0, z0, x1, y1, z1] = bounds;
            let mut i = 0;
            for y in y0..=y1 {
                for z in z0..=z1 {
                    for x in x0..=x1 {
                        let ours = (
                            world.sky_light(x, y, z).map(u32::from),
                            world.block_light(x, y, z).map(u32::from),
                        );
                        if ours != (Some(sky[i]), Some(block[i])) {
                            wrong.push(format!(
                                "{step} {x} {y} {z}: real {}/{} ours {ours:?}",
                                sky[i], block[i]
                            ));
                        }
                        i += 1;
                    }
                }
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} cells differ, first: {:#?}",
        wrong.len(),
        &wrong[..wrong.len().min(40)]
    );
}

#[test]
fn light_after_changes_in_the_overworld() {
    replay(
        include_str!("../traces/1.21.11-relight/02_overworld.txt"),
        Dimension::OVERWORLD,
        true,
    );
}

#[test]
fn light_after_changes_in_the_nether() {
    replay(
        include_str!("../traces/1.21.11-relight/01_nether.txt"),
        Dimension::NETHER,
        false,
    );
}

/// Timing only: `cargo test -p mako-difftest --release --test relight_1211 speed -- --ignored --nocapture`.
#[test]
#[ignore = "timing"]
fn relight_speed() {
    let mut world = World::new(Dimension::OVERWORLD);
    for line in include_str!("../traces/1.21.11-relight/02_overworld.txt").lines() {
        if let Some(packet) = line.strip_prefix("chunk ") {
            let chunk = ChunkData::decode(&hex(packet)).expect("a chunk packet");
            world.load_chunk(&chunk).expect("loads");
        }
    }
    world.track_light_changes();
    let mut dirty = Vec::new();
    let mut time = |label: &str, blocks: &[[i32; 3]], state: u32| {
        let mut spent = [Vec::new(), Vec::new()];
        for _ in 0..21 {
            for (times, state) in spent.iter_mut().zip([state, 0]) {
                let start = std::time::Instant::now();
                for &[x, y, z] in blocks {
                    world.set_block(x, y, z, state);
                }
                dirty.clear();
                world.relight(&mut dirty);
                times.push(start.elapsed().as_secs_f64() * 1e3);
            }
        }
        for (what, times) in ["placed", "removed"].iter().zip(&mut spent) {
            times.sort_by(f64::total_cmp);
            println!(
                "{label} {what}: median {:.3} ms, worst {:.3} ms",
                times[10], times[20]
            );
        }
    };
    let glowstone = 6815;
    time("torch in the open", &[[4002, 20, 2]], 3169);
    time("glowstone in the open", &[[4002, 20, 2]], glowstone);
    time("stone high over a platform", &[[4002, 200, 2]], 1);
    let cube: Vec<[i32; 3]> = (0..1000)
        .map(|i| [3998 + i % 10, 20 + i / 100, -2 + i / 10 % 10])
        .collect();
    time("1000 stone", &cube, 1);
}
