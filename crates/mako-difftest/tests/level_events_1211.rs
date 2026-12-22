//! The particles of level events against the real 1.21.11 client, recorded by the oracle
//! (`scenarios/1.21.11-level-events` and `scenarios/1.21.11-particles-events`, reduced by
//! `tools/particle-events-reduce.py`).
//!
//! Every event is drawn many times. A single real firing is one sample of a random burst, so what
//! is compared is the average of our bursts' ranges with the recorded ranges: how many particles,
//! where they start, how fast, how long they live and how big they are.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

use mako_client_v774::v774_effects::Effects;
use mako_client_v774::v774_event_particles::{self as events, BoneMeal, EventBlock};
use mako_client_v774::v774_level_events;
use mako_client_v774::v774_more_particles::ItemTexture;
use mako_client_v774::v774_particles::Texture;
use mako_particles::Rng;
use serde_json::Value;

const REPEATS: usize = 40;
/// name in the fixture, slack in blocks, blocks a tick, ticks and blocks.
const MEASURES: [(&str, f64); 8] = [
    ("x", 0.12),
    ("y", 0.12),
    ("z", 0.12),
    ("xd", 0.012),
    ("yd", 0.012),
    ("zd", 0.012),
    ("life", 6.0),
    ("size", 0.03),
];

fn fixtures() -> Vec<(String, Value)> {
    [
        "1.21.11-level-events",
        "1.21.11-particles-events",
        "1.21.11-particles-events2",
    ]
    .iter()
    .flat_map(|dir| {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("traces")
            .join(dir)
            .join("events.json");
        let value: Value =
            serde_json::from_str(&fs::read_to_string(path).expect("fixture")).expect("json");
        value.as_object().unwrap().clone()
    })
    .collect()
}

/// What the event made, without what the block around it makes on its own at the same time:
/// underwater motes and drips far away, and the odd puff of a vault.
fn own(made: &Value) -> Vec<&Value> {
    let made = made.as_object().unwrap();
    let total: u64 = made.values().map(|g| g["n"].as_u64().unwrap()).sum();
    made.iter()
        .filter(|(class, group)| {
            !class.starts_with("SuspendedParticle")
                && !class.starts_with("DripParticle")
                && (total < 20 || group["n"].as_u64().unwrap() > 3)
        })
        .map(|(_, group)| group)
        .collect()
}

fn block_of(state: &str) -> EventBlock {
    let name = state.trim_start_matches("minecraft:");
    let (name, properties) = name.split_once('[').unwrap_or((name, ""));
    let property = |key: &str| {
        properties
            .trim_end_matches(']')
            .split(',')
            .filter_map(|pair| pair.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v)
    };
    EventBlock {
        composter: property("level").and_then(|v| v.parse().ok()),
        bone_meal: match name {
            "grass_block" => BoneMeal::Ground,
            "water" => BoneMeal::Water,
            "wheat" => BoneMeal::Plant(
                f64::from(
                    property("age")
                        .and_then(|v| v.parse::<u8>().ok())
                        .unwrap_or(0)
                        + 1,
                ) * 2.0
                    / 16.0,
            ),
            _ => BoneMeal::None,
        },
        full: matches!(name, "stone" | "copper_block"),
        // The smash throws pieces of the block it lands on.
        texture: Some(Texture {
            rect: [0.0; 4],
            tint: [1.0; 3],
        }),
    }
}

/// Count and ranges of one of our bursts.
fn burst(event: i32, data: i32, block: EventBlock, seed: u64) -> Option<(usize, [[f64; 2]; 8])> {
    let mut effects = Effects::new(seed);
    let mut rng = Rng::new(seed ^ 0x5DEECE66D);
    let at = [0, 0, 0];
    let eye = ItemTexture {
        solid: [0.0; 4],
        quarters: [[1.0; 3]; 4],
        texels: None,
    };
    events::draw(&mut effects, event, data, at, block, Some(&eye));
    v774_level_events::particles(event, data, at, &mut rng, &mut |dust, pos, velocity| {
        effects.level_particle(dust, pos, velocity);
    });
    let made = effects.particles();
    if made.is_empty() {
        return None;
    }
    let mut ranges = [[f64::MAX, f64::MIN]; 8];
    for p in made {
        let values = [
            p.pos[0],
            p.pos[1],
            p.pos[2],
            p.vel[0],
            p.vel[1],
            p.vel[2],
            f64::from(p.max_age),
            f64::from(p.scale) * 0.1,
        ];
        for (range, value) in ranges.iter_mut().zip(values) {
            range[0] = range[0].min(value);
            range[1] = range[1].max(value);
        }
    }
    Some((made.len(), ranges))
}

#[test]
fn level_event_particles_match_vanilla_1_21_11() {
    let mut failures = Vec::new();
    let mut compared = 0;
    let fixtures = fixtures();
    // The same event is recorded several times: one row alone holds too few particles to give a
    // range, so the repeats are read together.
    let mut groups: Vec<(&str, Vec<&Value>)> = Vec::new();
    for (scenario, rows) in &fixtures {
        for row in rows.as_array().unwrap() {
            if row["level_event"].is_null() {
                continue;
            }
            let same = |g: &(&str, Vec<&Value>)| {
                ["level_event", "data", "block"]
                    .iter()
                    .all(|k| g.1[0][*k] == row[*k])
            };
            match groups.iter_mut().find(|g| same(g)) {
                Some(group) => group.1.push(row),
                None => groups.push((scenario, vec![row])),
            }
        }
    }
    for (scenario, group) in groups {
        let event = group[0]["level_event"].as_i64().unwrap() as i32;
        // Block breaking has its own system, the potion burst and the emitters (shriek,
        // explosion emitter) their own tests.
        if matches!(event, 2001 | 2002 | 2007 | 3000 | 3007 | 3008) {
            continue;
        }
        // A composter's puff where there is no composter has no height to sit at.
        let under = group[0]["block"].as_str().unwrap();
        if event == 1500 && !under.contains("composter") {
            continue;
        }
        let data = group[0]["data"].as_i64().unwrap() as i32;
        let block = block_of(group[0]["block"].as_str().unwrap());
        let made: Vec<&Value> = group.iter().flat_map(|row| own(&row["made"])).collect();
        let real_count: f64 =
            made.iter().map(|g| g["n"].as_f64().unwrap()).sum::<f64>() / group.len() as f64;
        let real: Vec<[f64; 2]> = MEASURES
            .iter()
            .map(|(name, _)| {
                made.iter().fold([f64::MAX, f64::MIN], |range, group| {
                    [
                        range[0].min(group[*name][0].as_f64().unwrap()),
                        range[1].max(group[*name][1].as_f64().unwrap()),
                    ]
                })
            })
            .collect();
        let bursts: Vec<_> = (0..REPEATS)
            .filter_map(|i| {
                let mut all: Option<(f64, Vec<[f64; 2]>)> = None;
                for k in 0..group.len() {
                    let seed = 17 + (i * group.len() + k) as u64;
                    let one = burst(event, data, block, seed)?;
                    let into = all.get_or_insert((0.0, vec![[f64::MAX, f64::MIN]; MEASURES.len()]));
                    into.0 += one.0 as f64 / group.len() as f64;
                    for (range, new) in into.1.iter_mut().zip(one.1.iter()) {
                        *range = [range[0].min(new[0]), range[1].max(new[1])];
                    }
                }
                all
            })
            .collect();
        let label = format!("{scenario} event {event} data {data}");
        if made.is_empty() {
            if !bursts.is_empty() {
                failures.push(format!("{label}: real client made nothing, we do"));
            }
            continue;
        }
        if bursts.is_empty() {
            failures.push(format!("{label}: we make nothing, real made {real_count}"));
            continue;
        }
        compared += 1;
        let count = bursts.iter().map(|b| b.0).sum::<f64>() / bursts.len() as f64;
        // Sculk charges roll their number per face; a few faces make a wide spread.
        let allowed = match event {
            3006 => 0.9,
            // 10 to 19 sparks: a single row can sit at one end.
            3002 => 0.6,
            _ => 0.25,
        };
        if (count - real_count).abs() > real_count * allowed + 2.0 {
            failures.push(format!("{label}: count {count} against {real_count}"));
        }
        if real_count < 8.0 {
            continue;
        }
        // A vault fills itself with smoke of its own, anywhere inside, at the same time.
        let vault = group[0]["block"].as_str().unwrap().contains("vault");
        for (i, (name, slack)) in MEASURES.iter().enumerate() {
            if vault && i < 3 {
                continue;
            }
            let ours = [0, 1]
                .map(|end| bursts.iter().map(|b| b.1[i][end]).sum::<f64>() / bursts.len() as f64);
            // A few dozen particles rarely reach the ends of their range.
            let few = real_count * (group.len() as f64) < 30.0;
            let share = if few { 1.0 } else { 0.35 };
            let allowed = ((real[i][1] - real[i][0]) * share).max(*slack);
            if (ours[0] - real[i][0]).abs() > allowed || (ours[1] - real[i][1]).abs() > allowed {
                failures.push(format!(
                    "{label}: {name} {:.3}..{:.3} against {:.3}..{:.3}",
                    ours[0], ours[1], real[i][0], real[i][1]
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(compared >= 25, "only {compared} events compared");
}

/// `ev_17` to `ev_21`: the sound the real client played for each event sent to it.
#[test]
fn level_event_sounds_sent_by_hand_match_vanilla_1_21_11() {
    let text = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/1.21.11-particles-events/sounds.json"),
    )
    .expect("fixture");
    let rows: Value = serde_json::from_str(&text).expect("json");
    let mut rng = Rng::new(1);
    let mut compared = 0;
    for row in rows.as_array().unwrap() {
        let event = row["level_event"].as_i64().unwrap() as i32;
        // The portal's sound goes with the portal, and the sculk charge's is the game's.
        if matches!(event, 1032 | 3006 | 3008) {
            continue;
        }
        let data = row["data"].as_i64().unwrap() as i32;
        let ours = v774_level_events::sound(event, data)
            .or_else(|| v774_level_events::global_sound(event))
            .unwrap_or_else(|| panic!("event {event}: no sound"));
        assert_eq!(ours.event, row["sound"].as_str().unwrap(), "event {event}");
        assert_eq!(
            format!("{:?}", ours.category).to_lowercase(),
            row["category"].as_str().unwrap(),
            "event {event}"
        );
        let volume = row["volume"].as_f64().unwrap() as f32;
        assert!((ours.volume - volume).abs() < 1e-3, "event {event}: volume");
        let pitch = row["pitch"].as_f64().unwrap() as f32;
        let (low, high) = (0..2000)
            .map(|_| ours.pitch.roll(&mut rng))
            .fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p), h.max(p)));
        assert!(
            pitch >= low - 0.02 && pitch <= high + 0.02,
            "event {event}: pitch {pitch} outside {low}..{high}"
        );
        compared += 1;
    }
    assert!(compared >= 30, "only {compared} sounds compared");
}
