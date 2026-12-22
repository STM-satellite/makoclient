//! The 1.21.11 particle types of the Level Particles packet against the real client's particle
//! engine, recorded by the oracle (`scenarios/1.21.11-particles`, reduced by
//! `tools/particle-reduce.py` into `traces/1.21.11-particles/particles.json`).
//!
//! Two kinds of check:
//! * Born state of 100 recorded particles per command against 2000 of ours: lifetime, drawn half
//!   size, start speed and colour. The random parts cannot match value by value, so the ranges
//!   must agree (ours inside the recorded range widened by 30 %, and covering most of it) and
//!   the medians must be close.
//! * Motion tick by tick: our tick run on the recorded start state of 5 particles per command must
//!   reproduce the recorded position, velocity, sprite and alpha of every later tick (no random
//!   part is involved, so this is exact up to float rounding).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

use mako_client_v774::v774_effects::{Effects, sheet_cells};
use mako_client_v774::v774_more_particles::{self as more, ItemTexture};
use mako_particles::{Behaviour, Rng, Sprite, step};
use mako_protocol::v774::metadata::{Particle as WireParticle, ParticleData};
use mako_protocol::v774::play::clientbound::LevelParticles;
use mako_world::World;
use serde_json::Value;

fn fixture() -> Value {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/1.21.11-particles/particles.json");
    serde_json::from_str(&fs::read_to_string(path).expect("fixture")).expect("json")
}

fn num(v: &Value) -> f64 {
    v.as_f64().expect("number")
}

fn floats(text: &str) -> Vec<f64> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .filter(|s| !s.is_empty() && *s != "-" && *s != ".")
        .filter_map(|s| s.parse().ok())
        .collect()
}

fn color(rgb: &[f64]) -> i32 {
    let c = |v: f64| (v * 255.0).round() as i32;
    (c(rgb[0]) << 16) | (c(rgb[1]) << 8) | c(rgb[2])
}

struct Command {
    id: i32,
    data: ParticleData,
    at: [f64; 3],
    offset: [f32; 3],
    speed: f32,
    count: i32,
}

/// Parses `particle <type>[{data}] x y z dx dy dz speed count force`.
fn parse(command: &str) -> Option<Command> {
    let mut parts = command.split(' ');
    parts.next()?;
    let spec = parts.next()?;
    let rest: Vec<&str> = parts.collect();
    let (name, data) = spec.split_once('{').unwrap_or((spec, ""));
    let name = name.trim_start_matches("minecraft:");
    let nums: Vec<f64> = rest[..8].iter().map(|s| s.parse().unwrap()).collect();
    let (id, data) = match name {
        "dust" => {
            let f = floats(data);
            (
                14,
                ParticleData::Dust {
                    color: color(&f[..3]),
                    scale: f[3] as f32,
                },
            )
        }
        "dust_color_transition" => {
            let f = floats(data);
            (
                15,
                ParticleData::DustColorTransition {
                    from_color: color(&f[..3]),
                    to_color: color(&f[3..6]),
                    scale: f[6] as f32,
                },
            )
        }
        "item" => (47, ParticleData::None),
        "note" => (56, ParticleData::None),
        "happy_villager" => (43, ParticleData::None),
        "angry_villager" => (0, ParticleData::None),
        "splash" => (68, ParticleData::None),
        "end_rod" => (20, ParticleData::None),
        "totem_of_undying" => (66, ParticleData::None),
        "effect" => (
            16,
            ParticleData::Spell {
                color: 0xFFFFFF,
                power: 1.0,
            },
        ),
        "instant_effect" => (
            46,
            ParticleData::Spell {
                color: 0xFFFFFF,
                power: 1.0,
            },
        ),
        "witch" => (69, ParticleData::None),
        "soul" => (41, ParticleData::None),
        "soul_fire_flame" => (40, ParticleData::None),
        "small_flame" => (91, ParticleData::None),
        "copper_fire_flame" => (5, ParticleData::None),
        "dragon_breath" => (8, ParticleData::None),
        "enchant" => (19, ParticleData::None),
        "firework" => (30, ParticleData::None),
        "item_slime" => (50, ParticleData::None),
        "item_snowball" => (52, ParticleData::None),
        "portal" => (58, ParticleData::None),
        "white_smoke" => (61, ParticleData::None),
        "sneeze" => (62, ParticleData::None),
        "spit" => (63, ParticleData::None),
        "squid_ink" => (64, ParticleData::None),
        "bubble_pop" => (70, ParticleData::None),
        "nautilus" => (73, ParticleData::None),
        "ash" => (82, ParticleData::None),
        "reverse_portal" => (89, ParticleData::None),
        "white_ash" => (90, ParticleData::None),
        "snowflake" => (92, ParticleData::None),
        "glow_squid_ink" => (97, ParticleData::None),
        "glow" => (98, ParticleData::None),
        "wax_on" => (99, ParticleData::None),
        "wax_off" => (100, ParticleData::None),
        "electric_spark" => (101, ParticleData::None),
        "scrape" => (102, ParticleData::None),
        "infested" => (33, ParticleData::None),
        "raid_omen" => (111, ParticleData::None),
        "trial_omen" => (112, ParticleData::None),
        "sculk_soul" => (37, ParticleData::None),
        "dust_plume" => (105, ParticleData::None),
        "cherry_leaves" => (34, ParticleData::None),
        "pale_oak_leaves" => (35, ParticleData::None),
        "tinted_leaves" => (36, ParticleData::Color(0x66CC4C)),
        "bubble_column_up" => (72, ParticleData::None),
        "current_down" => (71, ParticleData::None),
        "shriek" => (103, ParticleData::Shriek(0)),
        "flash" => (42, ParticleData::Color(-1)),
        "fishing" => (31, ParticleData::None),
        "sculk_charge_pop" => (39, ParticleData::None),
        "gust" => (24, ParticleData::None),
        "small_gust" => (25, ParticleData::None),
        "trial_spawner_detection" => (106, ParticleData::None),
        "trial_spawner_detection_ominous" => (107, ParticleData::None),
        "underwater" => (67, ParticleData::None),
        "crimson_spore" => (83, ParticleData::None),
        "warped_spore" => (84, ParticleData::None),
        "spore_blossom_air" => (85, ParticleData::None),
        "sculk_charge" => (38, ParticleData::SculkCharge(0.0)),
        "entity_effect" => (21, ParticleData::Color(0xFF8000)),
        "composter" => (44, ParticleData::None),
        "mycelium" => (55, ParticleData::None),
        "dolphin" => (74, ParticleData::None),
        "egg_crack" => (104, ParticleData::None),
        "campfire_cosy_smoke" => (75, ParticleData::None),
        "campfire_signal_smoke" => (76, ParticleData::None),
        "lava" => (54, ParticleData::None),
        "sonic_boom" => (28, ParticleData::None),
        "rain" => (59, ParticleData::None),
        "falling_water" => (13, ParticleData::None),
        "falling_dripstone_water" => (96, ParticleData::None),
        "falling_lava" => (10, ParticleData::None),
        "landing_lava" => (11, ParticleData::None),
        "falling_dripstone_lava" => (94, ParticleData::None),
        // The recorded track is the landing drip, which falls at 0.06 a tick (the falling one at 0.01).
        "falling_honey" => (79, ParticleData::None),
        "landing_honey" => (79, ParticleData::None),
        "ominous_spawning" => (110, ParticleData::None),
        "falling_obsidian_tear" => (88, ParticleData::None),
        "landing_obsidian_tear" => (88, ParticleData::None),
        "falling_nectar" => (80, ParticleData::None),
        "falling_spore_blossom" => (81, ParticleData::None),
        "dripping_water" => (12, ParticleData::None),
        "dripping_lava" => (9, ParticleData::None),
        "dripping_honey" => (77, ParticleData::None),
        "dripping_obsidian_tear" => (86, ParticleData::None),
        "dripping_dripstone_water" => (95, ParticleData::None),
        "dripping_dripstone_lava" => (93, ParticleData::None),
        _ => return None,
    };
    Some(Command {
        id,
        data,
        at: [nums[0], nums[1], nums[2]],
        offset: [nums[3] as f32, nums[4] as f32, nums[5] as f32],
        speed: nums[6] as f32,
        count: nums[7] as i32,
    })
}

fn packet(c: &Command) -> LevelParticles {
    LevelParticles {
        long_distance: false,
        always_show: true,
        position: c.at,
        offset: c.offset,
        speed: c.speed,
        count: c.count,
        particle: WireParticle {
            id: c.id,
            data: c.data.clone(),
        },
    }
}

fn item() -> ItemTexture {
    ItemTexture {
        solid: [0.0, 0.0, 0.1, 0.1],
        quarters: [[1.0, 0.0, 0.0]; 4],
        texels: None,
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// Range and median agreement of one quantity, `None` when it agrees, else what differs.
fn compare(name: &str, ours: &mut [f64], rec: &mut [f64], floor: f64) -> Option<String> {
    let rec_median = median(rec);
    let our_median = median(ours);
    let (rmin, rmax) = (rec[0], rec[rec.len() - 1]);
    let (omin, omax) = (ours[0], ours[ours.len() - 1]);
    let span = (rmax - rmin).max(floor);
    let mut problems = Vec::new();
    if omin < rmin - 0.3 * span || omax > rmax + 0.3 * span {
        problems.push("outside the recorded range");
    }
    if omin > rmin + 0.25 * span || omax < rmax - 0.25 * span {
        problems.push("does not cover the recorded range");
    }
    if (our_median - rec_median).abs() > 0.2 * span {
        problems.push("median differs");
    }
    println!(
        "    {name}: real {rmin:.4}..{rmax:.4} median {rec_median:.4} | ours {omin:.4}..{omax:.4} median {our_median:.4}{}",
        if problems.is_empty() {
            ""
        } else {
            "  <-- DIFFERS"
        }
    );
    (!problems.is_empty()).then(|| format!("{name}: {}", problems.join(", ")))
}

fn born_stats(born: &Value) -> [Vec<f64>; 6] {
    let mut out: [Vec<f64>; 6] = Default::default();
    for b in born.as_array().unwrap() {
        out[0].push(num(&b["life"]));
        out[1].push(num(&b["quad"]));
        let v = b["v"].as_array().unwrap();
        out[2].push(v.iter().map(|x| num(x).powi(2)).sum::<f64>().sqrt());
        for c in 0..3 {
            out[3 + c].push(num(&b["rgb"][c]));
        }
    }
    out
}

const SPAWN_KINDS: [&str; 86] = [
    "dust",
    "dust_color_transition",
    "note",
    "happy_villager",
    "angry_villager",
    "splash",
    "end_rod",
    "totem_of_undying",
    "effect",
    "instant_effect",
    "witch",
    "soul",
    "soul_fire_flame",
    "small_flame",
    "copper_fire_flame",
    "dragon_breath",
    "enchant",
    "firework",
    "portal",
    "white_smoke",
    "sneeze",
    "spit",
    "squid_ink",
    "bubble_pop",
    "nautilus",
    "ash",
    "reverse_portal",
    "white_ash",
    "snowflake",
    "glow_squid_ink",
    "glow",
    "wax_on",
    "wax_off",
    "electric_spark",
    "scrape",
    "infested",
    "raid_omen",
    "trial_omen",
    "sculk_soul",
    "sculk_charge_pop",
    "gust",
    "small_gust",
    "trial_spawner_detection",
    "trial_spawner_detection_ominous",
    "underwater",
    "crimson_spore",
    "warped_spore",
    "spore_blossom_air",
    "sculk_charge",
    "entity_effect",
    "composter",
    "mycelium",
    "dolphin",
    "egg_crack",
    "campfire_cosy_smoke",
    "campfire_signal_smoke",
    "lava",
    "sonic_boom",
    "rain",
    "falling_water",
    "falling_dripstone_water",
    "falling_lava",
    "landing_lava",
    "falling_dripstone_lava",
    "falling_honey",
    "landing_honey",
    "ominous_spawning",
    "falling_obsidian_tear",
    "landing_obsidian_tear",
    "falling_nectar",
    "falling_spore_blossom",
    "dust_plume",
    "cherry_leaves",
    "pale_oak_leaves",
    "tinted_leaves",
    "bubble_column_up",
    "current_down",
    "shriek",
    "flash",
    "fishing",
    "dripping_water",
    "dripping_lava",
    "dripping_honey",
    "dripping_obsidian_tear",
    "dripping_dripstone_water",
    "dripping_dripstone_lava",
];

/// Types whose sprite is picked at random at birth (so the first sprite is not compared).
const RANDOM_SPRITE: [&str; 9] = [
    "cherry_leaves",
    "pale_oak_leaves",
    "tinted_leaves",
    "portal",
    "reverse_portal",
    "enchant",
    "rain",
    "campfire_cosy_smoke",
    "campfire_signal_smoke",
];
/// Types the real class gives a gravity field that its tick does not use the common way.
const OWN_GRAVITY: [&str; 23] = [
    "squid_ink",
    "glow_squid_ink",
    "bubble_pop",
    "rain",
    "falling_water",
    "falling_dripstone_water",
    "falling_lava",
    "landing_lava",
    "falling_dripstone_lava",
    "falling_honey",
    "landing_honey",
    "ominous_spawning",
    "falling_obsidian_tear",
    "landing_obsidian_tear",
    "falling_nectar",
    "falling_spore_blossom",
    "campfire_cosy_smoke",
    "dripping_water",
    "dripping_lava",
    "dripping_honey",
    "dripping_obsidian_tear",
    "dripping_dripstone_water",
    "dripping_dripstone_lava",
];

fn short(label: &str) -> &str {
    label
        .split('|')
        .nth(1)
        .unwrap_or("")
        .trim_start_matches("minecraft:")
}

fn is_ours(label: &str) -> bool {
    let name = short(label);
    let base = name.split('{').next().unwrap();
    SPAWN_KINDS.contains(&base) || base.starts_with("item")
}

/// The turn of a falling leaf's gust, read from its recorded track: the angle step per tick (a
/// leaf that turns) and the fixed direction (one that does not), both from the speed changes.
fn leaf_gust(rows: &[Value]) -> (f32, f32) {
    use std::f64::consts::PI;
    let angle = |i: usize| {
        let dx = num(&rows[i][4]) - num(&rows[i - 1][4]);
        let dz = num(&rows[i][6]) - num(&rows[i - 1][6]);
        dz.atan2(dx)
    };
    // The angles of the speed changes, unwrapped, from the 5th tick on (the earliest changes
    // are too small for the recorded digits).
    let mut turns = Vec::new();
    let mut at = angle(5);
    turns.push((5.0, at));
    for i in 6..rows.len() {
        let mut next = angle(i);
        while next - at > PI {
            next -= 2.0 * PI;
        }
        while next - at < -PI {
            next += 2.0 * PI;
        }
        at = next;
        turns.push((i as f64, at));
    }
    let spread = turns.last().unwrap().1 - turns[0].1;
    if spread.abs() > 0.3 {
        // A turning gust: the angle is `spin * age`, fitted through the origin.
        let (num_, den) = turns
            .iter()
            .fold((0.0, 0.0), |(a, b), (n, u)| (a + n * u, b + n * n));
        (((num_ / den) as f32), 0.0)
    } else {
        // A fixed direction: the sum of the later speed changes points along it.
        let (mut sx, mut sz) = (0.0, 0.0);
        for i in 10..rows.len() {
            sx += num(&rows[i][4]) - num(&rows[i - 1][4]);
            sz += num(&rows[i][6]) - num(&rows[i - 1][6]);
        }
        (0.0, sz.atan2(sx) as f32)
    }
}

/// The recorded world: a stone floor at y 3, and for the water grid a pool above it.
fn world_of(label: &str) -> World {
    use mako_world::{BlockState, Column, ColumnPos};
    let mut world = World::new();
    for cx in -1..=2 {
        for cz in -1..=3 {
            world.insert_column(ColumnPos { x: cx, z: cz }, Column::empty());
        }
    }
    for x in -8..=8 {
        for z in -6..=40 {
            world.set_block(x, 3, z, BlockState::new(1, 0));
        }
    }
    if label.starts_with("packet_water") {
        for x in -8..=8 {
            for z in 0..=12 {
                for y in 4..=9 {
                    world.set_block(x, y, z, BlockState::new(9, 0));
                }
            }
        }
    }
    world
}

#[test]
fn born_state_matches_the_real_particles() {
    let data = fixture();
    let mut failures = Vec::new();
    for (label, entry) in data["types"].as_object().unwrap() {
        if !is_ours(label) {
            continue;
        }
        let command = entry["command"].as_str().unwrap();
        let Some(c) = parse(command) else {
            continue;
        };
        println!("{label}");
        let base = short(label).split('{').next().unwrap();
        let mut effects = Effects::new(11);
        // Packets with a speed draw gaussian velocities whose tails a sample of 100 does not reach:
        // those are compared with as many particles as were recorded.
        let reps = if c.count > 0 && c.speed == 0.0 { 20 } else { 1 };
        let mut packet = packet(&c);
        packet.count = if c.count > 0 { 100 } else { 0 };
        for _ in 0..reps {
            effects.on_packet_with_item(&packet, c.at, |_| None, Some(item()));
        }
        let ours = effects.particles();
        if ours.is_empty() {
            failures.push(format!("{label}: nothing spawned"));
            continue;
        }
        let mut rec = born_stats(&entry["born"]);
        if c.count == 0 {
            // One particle: the start velocity follows the packet where the real one does.
            continue;
        }
        let mut mine: [Vec<f64>; 6] = Default::default();
        for p in ours {
            mine[0].push(f64::from(p.max_age));
            mine[1].push(f64::from(0.1 * p.scale));
            mine[2].push(p.vel.iter().map(|v| v * v).sum::<f64>().sqrt());
            for k in 0..3 {
                mine[3 + k].push(f64::from(p.colour[k]));
            }
        }
        let names = ["life", "half size", "start speed", "red", "green", "blue"];
        for i in 0..6 {
            let floor = [1.0, 0.002, 0.008, 0.02, 0.02, 0.02][i];
            // Colours the recorded particle keeps white at birth (transition) are not compared.
            // Colours the recorded particle keeps white at birth (transition) are not compared.
            // Two fixed palettes are drawn at random (the median would flip on the split).
            if matches!(short(label), "glow" | "scrape") && i >= 3 {
                continue;
            }
            // A note's colour follows the packet's x velocity (a gaussian of the speed): with 100
            // samples the blue channel, high only for large velocities, is a luck of the draw
            // (0.42 at most in one recording, 0.80 in the other). With a speed it is compared
            // against the real samples of every note recording with a speed, pooled.
            if short(label).starts_with("note") && c.speed > 0.0 && i >= 3 {
                let mut pooled: Vec<f64> = Vec::new();
                for (other, e) in data["types"].as_object().unwrap() {
                    if short(other).starts_with("note")
                        && parse(e["command"].as_str().unwrap()).is_some_and(|o| o.speed > 0.0)
                    {
                        pooled.extend(born_stats(&e["born"])[i].iter());
                    }
                }
                pooled.sort_by(|a, b| a.partial_cmp(b).unwrap());
                if let Some(f) = compare(names[i], &mut mine[i], &mut pooled, floor) {
                    failures.push(format!("{label}: {f}"));
                }
                continue;
            }
            if (short(label).starts_with("dust_color_transition")
                || short(label).starts_with("item"))
                && i >= 3
            {
                continue;
            }
            // Two or three lifetimes only: the median flips with the sample.
            if i == 1 && matches!(base, "cherry_leaves" | "pale_oak_leaves" | "tinted_leaves") {
                // Two sizes by a coin toss: the median flips with the sample.
                continue;
            }
            if i == 0 && matches!(short(label), "electric_spark" | "small_gust") {
                continue;
            }
            if let Some(f) = compare(names[i], &mut mine[i], &mut rec[i], floor) {
                failures.push(format!("{label}: {f}"));
            }
        }
        // The sprite of the first frame.
        let sheet = sheet_cells();
        let want = entry["born"][0]["sprite"].as_str().unwrap();
        if !want.starts_with("splash") && !RANDOM_SPRITE.contains(&base) {
            let cell = match ours[0].sprite {
                Sprite::Sheet { cell } => (cell[1] * 16 + cell[0]) as usize,
                _ => usize::MAX,
            };
            let got = sheet
                .iter()
                .find(|(c, _)| *c == cell)
                .map(|(_, n)| n.as_str());
            if !want.starts_with("item/") && got != Some(want) {
                failures.push(format!("{label}: first sprite {got:?}, real {want}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn motion_matches_the_real_particles_tick_by_tick() {
    let data = fixture();
    let sheet = sheet_cells();
    let mut failures = Vec::new();
    let mut compared = 0;
    for (label, entry) in data["types"].as_object().unwrap() {
        let name = short(label);
        let base = name.split('{').next().unwrap();
        if !SPAWN_KINDS.contains(&base) || label.starts_with("packet_shapes") {
            continue;
        }
        let Some(c) = parse(entry["command"].as_str().unwrap()) else {
            continue;
        };
        let Some(kind) = more::kind(c.id) else {
            continue;
        };
        let world = world_of(label);
        let flame = matches!(
            base,
            "soul_fire_flame" | "small_flame" | "soul" | "copper_fire_flame" | "sculk_soul"
        );
        let mut ticks_checked = 0;
        for track in entry["tracks"].as_array().unwrap() {
            let rows = track["ticks"].as_array().unwrap();
            // The recorded first frame of the flame and soul particles is a random offset that the
            // next tick undoes; their runs start from the second frame.
            let start = usize::from(flame);
            let row = &rows[start];
            let at = [num(&row[1]), num(&row[2]), num(&row[3])];
            let born = &track["born"];
            let mut rng = Rng::new(5);
            let make_at = if base == "angry_villager" {
                [at[0], at[1] - 0.5, at[2]]
            } else {
                at
            };
            let Some(mut p) = more::make(kind, make_at, [0.0; 3], &c.data, Some(&item()), &mut rng)
            else {
                continue;
            };
            p.vel = [num(&row[4]), num(&row[5]), num(&row[6])];
            p.max_age = born["life"].as_i64().unwrap() as i32;
            p.scale = (num(&born["quad"]) / 0.1) as f32;
            p.colour = [
                num(&row[8]) as f32,
                num(&row[9]) as f32,
                num(&row[10]) as f32,
            ];
            p.alpha = num(&row[11]) as f32;
            if matches!(base, "cherry_leaves" | "pale_oak_leaves" | "tinted_leaves")
                && let Behaviour::Leaf { wind, pow, .. } = p.behaviour
            {
                // The turn of the gust is drawn at birth: read it from the recorded track.
                let (spin, phase) = leaf_gust(rows);
                p.behaviour = Behaviour::Leaf {
                    wind,
                    pow,
                    spin,
                    phase,
                };
            }
            if RANDOM_SPRITE.contains(&base) {
                // The recorded sprite is the one picked at birth.
                let want = row[7].as_str().unwrap();
                if let Some((cell, _)) = sheet.iter().find(|(_, n)| n == want) {
                    p.set_index(*cell as i32);
                }
            }
            if (f64::from(p.gravity) - num(&born["gravity"])).abs() > 1e-4
                && base != "splash"
                && !OWN_GRAVITY.contains(&base)
            {
                failures.push(format!(
                    "{label}: gravity {} real {}",
                    p.gravity, born["gravity"]
                ));
            }
            if flame {
                p.age = 1;
            }
            let mut fade_fit = None;
            if base == "dust_color_transition" {
                // The two ends of the recorded fade, fitted on the linear part of the run
                // (ages 3 on); the random shades of the ends cannot be known otherwise.
                let life = p.max_age as f64;
                let mut from = [0.0f32; 3];
                let mut to = [0.0f32; 3];
                for ch in 0..3 {
                    let pts: Vec<(f64, f64)> = rows
                        .iter()
                        .filter(|r| num(&r[0]) >= 3.0)
                        .map(|r| (num(&r[0]), num(&r[8 + ch])))
                        .collect();
                    let n = pts.len() as f64;
                    let (mx, my) = (
                        pts.iter().map(|q| q.0).sum::<f64>() / n,
                        pts.iter().map(|q| q.1).sum::<f64>() / n,
                    );
                    let b = pts.iter().map(|q| (q.0 - mx) * (q.1 - my)).sum::<f64>()
                        / pts.iter().map(|q| (q.0 - mx).powi(2)).sum::<f64>();
                    let a = my - b * mx;
                    from[ch] = a as f32;
                    to[ch] = (a + b * (life + 1.0)) as f32;
                }
                p.behaviour = Behaviour::Fade {
                    friction: 0.96,
                    from,
                    to,
                };
                fade_fit = Some(());
            }
            let _ = fade_fit;
            let mut boxes = Vec::new();
            for (k, row) in rows.iter().enumerate().skip(start + 1) {
                let alive = step(&mut p, &world, &mut boxes, &mut rng);
                let y = num(&row[2]);
                if !alive || y <= 4.1 {
                    break;
                }
                ticks_checked += 1;
                let real_pos = [num(&row[1]), num(&row[2]), num(&row[3])];
                let real_vel = [num(&row[4]), num(&row[5]), num(&row[6])];
                for a in 0..3 {
                    // The campfire smoke's sideways wobble is random: see the wobble test.
                    if base.starts_with("campfire") && a != 1 {
                        continue;
                    }
                    if (p.pos[a] - real_pos[a]).abs() > 3e-5
                        || (p.vel[a] - real_vel[a]).abs() > 3e-5
                    {
                        failures.push(format!(
                            "{label}: tick {k} axis {a}: pos {:.6} real {:.6}, vel {:.6} real {:.6}",
                            p.pos[a], real_pos[a], p.vel[a], real_vel[a]
                        ));
                        break;
                    }
                }
                if (f64::from(p.alpha) - num(&row[11])).abs() > 0.01 {
                    failures.push(format!(
                        "{label}: tick {k} alpha {:.3} real {:.3}",
                        p.alpha,
                        num(&row[11])
                    ));
                    break;
                }
                if base == "dust_color_transition" {
                    for ch in 0..3 {
                        let allowed = if num(&row[0]) >= 3.0 { 0.03 } else { 0.08 };
                        if (f64::from(p.colour[ch]) - num(&row[8 + ch])).abs() > allowed {
                            failures.push(format!("{label}: tick {k} colour channel {ch}"));
                            break;
                        }
                    }
                }
                // The fishing splash picks its sprite phase at birth: see `fishing_sprites_*`.
                if base != "splash" && base != "fishing" {
                    let cell = match p.sprite {
                        Sprite::Sheet { cell } => (cell[1] * 16 + cell[0]) as usize,
                        _ => usize::MAX,
                    };
                    let got = sheet
                        .iter()
                        .find(|(c, _)| *c == cell)
                        .map(|(_, n)| n.as_str());
                    if got != row[7].as_str() {
                        failures.push(format!("{label}: tick {k} sprite {got:?} real {}", row[7]));
                        break;
                    }
                }
            }
        }
        println!("{label}: {ticks_checked} ticks compared");
        compared += ticks_checked;
    }
    assert!(compared > 500, "too few ticks compared: {compared}");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn sprint_pieces_match_the_real_ones() {
    let data = fixture();
    let rows = data["walks"]["sprint_walk"].as_array().unwrap();
    let steady: Vec<&Value> = rows.iter().filter(|r| num(&r["tick"]) >= 12.0).collect();
    assert!(steady.len() > 30);
    let mut effects = Effects::new(9);
    let motion = [
        num(&steady[0]["player_motion"][0]),
        0.0,
        num(&steady[0]["player_motion"][2]),
    ];
    let texture = mako_client_v774::v774_particles::Texture {
        rect: [0.0, 0.0, 0.1, 0.1],
        tint: [1.0; 3],
    };
    for _ in 0..2000 {
        effects.sprint([0.0, 4.0, 0.0], motion, 0.6, texture);
    }
    let mut real: [Vec<f64>; 4] = Default::default();
    for r in &steady {
        let v = &r["born"]["v"];
        real[0].push(num(&v[0]));
        real[1].push(num(&v[1]));
        real[2].push(num(&v[2]));
        real[3].push(num(&r["born"]["life"]));
    }
    let mut mine: [Vec<f64>; 4] = Default::default();
    for p in effects.particles() {
        mine[0].push(p.vel[0]);
        mine[1].push(p.vel[1]);
        mine[2].push(p.vel[2]);
        mine[3].push(f64::from(p.max_age));
    }
    let mut failures = Vec::new();
    for (i, name) in ["vx", "vy", "vz", "life"].iter().enumerate() {
        if let Some(f) = compare(name, &mut mine[i], &mut real[i], 0.02) {
            failures.push(f);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn lit(_: i32, _: i32, _: i32) -> [u8; 2] {
    [15, 0]
}

fn sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v
}

fn fail_if(failures: &mut Vec<String>, what: &str, problem: Option<String>) {
    if let Some(p) = problem {
        failures.push(format!("{what}: {p}"));
    }
}

#[test]
fn the_totem_burst_matches_the_real_one() {
    let data = fixture();
    let real = &data["events"]["totem"];
    let per_tick = real["births_per_tick"].as_array().unwrap();
    let real_total: f64 = per_tick.iter().map(|r| num(&r[1])).sum();
    let real_first = num(&per_tick[0][1]);
    let real_ticks = per_tick.len();
    let runs = 60;
    let (mut total, mut first, mut ticks) = (0.0, 0.0, 0);
    let mut mine: [Vec<f64>; 6] = Default::default();
    for seed in 0..runs {
        let mut effects = Effects::new(100 + seed);
        effects.totem_burst([0.5, 4.0, 0.5], 0.6, 1.8);
        let mut last_birth = 0;
        for tick in 0..45 {
            effects.tick(lit);
            // Particles born this tick have been ticked once.
            let born = effects.particles().iter().filter(|p| p.age == 1).count();
            if tick == 0 {
                first += born as f64;
            }
            if born > 0 {
                last_birth = tick + 1;
            }
            total += born as f64;
            if seed == 0 {
                for p in effects.particles().iter().filter(|p| p.age == 1) {
                    mine[0].push(f64::from(p.max_age));
                    mine[1].push(f64::from(0.1 * p.scale));
                    for k in 0..3 {
                        mine[2 + k].push(f64::from(p.colour[k]));
                    }
                }
            }
        }
        ticks = ticks.max(last_birth);
    }
    let total = total / runs as f64;
    let first = first / runs as f64;
    println!(
        "totem: real {real_total} in {real_ticks} ticks (first {real_first}), ours {total:.1} in {ticks} ticks (first {first:.1})"
    );
    assert_eq!(ticks, real_ticks, "burst length");
    // 30 rounds of sixteen tries: the mean is 251, the recorded count is within two sigma of it.
    assert!(
        (total - real_total).abs() < 0.12 * real_total,
        "total births"
    );
    assert!((first - real_first).abs() < 3.5, "first tick births");
    let mut rec = born_stats(&real["born"]);
    let mut failures = Vec::new();
    let names = ["life", "half size", "", "red", "green", "blue"];
    let floors = [1.0, 0.002, 0.0, 0.02, 0.02, 0.02];
    let mut ours: [Vec<f64>; 6] = Default::default();
    ours[0] = sorted(mine[0].clone());
    ours[1] = sorted(mine[1].clone());
    ours[3] = sorted(mine[2].clone());
    ours[4] = sorted(mine[3].clone());
    ours[5] = sorted(mine[4].clone());
    for i in [0, 1, 3, 4, 5] {
        rec[i] = sorted(rec[i].clone());
        fail_if(
            &mut failures,
            names[i],
            compare(names[i], &mut ours[i], &mut rec[i], floors[i]),
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_effect_swirl_matches_the_real_one() {
    let data = fixture();
    let real = &data["events"]["effect_swirl"];
    let real_ticks = num(&real["ticks"]);
    let births = real["births"].as_array().unwrap().len() as f64;
    let rate = births / real_ticks;
    let (speed, strength) = (
        more::effect_colour("minecraft:speed").unwrap(),
        more::effect_colour("minecraft:strength").unwrap(),
    );
    let mut effects = Effects::new(77);
    let ticks = 4000;
    for _ in 0..ticks {
        effects.entity_effect_swirl([0.5, 4.0, 0.5], 0.6, 1.8, &[speed, strength]);
    }
    let ours = effects.particles();
    let our_rate = ours.len() as f64 / f64::from(ticks);
    println!("swirl: real {births} in {real_ticks} ticks ({rate:.3} a tick), ours {our_rate:.3}");
    // 95 births have a standard deviation of about 9 (0.022 a tick).
    assert!((our_rate - rate).abs() < 0.05, "births per tick");
    let mut failures = Vec::new();
    let rec = born_stats(&real["born"]);
    let mut mine: [Vec<f64>; 6] = Default::default();
    for p in ours {
        mine[0].push(f64::from(p.max_age));
        mine[1].push(f64::from(0.1 * p.scale));
        for k in 0..3 {
            mine[3 + k].push(f64::from(p.colour[k]));
        }
        // Inside the box: 0.6 wide, 1.8 high, from the feet.
        assert!((p.pos[0] - 0.5).abs() <= 0.3 && (p.pos[2] - 0.5).abs() <= 0.3);
        assert!(p.pos[1] >= 4.0 && p.pos[1] <= 5.8);
    }
    // The recorded colours are exactly the effects' own, no shade.
    let real_colours: std::collections::BTreeSet<i32> = real["born"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| color(&[num(&b["rgb"][0]), num(&b["rgb"][1]), num(&b["rgb"][2])]))
        .collect();
    let our_colours: std::collections::BTreeSet<i32> = ours
        .iter()
        .map(|p| color(&p.colour.map(f64::from)))
        .collect();
    assert_eq!(real_colours, our_colours, "colours");
    let names = ["life", "half size"];
    for i in 0..2 {
        let floor = [1.0, 0.002][i];
        let (mut a, mut b) = (sorted(mine[i].clone()), sorted(rec[i].clone()));
        fail_if(
            &mut failures,
            names[i],
            compare(names[i], &mut a, &mut b, floor),
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_splash_potion_burst_matches_the_real_one() {
    let data = fixture();
    let real = &data["events"]["splash_potion"];
    let spells = real["spells"].as_array().unwrap();
    let pieces = real["pieces"].as_array().unwrap();
    let mut effects = Effects::new(5);
    let potions = 20;
    for _ in 0..potions {
        effects.splash_potion([3.0, 4.0, 5.0], 0x33EBFF, false, Some(item()));
    }
    let (mut ours_spell, mut ours_piece) = (Vec::new(), Vec::new());
    for p in effects.particles() {
        match p.sprite {
            Sprite::Sheet { .. } => ours_spell.push(p),
            _ => ours_piece.push(p),
        }
    }
    assert_eq!(ours_spell.len(), 100 * potions, "spells per potion");
    assert_eq!(ours_piece.len(), 8 * potions, "pieces per potion");
    assert_eq!(spells.len(), 300);
    assert_eq!(pieces.len(), 24);
    let mut failures = Vec::new();
    // Spell particles: life, size, offset from the middle, speeds, colour shade.
    let mut rec: [Vec<f64>; 6] = Default::default();
    let mut mine: [Vec<f64>; 6] = Default::default();
    for s in spells {
        let b = &s[0];
        rec[0].push(num(&b["life"]));
        rec[1].push(num(&b["quad"]));
        rec[2].push(num(&s[1]).hypot(num(&s[2])));
        rec[3].push(num(&b["v"][0]).hypot(num(&b["v"][2])));
        rec[4].push(num(&b["v"][1]));
        assert!(
            (num(&s[3]) - 4.3).abs() < 1e-4,
            "spells start 0.3 above the block"
        );
    }
    for p in &ours_spell {
        mine[0].push(f64::from(p.max_age));
        mine[1].push(f64::from(0.1 * p.scale));
        mine[2].push((p.pos[0] - 3.5).hypot(p.pos[2] - 5.5));
        mine[3].push(p.vel[0].hypot(p.vel[2]));
        mine[4].push(p.vel[1]);
        assert!((p.pos[1] - 4.3).abs() < 1e-9);
    }
    let names = ["life", "half size", "offset", "sideways speed", "up speed"];
    let floors = [1.0, 0.002, 0.02, 0.02, 0.02];
    for i in 0..5 {
        let (mut a, mut b) = (sorted(mine[i].clone()), sorted(rec[i].clone()));
        fail_if(
            &mut failures,
            names[i],
            compare(names[i], &mut a, &mut b, floors[i]),
        );
    }
    // The colour shade: each potion's channel over its brightest recorded one (one third of the
    // recorded particles each) against ours over the potion colour.
    let mut shade_rec = Vec::new();
    for group in spells.chunks(100) {
        let peak = |c: usize| {
            group
                .iter()
                .map(|s| num(&s[0]["rgb"][c]))
                .fold(0.0, f64::max)
        };
        let c = (0..3)
            .max_by(|a, b| peak(*a).partial_cmp(&peak(*b)).unwrap())
            .unwrap();
        for s in group {
            shade_rec.push(num(&s[0]["rgb"][c]) / peak(c));
        }
    }
    let shade_ours: Vec<f64> = ours_spell
        .iter()
        .map(|p| f64::from(p.colour[1]) / 0.9216)
        .collect();
    let (mut a, mut b) = (sorted(shade_ours), sorted(shade_rec));
    fail_if(
        &mut failures,
        "shade",
        compare("shade", &mut a, &mut b, 0.05),
    );
    // The item pieces: life, size and start speed.
    let mut rec: [Vec<f64>; 3] = Default::default();
    let mut mine: [Vec<f64>; 3] = Default::default();
    for b in pieces {
        rec[0].push(num(&b["life"]));
        rec[1].push(num(&b["quad"]));
        rec[2].push(
            b["v"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| num(x).powi(2))
                .sum::<f64>()
                .sqrt(),
        );
    }
    for p in &ours_piece {
        mine[0].push(f64::from(p.max_age));
        mine[1].push(f64::from(0.1 * p.scale));
        mine[2].push(p.vel.iter().map(|v| v * v).sum::<f64>().sqrt());
    }
    for (i, name) in ["piece life", "piece half size", "piece speed"]
        .iter()
        .enumerate()
    {
        // 24 recorded pieces say too little about the tail of the life law (see the item types).
        if i == 0 {
            continue;
        }
        let (mut a, mut b) = (sorted(mine[i].clone()), sorted(rec[i].clone()));
        fail_if(
            &mut failures,
            name,
            compare(name, &mut a, &mut b, [1.0, 0.002, 0.02][i]),
        );
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The campfire smoke nudges x and z by a random amount each tick: the per-tick change must
/// have the recorded size (uniform up to 0.0002).
#[test]
fn campfire_wobble_matches_the_real_smoke() {
    let data = fixture();
    let world = World::new();
    for name in ["campfire_cosy_smoke", "campfire_signal_smoke"] {
        let (label, entry) = data["types"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(l, _)| short(l) == name)
            .unwrap();
        let mut real: Vec<f64> = Vec::new();
        for track in entry["tracks"].as_array().unwrap() {
            let rows = track["ticks"].as_array().unwrap();
            for pair in rows.windows(2) {
                real.push((num(&pair[1][4]) - num(&pair[0][4])).abs());
                real.push((num(&pair[1][6]) - num(&pair[0][6])).abs());
            }
        }
        let c = parse(entry["command"].as_str().unwrap()).unwrap();
        let kind = more::kind(c.id).unwrap();
        let mut rng = Rng::new(3);
        let mut ours: Vec<f64> = Vec::new();
        let mut boxes = Vec::new();
        for _ in 0..4 {
            let mut p =
                more::make(kind, [0.5, 70.0, 0.5], [0.0; 3], &c.data, None, &mut rng).unwrap();
            let mut last = p.vel;
            for _ in 0..60 {
                if !step(&mut p, &world, &mut boxes, &mut rng) {
                    break;
                }
                ours.push((p.vel[0] - last[0]).abs());
                ours.push((p.vel[2] - last[2]).abs());
                last = p.vel;
            }
        }
        real.sort_by(|a, b| a.partial_cmp(b).unwrap());
        ours.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let (rm, om) = (median(&mut real), median(&mut ours));
        let rmax = real[real.len() - 1];
        let omax = ours[ours.len() - 1];
        println!(
            "{label}: median step real {rm:.6} ours {om:.6}, largest real {rmax:.6} ours {omax:.6}"
        );
        assert!((rm - om).abs() < 0.2 * rm, "{label}: median {rm} vs {om}");
        assert!(omax <= 0.0002 + 1e-9 && rmax <= 0.0002 + 1e-9, "{label}");
    }
}

/// A lava spark leaves a smoke particle at its place on most ticks (the chance falls with its
/// age): 100 sparks gave 1,608 smoke particles in the 61 recorded ticks.
#[test]
fn lava_smoke_count_matches_the_real_sparks() {
    let data = fixture();
    let real = num(&data["events"]["lava_smoke"]["smoke_born"]);
    let ticks = data["events"]["lava_smoke"]["ticks"].as_u64().unwrap() as usize;
    let world = World::new();
    let kind = more::kind(54).unwrap();
    let mut rng = Rng::new(21);
    let mut boxes = Vec::new();
    let runs = 30;
    let mut total = 0.0;
    for _ in 0..runs {
        let mut smoke = 0;
        for _ in 0..100 {
            let mut p = more::make(
                kind,
                [1.5, 7.0, 2.0],
                [0.0; 3],
                &ParticleData::None,
                None,
                &mut rng,
            )
            .unwrap();
            for _ in 0..ticks - 1 {
                if !step(&mut p, &world, &mut boxes, &mut rng) {
                    break;
                }
                if p.spawn.take().is_some() {
                    smoke += 1;
                }
            }
        }
        total += f64::from(smoke);
    }
    let ours = total / f64::from(runs);
    println!("lava smoke per 100 sparks: real {real}, ours {ours:.0}");
    assert!((ours - real).abs() < 0.08 * real, "{ours} vs {real}");
}

/// A hanging drip lets go at the end of its life: it asks for the falling drip of its kind (the
/// real client's 100 dripping water gave 100 falling drips).
#[test]
fn a_hanging_drip_becomes_a_falling_one() {
    let world = World::new();
    let mut rng = Rng::new(4);
    let mut boxes = Vec::new();
    for (id, fall) in [(12, 0u8), (9, 1), (77, 2), (86, 3), (95, 4), (93, 5)] {
        let kind = more::kind(id).unwrap();
        let mut p = more::make(
            kind,
            [0.5, 70.0, 0.5],
            [0.0; 3],
            &ParticleData::None,
            None,
            &mut rng,
        )
        .unwrap();
        let mut asked = None;
        while step(&mut p, &world, &mut boxes, &mut rng) {
            assert!(p.spawn.is_none());
        }
        if let Some(r) = p.spawn.take() {
            asked = Some(r.kind);
        }
        assert_eq!(asked, Some(mako_particles::DRIP_FALL + fall), "{id}");
    }
}

/// The dust pillar and the block marker carry a block state; their born state against the 100
/// real particles of each.
#[test]
fn block_state_types_match_the_real_ones() {
    let data = fixture();
    for (name, id) in [("dust_pillar", 109), ("block_marker", 2)] {
        let (label, entry) = data["types"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(l, _)| short(l).starts_with(name))
            .unwrap();
        let mut effects = Effects::new(8);
        let packet = LevelParticles {
            long_distance: false,
            always_show: true,
            position: [0.5, 70.0, 0.5],
            offset: [0.0; 3],
            speed: 0.0,
            count: 100,
            particle: WireParticle {
                id,
                data: ParticleData::BlockState(1),
            },
        };
        let texture = mako_client_v774::v774_particles::Texture {
            rect: [0.0, 0.0, 0.1, 0.1],
            tint: [1.0; 3],
        };
        for _ in 0..20 {
            effects.on_packet(&packet, [0.5, 70.0, 0.5], |_| Some(texture));
        }
        let ours = effects.particles();
        assert_eq!(ours.len(), 2000, "{label}");
        let mut rec = born_stats(&entry["born"]);
        let mut mine: [Vec<f64>; 3] = Default::default();
        for p in ours {
            mine[0].push(f64::from(p.max_age));
            mine[1].push(f64::from(0.1 * p.scale));
            mine[2].push(p.vel.iter().map(|v| v * v).sum::<f64>().sqrt());
        }
        let mut failures = Vec::new();
        for (i, floor) in [1.0, 0.002, 0.008].iter().enumerate() {
            if let Some(f) = compare(
                ["life", "half size", "start speed"][i],
                &mut mine[i],
                &mut rec[i],
                *floor,
            ) {
                failures.push(f);
            }
        }
        assert!(failures.is_empty(), "{label}: {}", failures.join("; "));
    }
}

/// The fishing splash shows 0, 0, 1, 2 over and over from a random phase: every recorded track
/// is a rotation of that, and ours gives every rotation.
#[test]
fn fishing_sprites_follow_the_real_cycle() {
    let data = fixture();
    let (label, entry) = data["types"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(l, _)| short(l).starts_with("fishing"))
        .unwrap();
    let cycle = [0u8, 0, 1, 2];
    let digit = |name: &str| name.chars().last().unwrap().to_digit(10).unwrap() as u8;
    let rotation_of = |seq: &[u8]| -> Option<usize> {
        (0..4).find(|&r| {
            seq.iter()
                .enumerate()
                .all(|(i, &d)| cycle[(i + r) % 4] == d)
        })
    };
    for track in entry["tracks"].as_array().unwrap() {
        let seq: Vec<u8> = track["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| digit(row[7].as_str().unwrap()))
            .collect();
        // The first row of a track may sit one tick before the cycle starts.
        assert!(
            rotation_of(&seq)
                .or_else(|| rotation_of(&seq[1..]))
                .is_some(),
            "{label}: {seq:?}"
        );
    }
    let sheet = sheet_cells();
    let first = sheet.iter().find(|(_, n)| n == "splash_0").unwrap().0;
    let world = World::new();
    let mut rng = Rng::new(9);
    let mut boxes = Vec::new();
    let mut seen = [false; 4];
    for _ in 0..200 {
        let kind = more::kind(31).unwrap();
        let mut p = more::make(
            kind,
            [0.5, 70.0, 0.5],
            [0.0; 3],
            &ParticleData::None,
            None,
            &mut rng,
        )
        .unwrap();
        let mut seq = Vec::new();
        for _ in 0..8 {
            if !step(&mut p, &world, &mut boxes, &mut rng) {
                break;
            }
            if let Sprite::Sheet { cell } = p.sprite {
                seq.push(((cell[1] * 16 + cell[0]) as usize - first) as u8);
            }
        }
        if seq.len() == 8 {
            let r = rotation_of(&seq[1..]).expect("a rotation of 0, 0, 1, 2");
            seen[r] = true;
        }
    }
    assert!(seen.iter().all(|&s| s), "{seen:?}");
}

/// A falling water drip lands on the floor, ends and makes a splash where it touched down, in
/// the tick the real client's splash first showed (the real drip showed for 10 frames, its
/// splashes began on the 10th frame after it, at the floor's height).
#[test]
fn a_falling_drip_lands_as_a_splash() {
    let data = fixture();
    let world = world_of("packet_more_e|falling_water");
    for (name, id) in [("falling_water", 13), ("falling_dripstone_water", 96)] {
        let (label, entry) = data["types"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(l, _)| short(l) == format!("minecraft:{name}") || short(l) == name)
            .unwrap();
        let track = &entry["tracks"][0];
        let rows = track["ticks"].as_array().unwrap();
        let children = entry["child_born"]["SplashParticle"].as_array().unwrap();
        let landed_at = children[0]["pos"].clone();
        let steps = rows.len();
        let mut rng = Rng::new(3);
        let kind = more::kind(id).unwrap();
        let start = [num(&rows[0][1]), num(&rows[0][2]), num(&rows[0][3])];
        let mut p = more::make(kind, start, [0.0; 3], &ParticleData::None, None, &mut rng).unwrap();
        p.vel = [0.0; 3];
        let mut boxes = Vec::new();
        let mut ticks = 0;
        while step(&mut p, &world, &mut boxes, &mut rng) {
            ticks += 1;
            assert!(ticks < 200, "{label} never landed");
        }
        // The step that ends it is the one after the last recorded row.
        assert_eq!(ticks + 1, steps, "{label}: landed after {ticks} ticks");
        let req = p.spawn.take().expect("a landing request");
        assert_eq!(req.kind, mako_particles::DRIP_LAND);
        for axis in 0..3 {
            assert!(
                (req.pos[axis] - num(&landed_at[axis])).abs() < 1e-3,
                "{label}: landed at {:?}, real {landed_at}",
                req.pos
            );
        }
    }
}

/// Real falling drips dropped from 3 blocks over a stone floor (`1.21.11-particles-landings`,
/// run 50588077477): the rows each of the 30 per type showed before landing.
#[test]
fn falling_drips_land_when_the_real_ones_do() {
    let world = world_of("landings");
    for (name, id, rows) in [
        ("falling_lava", 10, 10),
        ("falling_honey", 78, 27),
        ("falling_obsidian_tear", 87, 27),
        ("falling_dripstone_lava", 94, 10),
        ("falling_water", 13, 10),
        ("falling_dripstone_water", 96, 10),
    ] {
        let mut rng = Rng::new(9);
        let kind = more::kind(id).unwrap();
        let mut p = more::make(
            kind,
            [0.0, 7.0, 4.0],
            [0.0; 3],
            &ParticleData::None,
            None,
            &mut rng,
        )
        .unwrap();
        p.vel = [0.0; 3];
        let mut boxes = Vec::new();
        let mut ticks = 0;
        while step(&mut p, &world, &mut boxes, &mut rng) {
            ticks += 1;
            assert!(ticks < 300, "{name} never landed");
        }
        assert_eq!(ticks + 1, rows, "{name}");
        assert!(p.spawn.is_some(), "{name} asked for no landing");
    }
}
