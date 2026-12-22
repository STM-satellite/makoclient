//! The particles of the Level Event packets that carry their own particle types: composter,
//! bone meal, eye of ender, dragon breath, waxing and scraping copper, sculk, brushing, smash
//! attacks, trial spawners and vaults. Places, speeds and counts are the real client's, recorded
//! by the oracle (`1.21.11-level-events` and `1.21.11-level-events2`, difftest
//! `level_events_1211`). The older smoke and burst events are in `v774_level_events`.

use crate::v774_effects::Effects;
use crate::v774_more_particles::ItemTexture;
use crate::v774_particles::Texture;

const DRAGON_BREATH: i32 = 8;
const FLAME: i32 = 32;
const SCULK_CHARGE: i32 = 38;
/// A sculk charge is at most this much (the data has no real limit).
const MAX_CHARGE: i32 = 32;
const SCULK_CHARGE_POP: i32 = 39;
const SOUL_FIRE_FLAME: i32 = 40;
const HAPPY_VILLAGER: i32 = 43;
const COMPOSTER: i32 = 44;
const PORTAL: i32 = 58;
const SMOKE: i32 = 60;
const WHITE_SMOKE: i32 = 61;
const SMALL_FLAME: i32 = 91;
const WAX_ON: i32 = 99;
const WAX_OFF: i32 = 100;
const ELECTRIC_SPARK: i32 = 101;
const SCRAPE: i32 = 102;
const EGG_CRACK: i32 = 104;
const TRIAL_DETECTION: i32 = 106;
const TRIAL_DETECTION_OMINOUS: i32 = 107;
const TRIAL_OMEN: i32 = 112;

const DRAGON_BREATH_COUNT: usize = 200;
const PORTAL_STEPS: u32 = 40;
/// Server numbers that become particle counts are cut off here.
const MAX_COUNT: i32 = 1000;
const MAX_BONE_MEAL: i32 = 64;
const MAX_PLAYERS_DETECTED: i32 = 10;

const FACES: [[f64; 3]; 6] = [
    [0.0, -1.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, -1.0],
    [0.0, 0.0, 1.0],
    [-1.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
];

/// Where bone meal shows on the block it was used on.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BoneMeal {
    #[default]
    None,
    /// A crop or sapling: inside the block, up to the top of its shape.
    Plant(f64),
    /// A grass block: over the ground around it.
    Ground,
    /// Underwater: the same spread, inside the block.
    Water,
}

/// What the client knows about the block the event names.
#[derive(Debug, Clone, Copy, Default)]
pub struct EventBlock {
    /// The level of a composter.
    pub composter: Option<u8>,
    pub bone_meal: BoneMeal,
    /// Whether the block fills its whole space (a sculk charge popping on it).
    pub full: bool,
    /// The texture of the block at the event's place (smash attacks).
    pub texture: Option<Texture>,
}

/// The top of a composter's content, as a part of the block.
fn composter_top(level: u8) -> f64 {
    match level {
        0 => 2.0 / 16.0,
        level => f64::from(2 * level.min(7) + 1) / 16.0,
    }
}

/// Draws level event `id` at block `at`. `eye` is the eye of ender's item, when known.
pub fn draw(
    effects: &mut Effects,
    id: i32,
    data: i32,
    at: [i32; 3],
    target: EventBlock,
    eye: Option<&ItemTexture>,
) {
    let corner = at.map(f64::from);
    let [x, y, z] = corner;
    let centre = corner.map(|v| v + 0.5);
    match id {
        1500 => {
            let top = composter_top(target.composter.unwrap_or(0)) + 1.0 / 32.0;
            for _ in 0..10 {
                let pos = [
                    x + 0.1875 + 0.625 * effects.unit(),
                    y + top + effects.unit() * (1.0 - top),
                    z + 0.1875 + 0.625 * effects.unit(),
                ];
                effects.spawn_id(COMPOSTER, pos, [0.0; 3]);
            }
        }
        1505 => match target.bone_meal {
            BoneMeal::None => {}
            BoneMeal::Plant(height) => {
                for _ in 0..data.clamp(0, MAX_BONE_MEAL) {
                    let pos = [
                        x + effects.unit(),
                        y + effects.unit() * height,
                        z + effects.unit(),
                    ];
                    effects.spawn_id(HAPPY_VILLAGER, pos, [0.0; 3]);
                }
            }
            BoneMeal::Ground | BoneMeal::Water => {
                let rise = if target.bone_meal == BoneMeal::Water {
                    0.0
                } else {
                    1.0
                };
                for _ in 0..data.clamp(0, MAX_BONE_MEAL) * 3 {
                    let pos = [
                        centre[0] + effects.signed() * 3.0,
                        y + rise + effects.unit(),
                        centre[2] + effects.signed() * 3.0,
                    ];
                    effects.spawn_id(HAPPY_VILLAGER, pos, [0.0; 3]);
                }
            }
        },
        // Bee growth and turtle eggs.
        2011 | 2012 => {
            for _ in 0..data.clamp(0, MAX_BONE_MEAL) {
                let pos = [
                    x + effects.unit(),
                    y + effects.unit() * 0.4375,
                    z + effects.unit(),
                ];
                effects.spawn_id(HAPPY_VILLAGER, pos, [0.0; 3]);
            }
        }
        2003 => {
            if let Some(eye) = eye {
                effects.item_burst([centre[0], y, centre[2]], eye);
            }
            for step in 0..PORTAL_STEPS {
                let angle = f64::from(step) * std::f64::consts::TAU / f64::from(PORTAL_STEPS);
                let (sin, cos) = angle.sin_cos();
                let pos = [centre[0] + cos * 5.0, y - 0.4, centre[2] + sin * 5.0];
                for speed in [5.0, 7.0] {
                    effects.spawn_id(PORTAL, pos, [-cos * speed, 0.0, -sin * speed]);
                }
            }
        }
        2006 => {
            for _ in 0..DRAGON_BREATH_COUNT {
                let power = effects.unit() * 4.0;
                let (sin, cos) = (effects.unit() * std::f64::consts::TAU).sin_cos();
                let pos = [x + cos * power * 0.1, y + 0.3, z + sin * power * 0.1];
                let up = 0.1 + (effects.unit() * 0.55 - 0.1) * power;
                let speed = power * power;
                effects.spawn_id(DRAGON_BREATH, pos, [cos * speed, up, sin * speed]);
            }
        }
        2010 => {
            let normal = FACES[usize::try_from(data).unwrap_or(0).min(5)];
            for _ in 0..10 {
                let speed = effects.unit() * 0.2 + 0.01;
                let mut pos = centre;
                let mut velocity = [0.0; 3];
                for axis in 0..3 {
                    let jitter = if normal[[2, 1, 0][axis]] == 0.0 {
                        0.0
                    } else {
                        (effects.unit() - 0.5) * 0.5
                    };
                    pos[axis] += normal[axis] * 0.61 + jitter;
                    velocity[axis] = normal[axis] * speed + effects.gaussian() * 0.01;
                }
                effects.spawn_id(WHITE_SMOKE, pos, velocity);
            }
        }
        2013 => {
            let Some(texture) = target.texture else {
                return;
            };
            let count = data.clamp(0, MAX_COUNT);
            // A third bursts around the middle, the rest in a ring about 3.5 blocks out.
            for i in 0..count {
                let (dx, dz) = if i < count / 3 {
                    (effects.gaussian() * 0.45, effects.gaussian() * 0.45)
                } else {
                    let (sin, cos) = (effects.unit() * std::f64::consts::TAU).sin_cos();
                    let reach = 3.5 + effects.gaussian() * 0.45;
                    (cos * reach, sin * reach)
                };
                let velocity = [
                    effects.gaussian() * 0.033,
                    effects.gaussian() * 0.5,
                    effects.gaussian() * 0.033,
                ];
                effects.thrown_piece([centre[0] + dx, y + 1.0, centre[2] + dz], velocity, texture);
            }
        }
        // Data 0 to 2 is the axis of a lightning rod; anything else is copper on every face.
        3002 => match usize::try_from(data).ok().filter(|axis| *axis < 3) {
            Some(axis) => {
                let count = 10 + (effects.unit() * 10.0) as usize;
                for _ in 0..count {
                    let mut pos = centre;
                    for (i, v) in pos.iter_mut().enumerate() {
                        *v += effects.signed() * if i == axis { 0.5 } else { 0.125 };
                    }
                    let mut velocity = [0.0; 3];
                    velocity[axis] = effects.signed();
                    effects.spawn_id(ELECTRIC_SPARK, pos, velocity);
                }
            }
            None => on_faces(effects, ELECTRIC_SPARK, centre, [0.48; 3]),
        },
        3006 => sculk_charge(effects, data, centre, target.full),
        3003 => on_faces(effects, WAX_ON, centre, [0.002, 0.005, 0.002]),
        3004 => on_faces(effects, WAX_OFF, centre, [0.002, 0.005, 0.002]),
        3005 => on_faces(effects, SCRAPE, centre, [0.005; 3]),
        3007 => effects.shriek(centre),
        3009 => on_faces(effects, EGG_CRACK, centre, [0.0; 3]),
        3011 | 3012 | 3021 => {
            let flame = if data == 1 { SOUL_FIRE_FLAME } else { FLAME };
            for _ in 0..20 {
                let pos = around(effects, centre, 1.0);
                effects.spawn_id(SMOKE, pos, [0.0; 3]);
                effects.spawn_id(flame, pos, [0.0; 3]);
            }
        }
        3013 | 3019 => {
            let kind = if id == 3013 {
                TRIAL_DETECTION
            } else {
                TRIAL_DETECTION_OMINOUS
            };
            detection(effects, kind, corner, data);
        }
        3014 => {
            for _ in 0..20 {
                let pos = around(effects, centre, 0.1);
                let velocity = kick(effects);
                effects.spawn_id(SMALL_FLAME, pos, velocity);
                effects.spawn_id(SMOKE, pos, velocity);
            }
        }
        3015 => {
            let flame = if data == 1 {
                SOUL_FIRE_FLAME
            } else {
                SMALL_FLAME
            };
            for _ in 0..20 {
                let pos = [
                    x + 0.1 + 0.8 * effects.unit(),
                    y + 0.25 + 0.5 * effects.unit(),
                    z + 0.1 + 0.8 * effects.unit(),
                ];
                effects.spawn_id(SMOKE, pos, [0.0; 3]);
                effects.spawn_id(flame, pos, [0.0; 3]);
            }
        }
        3016 => {
            let flame = if data == 1 {
                SOUL_FIRE_FLAME
            } else {
                SMALL_FLAME
            };
            for _ in 0..20 {
                let pos = around(effects, centre, 0.1);
                let velocity = kick(effects);
                effects.spawn_id(flame, pos, velocity);
            }
        }
        3017 => {
            for _ in 0..20 {
                let pos = around(effects, centre, 0.1);
                let velocity = kick(effects);
                effects.spawn_id(SMALL_FLAME, pos, velocity);
                effects.spawn_id(SMOKE, pos, velocity);
            }
        }
        3020 => {
            detection(effects, TRIAL_DETECTION_OMINOUS, corner, 0);
            for _ in 0..20 {
                let pos = around(effects, centre, 1.0);
                let omen = [effects.signed() * 0.14, 0.0, effects.signed() * 0.14];
                effects.spawn_id(TRIAL_OMEN, pos, omen);
                let velocity = kick(effects);
                effects.spawn_id(SOUL_FIRE_FLAME, pos, velocity);
            }
        }
        _ => {}
    }
}

/// A sculk charge spreading: with a charge, up to that many on each covered face (every face
/// when none is named); without one it pops all over the block.
fn sculk_charge(effects: &mut Effects, data: i32, centre: [f64; 3], full: bool) {
    let charge = (data >> 6).clamp(0, MAX_CHARGE);
    let mask = data & 63;
    if charge == 0 {
        let (count, spread) = if full { (40, 0.45) } else { (20, 0.25) };
        for _ in 0..count {
            let kick = [0; 3].map(|_| effects.signed());
            let pos = [0, 1, 2].map(|i| centre[i] + kick[i] * spread);
            effects.spawn_id(SCULK_CHARGE_POP, pos, kick.map(|v| v * 0.07));
        }
        return;
    }
    for (face, normal) in FACES.iter().enumerate() {
        if mask != 0 && mask & (1 << face) == 0 {
            continue;
        }
        let offset = match (mask, face) {
            (0, 0 | 1) => 0.65,
            (0, _) => 0.57,
            _ => 0.35,
        };
        let count = (effects.unit() * f64::from(charge + 1)) as i32;
        for _ in 0..count {
            let mut pos = centre;
            let mut velocity = [0.0; 3];
            for axis in 0..3 {
                if normal[axis] == 0.0 {
                    pos[axis] += effects.unit() - 0.5;
                    velocity[axis] = effects.signed() * 0.005;
                } else {
                    pos[axis] += normal[axis] * offset;
                }
            }
            effects.spawn_id(SCULK_CHARGE, pos, velocity);
        }
    }
}

/// A place uniform within `reach` of `centre` on every axis.
fn around(effects: &mut Effects, centre: [f64; 3], reach: f64) -> [f64; 3] {
    centre.map(|v| v + effects.signed() * reach)
}

fn kick(effects: &mut Effects) -> [f64; 3] {
    [0; 3].map(|_| effects.gaussian() * 0.02)
}

/// The rising detection flames of a trial spawner; `players` is how many it sees.
fn detection(effects: &mut Effects, kind: i32, corner: [f64; 3], players: i32) {
    let count = 30 + players.clamp(0, MAX_PLAYERS_DETECTED) * 5;
    for _ in 0..count {
        let pos = [
            corner[0] + 0.5 + effects.signed() * 0.65,
            corner[1] + 0.1 + effects.unit() * 0.8,
            corner[2] + 0.5 + effects.signed() * 0.65,
        ];
        effects.spawn_id(kind, pos, [0.0; 3]);
    }
}

/// Three to five particles just off each face of the block, with speeds up to `speed`.
fn on_faces(effects: &mut Effects, kind: i32, centre: [f64; 3], speed: [f64; 3]) {
    for normal in FACES {
        let count = 3 + (effects.unit() * 3.0) as usize;
        for _ in 0..count.min(5) {
            let mut pos = centre;
            let mut velocity = [0.0; 3];
            for axis in 0..3 {
                pos[axis] += if normal[axis] == 0.0 {
                    effects.unit() - 0.5
                } else {
                    normal[axis] * 0.55
                };
                velocity[axis] = effects.signed() * speed[axis];
            }
            effects.spawn_id(kind, pos, velocity);
        }
    }
}
