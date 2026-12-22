//! The particle rules of 1.21.11 against the real client: the Particles option, explosion debris,
//! entity events and firework stars (`1.21.11-particles-events2`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use mako_client_v774::v774_effects::Effects;
use mako_client_v774::v774_entity_events::{self, Body};
use mako_client_v774::v774_particles::Texture;
use mako_particles::{Particle, Setting};
use mako_protocol::v774::hud::SoundHolder;
use mako_protocol::v774::metadata::{Particle as WireParticle, ParticleData};
use mako_protocol::v774::play::clientbound::{Explosion, ExplosionParticle, LevelParticles};
use mako_protocol::v774::slot::FireworkExplosion;

const POOF: i32 = 57;
const SMOKE: i32 = 60;
const CRIT: i32 = 6;
const ENCHANTED_HIT: i32 = 18;
const EXPLOSION: i32 = 23;

/// The smallest and largest of `value` over the particles.
fn range(particles: &[Particle], value: impl Fn(&Particle) -> f64) -> [f64; 2] {
    particles.iter().fold([f64::MAX, f64::MIN], |r, p| {
        [r[0].min(value(p)), r[1].max(value(p))]
    })
}

#[track_caller]
fn close(what: &str, ours: [f64; 2], real: [f64; 2], slack: f64) {
    let allowed = ((real[1] - real[0]) * 0.2).max(slack);
    assert!(
        (ours[0] - real[0]).abs() <= allowed && (ours[1] - real[1]).abs() <= allowed,
        "{what}: {ours:?} against {real:?}"
    );
}

fn packet(id: i32, count: i32, always: bool, long: bool) -> LevelParticles {
    LevelParticles {
        long_distance: long,
        always_show: always,
        position: [0.0, 1.0, 0.0],
        offset: [0.0; 3],
        speed: 0.0,
        count,
        particle: WireParticle {
            id,
            data: ParticleData::None,
        },
    }
}

/// `rules_*`: 600 crits, 900 enchanted hits marked to always show, 60 forced-list explosions, under
/// each setting. The real client drew 600/900/60 (All), 372/578/60 (Decreased) and 0/62/60
/// (Minimal).
#[test]
fn the_particles_option_thins_like_vanilla_1_21_11() {
    let cases = [
        (Setting::All, [600.0, 900.0, 60.0]),
        (Setting::Decreased, [372.0, 578.0, 60.0]),
        (Setting::Minimal, [0.0, 62.0, 60.0]),
    ];
    for (setting, real) in cases {
        let packets = [
            packet(CRIT, 600, false, false),
            packet(ENCHANTED_HIT, 900, true, false),
            packet(EXPLOSION, 60, false, false),
        ];
        for (packet, real) in packets.iter().zip(real) {
            let mut effects = Effects::new(11);
            effects.set_setting(setting);
            effects.on_packet(packet, [0.0; 3], |_| None);
            let ours = effects.particles().len() as f64;
            assert!(
                (ours - real).abs() <= real * 0.15 + 12.0,
                "{setting:?} {}: {ours} against {real}",
                packet.particle.id
            );
        }
    }
}

/// The values at 10, 50 and 90 per cent of the sorted `values`.
fn quantiles(mut values: Vec<f64>) -> [f64; 3] {
    values.sort_by(f64::total_cmp);
    [0.1, 0.5, 0.9].map(|q| values[(q * (values.len() - 1) as f64) as usize])
}

/// `explosion_all`: TNT made 223 smoke and 209 puffs; how far from it they were born and how
/// fast (the same three points of both spreads).
#[test]
fn explosion_debris_matches_vanilla_1_21_11() {
    let cases = [
        (SMOKE, 1.0, 223, [2.08, 3.22, 3.90], [0.31, 0.40, 0.64]),
        (POOF, 0.5, 209, [0.97, 1.63, 1.95], [0.32, 0.42, 0.68]),
    ];
    for (id, scaling, count, far, speed) in cases {
        let mut effects = Effects::new(5);
        effects.explosion_packet(
            &Explosion {
                center: [0.0; 3],
                radius: 4.0,
                block_count: count,
                player_knockback: None,
                particle: WireParticle {
                    id: -1,
                    data: ParticleData::None,
                },
                sound: SoundHolder::Registry(0),
                block_particles: vec![ExplosionParticle {
                    particle: WireParticle {
                        id,
                        data: ParticleData::None,
                    },
                    scaling,
                    speed: 1.0,
                    weight: 1,
                }],
            },
            |_| true,
        );
        let made = effects.particles();
        assert_eq!(made.len(), count as usize);
        let length = |v: [f64; 3]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
        for (what, ours, real, slack) in [
            (
                "place",
                quantiles(made.iter().map(|p| length(p.pos)).collect()),
                far,
                0.25,
            ),
            (
                "speed",
                quantiles(made.iter().map(|p| length(p.vel)).collect()),
                speed,
                0.12,
            ),
        ] {
            for i in 0..3 {
                assert!(
                    (ours[i] - real[i]).abs() <= slack,
                    "{id} {what}: {ours:?} against {real:?}"
                );
            }
        }
    }
}

/// `status_a`: how many particles each status makes, and how high above the feet.
#[test]
fn entity_events_match_vanilla_1_21_11() {
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("traces/1.21.11-particles-events2/events.json"),
    )
    .expect("fixture");
    let fixture: serde_json::Value = serde_json::from_str(&text).expect("json");
    let mut compared = 0;
    for row in fixture["status_a"].as_array().unwrap() {
        let status = row["status"].as_i64().unwrap() as i8;
        let (width, height) = match row["entity"].as_str().unwrap() {
            "pig" => (0.9, 0.9),
            "wolf" => (0.6, 0.85),
            "villager" | "witch" | "zombie" => (0.6, 1.95),
            "ocelot" => (0.6, 0.7),
            "ravager" => (1.95, 2.2),
            "dolphin" => (0.9, 0.6),
            _ => continue,
        };
        // Item breaking and honey are drawn by the game, which knows the item.
        if matches!(status, 47..=54) {
            continue;
        }
        let witch = status == 15;
        let made = row["made"].as_object().unwrap();
        let Some((_, real)) = made
            .iter()
            .find(|(class, _)| class.starts_with("SpellParticle") == witch)
        else {
            continue;
        };
        let mut effects = Effects::new(9);
        let body = Body {
            feet: [0.0; 3],
            width,
            height,
            velocity: [0.0; 3],
            allay: false,
            colour: None,
        };
        v774_entity_events::draw(&mut effects, status, &body);
        let ours = effects.particles();
        let count = real["n"].as_f64().unwrap();
        // The witch rolls 10 to 44, and its own motes are in the recording.
        if !witch {
            assert_eq!(ours.len() as f64, count, "status {status}");
        }
        compared += 1;
        // The witch's recording holds its own motes all over the body too.
        if witch {
            continue;
        }
        let y: [f64; 2] = [0, 1].map(|end| real["y"][end].as_f64().unwrap());
        let ours_y = range(ours, |p| p.pos[1]);
        let allowed = (y[1] - y[0]).max(0.4) * 0.6;
        assert!(
            (ours_y[0] - y[0]).abs() <= allowed && (ours_y[1] - y[1]).abs() <= allowed,
            "status {status}: height {ours_y:?} against {y:?}"
        );
    }
    assert!(compared >= 14, "only {compared} statuses compared");
}

/// `fireworks`: the sparks of the first tick of a burst, per shape.
#[test]
fn firework_bursts_match_vanilla_1_21_11() {
    for (shape, count, low, high) in [
        (0, 98, [-0.25; 3], [0.25; 3]),
        (1, 386, [-0.5; 3], [0.5; 3]),
        (2, 121, [-0.43, -0.40, -0.475], [0.43, 0.5, 0.475]),
    ] {
        let mut effects = Effects::new(4);
        effects.firework(
            [0.0; 3],
            &[FireworkExplosion {
                shape,
                colors: vec![0xFF0000],
                fade_colors: vec![0x00FF00],
                has_trail: false,
                has_twinkle: false,
            }],
        );
        effects.tick(|_, _, _| [15, 0]);
        let sparks: Vec<Particle> = effects
            .particles()
            .iter()
            .filter(|p| p.max_age >= 48)
            .cloned()
            .collect();
        assert!(
            (sparks.len() as i32 - count).abs() <= count / 20,
            "shape {shape}: {} sparks against {count}",
            sparks.len()
        );
        for axis in 0..3 {
            close(
                "spark speed",
                range(&sparks, |p| p.vel[axis]),
                [low[axis], high[axis]],
                0.06,
            );
        }
    }
}

/// One particle of `id` born at `at` with the velocity `offset`, after `ticks` ticks.
fn flown(id: i32, data: ParticleData, at: [f64; 3], offset: [f32; 3], ticks: i32) -> Particle {
    let mut effects = Effects::new(2);
    let packet = LevelParticles {
        long_distance: true,
        always_show: true,
        position: at,
        offset,
        speed: 1.0,
        count: 0,
        particle: WireParticle { id, data },
    };
    effects.on_packet(&packet, at, |_| None);
    for _ in 0..ticks {
        effects.tick(|_, _, _| [15, 0]);
    }
    effects.particles()[0]
}

#[track_caller]
fn at(particle: &Particle, real: [f64; 3], slack: f64) {
    for axis in 0..3 {
        assert!(
            (particle.pos[axis] - real[axis]).abs() <= slack,
            "{:?} against {real:?}",
            particle.pos
        );
    }
}

/// `types_a`: where the particles with a set path are after some ticks.
#[test]
fn set_paths_match_vanilla_1_21_11() {
    // A trail to (2, 6, 10) in 40 ticks, and a vibration to a block in 30.
    let trail = ParticleData::Trail {
        target: [2.0, 6.0, 10.0],
        color: 0xFF3300,
        duration: 40,
    };
    let p = flown(49, trail, [-1.5, 5.0, 6.5], [0.0; 3], 13);
    at(&p, [-0.3333, 5.3333, 7.6667], 0.001);
    let target = ParticleData::Trail {
        target: [4.5, 6.5, 10.5],
        color: 0,
        duration: 30,
    };
    let p = flown(48, target, [-3.5, 5.0, 6.5], [0.0; 3], 11);
    at(&p, [-0.4655, 5.569, 8.0172], 0.001);
    // Ominous spawner: straight in from the offset, turning white.
    let p = flown(
        110,
        ParticleData::None,
        [3.5, 6.0, 6.5],
        [1.0, 0.5, -1.0],
        0,
    );
    at(&p, [4.5, 6.5, 5.5], 0.001);
    assert!(p.max_age >= 25 && p.max_age <= 29);
    let p = flown(
        110,
        ParticleData::None,
        [3.5, 6.0, 6.5],
        [1.0, 0.5, -1.0],
        13,
    );
    let f = 1.0 - 13.0 / f64::from(p.max_age);
    at(&p, [3.5 + f, 6.0 + 0.5 * f, 6.5 - f], 0.001);
    // Vault: the enchanting path, unseen at first.
    let p = flown(108, ParticleData::None, [0.5, 6.0, 6.5], [1.0, 0.5, 0.0], 6);
    assert!(p.alpha == 0.0 && (30..=39).contains(&p.max_age));
    // Sand's dust starts at rest and gathers 0.003 a tick.
    let mut effects = Effects::new(2);
    let mut dust = packet(29, 1, false, true);
    dust.particle.data = ParticleData::BlockState(1);
    effects.on_packet(&dust, [0.0; 3], |_| {
        Some(Texture {
            rect: [0.0; 4],
            tint: [0.86, 0.83, 0.63],
        })
    });
    for _ in 0..11 {
        effects.tick(|_, _, _| [15, 0]);
    }
    let p = &effects.particles()[0];
    assert!((p.vel[1] + 0.033).abs() < 1e-6, "{:?}", p.vel);
    assert!((1.0 - p.pos[1] - 0.165).abs() < 0.01, "{:?}", p.pos);
    assert_eq!(p.colour, [0.86, 0.83, 0.63]);
}
