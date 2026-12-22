//! The particles of Entity Event packets: hearts and smoke when taming, villager moods, the puff a
//! dead or freshly spawned mob leaves, drowning bubbles, honey, ravager roars and the rest
//! (`1.21.11-particles-events/status_a`).

use crate::v774_effects::Effects;

const ANGRY_VILLAGER: i32 = 0;
const BUBBLE: i32 = 3;
const CRIT: i32 = 6;
const ENTITY_EFFECT: i32 = 21;
const HAPPY_VILLAGER: i32 = 43;
const HEART: i32 = 45;
const POOF: i32 = 57;
const PORTAL: i32 = 58;
const SMOKE: i32 = 60;
const SPLASH: i32 = 68;
const WITCH: i32 = 69;

/// Where the entity of the event is and how big it is.
#[derive(Debug, Clone, Copy)]
pub struct Body {
    pub feet: [f64; 3],
    pub width: f64,
    pub height: f64,
    pub velocity: [f64; 3],
    pub allay: bool,
    /// The colour of a tipped arrow's potion.
    pub colour: Option<i32>,
}

/// `count` particles of `kind` around the body: within the width sideways, up the height (plus
/// `lift`), each axis flying at a gaussian of `speed`.
fn around(effects: &mut Effects, body: &Body, kind: i32, count: usize, lift: f64, speed: f64) {
    for _ in 0..count {
        let pos = [
            body.feet[0] + effects.signed() * body.width,
            body.feet[1] + effects.unit() * body.height + lift,
            body.feet[2] + effects.signed() * body.width,
        ];
        let velocity = [0; 3].map(|_| effects.gaussian() * speed);
        effects.spawn_id(kind, pos, velocity);
    }
}

pub fn draw(effects: &mut Effects, status: i8, body: &Body) {
    let feet = body.feet;
    match status {
        4 => {
            for _ in 0..12 {
                let pos = [
                    feet[0] + effects.signed() * body.width * 0.5,
                    feet[1] + 1.05 + effects.unit(),
                    feet[2] + effects.signed() * body.width * 0.5,
                ];
                let velocity = [
                    effects.signed() * 0.3,
                    0.3 + effects.unit() * 0.3,
                    effects.signed() * 0.3,
                ];
                effects.spawn_id(CRIT, pos, velocity);
            }
        }
        0 => {
            if let Some(colour) = body.colour {
                for _ in 0..20 {
                    let pos = [
                        feet[0] + effects.signed() * body.width * 0.5,
                        feet[1] + effects.unit() * body.height,
                        feet[2] + effects.signed() * body.width * 0.5,
                    ];
                    effects.entity_effect(ENTITY_EFFECT, pos, colour);
                }
            }
        }
        6 => around(effects, body, SMOKE, 7, 0.5, 0.02),
        7 => around(effects, body, HEART, 7, 0.5, 0.02),
        12 => around(effects, body, HEART, 5, 1.0, 0.02),
        13 => around(effects, body, ANGRY_VILLAGER, 5, 1.0, 0.02),
        14 => around(effects, body, HAPPY_VILLAGER, 5, 1.0, 0.02),
        15 => {
            let mut made = 0;
            while made < 10 + (effects.unit() * 35.0) as usize {
                let pos = [
                    feet[0] + effects.gaussian() * 0.13,
                    feet[1] + body.height + 0.5 + effects.gaussian() * 0.13,
                    feet[2] + effects.gaussian() * 0.13,
                ];
                effects.spawn_id(WITCH, pos, [0.0; 3]);
                made += 1;
            }
        }
        18 => around(
            effects,
            body,
            HEART,
            if body.allay { 3 } else { 7 },
            0.5,
            0.02,
        ),
        20 | 60 => {
            for _ in 0..20 {
                let velocity = [0; 3].map(|_| effects.gaussian() * 0.02);
                let pos = [
                    feet[0] + effects.signed() * body.width - velocity[0] * 10.0,
                    feet[1] + effects.unit() * body.height - velocity[1] * 10.0,
                    feet[2] + effects.signed() * body.width - velocity[2] * 10.0,
                ];
                effects.spawn_id(POOF, pos, velocity);
            }
        }
        38 => around(effects, body, HAPPY_VILLAGER, 7, 0.2, 0.01),
        40 => around(effects, body, SMOKE, 7, 0.5, 0.02),
        41 => around(effects, body, HEART, 7, 0.5, 0.02),
        42 => around(effects, body, SPLASH, 5, 1.0, 0.02),
        46 => {
            for i in 0..128 {
                let back = 1.0 - f64::from(i) / 127.0;
                let pos = [
                    feet[0] - body.velocity[0] * back + (effects.unit() - 0.5) * body.width * 2.0,
                    feet[1] - body.velocity[1] * back + effects.unit() * body.height,
                    feet[2] - body.velocity[2] * back + (effects.unit() - 0.5) * body.width * 2.0,
                ];
                let velocity = [0; 3].map(|_| (effects.unit() - 0.5) * 0.2);
                effects.spawn_id(PORTAL, pos, velocity);
            }
        }
        67 => {
            for _ in 0..8 {
                let pos = feet.map(|v| v + effects.unit() - effects.unit());
                effects.spawn_id(BUBBLE, pos, body.velocity);
            }
        }
        69 => {
            for _ in 0..40 {
                let velocity = [0; 3].map(|_| effects.gaussian() * 0.2);
                let pos = [feet[0], feet[1] + body.height * 0.5, feet[2]];
                effects.spawn_id(POOF, pos, velocity);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(status: i8) -> usize {
        let mut effects = Effects::new(3);
        let body = Body {
            feet: [0.5, 4.0, 0.5],
            width: 0.6,
            height: 1.8,
            velocity: [0.0; 3],
            allay: false,
            colour: Some(0x33EBFF),
        };
        draw(&mut effects, status, &body);
        effects.particles().len()
    }

    #[test]
    fn each_status_makes_its_particles() {
        for (status, want) in [
            (0, 20),
            (4, 12),
            (7, 7),
            (12, 5),
            (18, 7),
            (46, 128),
            (60, 20),
            (67, 8),
            (69, 40),
            (99, 0),
        ] {
            assert_eq!(count(status), want, "status {status}");
        }
        assert!((10..45).contains(&count(15)));
    }
}
