//! The block sampler against the real 1.21.11 client: the blocks of the `sampler_*` scenarios
//! of `1.21.11-particles-events2`, and how many particles of each sort they made.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use mako_client_v774::v774_ambient::{Ambient, Sample};
use mako_client_v774::v774_effects::Effects;
use mako_particles::{Behaviour, Particle};
use mako_world_v774::registry::BlockRegistry;
use mako_world_v774::{Column, Dimension, Section, World};
use serde_json::{Value, json};

/// The scenario's blocks in a world, with a registry of just the states it names.
fn scene(name: &str) -> (World, BlockRegistry, [f64; 3]) {
    let path = format!(
        "{}/scenarios/1.21.11-particles-events2/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(path).expect("scenario");
    let scenario: Value = serde_json::from_str(&text).expect("json");
    let blocks = scenario["blocks"].as_array().unwrap();
    let mut states = vec!["minecraft:air".to_string()];
    for block in blocks {
        let state = block["state"].as_str().unwrap().to_string();
        if !states.contains(&state) {
            states.push(state);
        }
    }
    let mut report: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for (id, state) in states.iter().enumerate() {
        let (block, properties) = state.split_once('[').unwrap_or((state, ""));
        let mut properties: BTreeMap<&str, &str> = properties
            .trim_end_matches(']')
            .split(',')
            .filter_map(|p| p.split_once('='))
            .collect();
        // A liquid the scenario places without saying is a source.
        if block == "minecraft:water" {
            properties.entry("level").or_insert("0");
        }
        let entry = report.entry(block).or_default();
        let default = entry.is_empty();
        entry.push(json!({"id": id, "default": default, "properties": properties}));
    }
    let report: BTreeMap<&str, Value> = report
        .into_iter()
        .map(|(block, states)| (block, json!({ "states": states })))
        .collect();
    let registry =
        BlockRegistry::from_blocks_report(&serde_json::to_vec(&report).unwrap()).unwrap();
    let dimension = Dimension::OVERWORLD;
    let mut world = World::new(dimension);
    for x in -3..3 {
        for z in -2..4 {
            world.insert_column(
                x,
                z,
                Column {
                    sections: vec![Section::Uniform(0); dimension.sections()],
                    biomes: Vec::new(),
                    sky_light: Vec::new(),
                    block_light: Vec::new(),
                    block_entities: Default::default(),
                },
            );
        }
    }
    for block in blocks {
        let state = block["state"].as_str().unwrap();
        let id = states.iter().position(|s| s == state).unwrap();
        let corner = |key: &str, axis: usize| block[key][axis].as_i64().unwrap() as i32;
        let span = |axis| {
            let (a, b) = (corner("from", axis), corner("to", axis));
            a.min(b)..=a.max(b)
        };
        for x in span(0) {
            for y in span(1) {
                for z in span(2) {
                    world.set_block(x, y, z, id as _);
                }
            }
        }
    }
    let start = ["x", "y", "z"].map(|k| scenario["start"][k].as_f64().unwrap());
    (world, registry, start)
}

/// Everything the sampler itself makes around the start over `ticks` ticks (what those
/// particles make later is not counted).
fn made(name: &str, ticks: u32) -> Vec<Particle> {
    let (world, registry, feet) = scene(name);
    let mut ambient = Ambient::default();
    let mut out = Vec::new();
    for tick in 0..ticks {
        let mut effects = Effects::new(u64::from(tick) * 7919 + 1);
        effects.set_viewer([feet[0], feet[1] + 1.62, feet[2]]);
        let sample = Sample {
            feet,
            night: false,
            game_time: i64::from(tick),
            raining: false,
            thundering: false,
            held: None,
            biome_name: &|_| None,
        };
        ambient.tick(&world, &registry, &mut effects, &sample);
        out.extend_from_slice(effects.particles());
    }
    out
}

#[track_caller]
fn about(what: &str, ours: usize, real: usize) {
    let allowed = real / 4 + 20;
    assert!(
        ours.abs_diff(real) <= allowed,
        "{what}: {ours} against {real}"
    );
}

#[test]
fn block_emitter_rates_match_vanilla_1_21_11() {
    let hanging = |p: &Particle| matches!(p.behaviour, Behaviour::Hang { .. });
    let popping = |p: &Particle| matches!(p.behaviour, Behaviour::LavaSmoke);
    // Torches at growing distances: flames and smoke.
    about("torches", made("sampler_distance", 1580).len(), 1960);
    // Furnaces, fire, redstone, portals of light, mycelium and the rest.
    about("blocks", made("sampler_blocks_a", 780).len(), 1797);
    // A pool of lava and two layers of water lying on a floor with air under it, and the
    // lava's own surface.
    let lava = made("sampler_lava", 780);
    about(
        "drips through the floor",
        lava.iter().filter(|p| hanging(p)).count(),
        704,
    );
    about("lava pops", lava.iter().filter(|p| popping(p)).count(), 49);
    // Under a lava ceiling: the orange drips alone (the recording's water ran over the edges
    // and dripped through the floor below, which this still scene does not).
    let cooling = |p: &&Particle| {
        matches!(p.behaviour, Behaviour::Hang { cooling: true, .. }) && p.pos[1] > 6.0
    };
    let ceiling = made("sampler_drips", 580);
    about(
        "lava ceiling drips",
        ceiling.iter().filter(cooling).count(),
        170,
    );
    about("underwater", made("sampler_underwater", 140).len(), 286);
}
