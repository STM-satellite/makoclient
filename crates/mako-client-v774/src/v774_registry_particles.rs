//! The rest of the 1.21.11 particle registry that moves by the common tick: table rows with the
//! numbers recorded from the real client (`1.21.11-particles/18..21`, difftest `particles_1211`).
//! The sprites live in the second half of the particle sheet (cells 256 and up).

use mako_particles::{Anim, Behaviour, Particle, Rng};
use mako_protocol::v774::metadata::ParticleData;

use crate::v774_more_particles::{base_scale, life_over, plus, uni};

/// The first cell of every group of sprites of this module and its texture names.
const GROUPS: &[(usize, &str, usize)] = &[
    (256, "cherry_", 12),
    (268, "pale_oak_", 12),
    (280, "leaf_", 12),
    (292, "big_smoke_", 12),
    (304, "gust_", 12),
    (316, "small_gust_", 7),
    (323, "sonic_boom_", 16),
    (339, "sculk_charge_", 7),
    (346, "sculk_charge_pop_", 4),
    (350, "sculk_soul_", 11),
    (361, "trial_spawner_detection_", 5),
    (366, "trial_spawner_detection_ominous_", 5),
];
const SINGLES: &[(usize, &str)] = &[
    (371, "drip_hang"),
    (372, "drip_fall"),
    (373, "drip_land"),
    (374, "infested"),
    (375, "raid_omen"),
    (376, "trial_omen"),
    (377, "shriek"),
    (378, "flash"),
    (379, "firefly"),
    (380, "lava"),
];

pub const CHERRY: usize = 256;
const PALE_OAK: usize = 268;
const FIREFLY: usize = 379;
const LEAF: usize = 280;
pub const BIG_SMOKE: usize = 292;
pub const GUST: usize = 304;
pub const SMALL_GUST: usize = 316;
pub const SCULK_CHARGE: usize = 339;
pub const SCULK_POP: usize = 346;
pub const SCULK_SOUL: usize = 350;
pub const TRIAL: usize = 361;
pub const TRIAL_OMINOUS: usize = 366;
pub const DRIP_FALL: usize = 372;
const DRIP_LAND: usize = 373;
const DRIP_HANG: usize = 371;
pub const INFESTED: usize = 374;
pub const RAID_OMEN: usize = 375;
pub const TRIAL_OMEN: usize = 376;
pub const SHRIEK: usize = 377;
const FLASH: usize = 378;
const GENERIC: usize = 0;
const GLINT: usize = 177;
const SPLASH: usize = 19;
const BUBBLE: usize = 32;
pub const LAVA: usize = 380;
pub const SONIC_BOOM: usize = 323;

pub fn sheet_cells() -> Vec<(usize, String)> {
    let mut cells = Vec::new();
    for &(first, prefix, frames) in GROUPS {
        for frame in 0..frames {
            cells.push((first + frame, format!("{prefix}{frame}")));
        }
    }
    for &(cell, name) in SINGLES {
        cells.push((cell, name.to_string()));
    }
    cells
}

#[derive(Debug, Clone, Copy)]
enum Life {
    /// `over / (0.2 + 0.8 u)`, the smoke law, plus `add`.
    Over(f64, i32),
    Range(i32, i32),
    /// `base / (0.1 + 0.9 u)` (the falling spore blossom).
    Wide(f64),
}

/// Tables of a `Behaviour::Track`: alpha by age, the first pictures and the repeating ones.
#[derive(Debug, PartialEq)]
struct Tracks {
    alphas: &'static [f32],
    head: &'static [u8],
    cycle: &'static [u8],
}

/// The shriek fades in steps (measured: 31 values for its 30 ticks).
static SHRIEK_TRACK: Tracks = Tracks {
    alphas: &[
        1.0, 0.996, 0.996, 0.914, 0.914, 0.914, 0.8233, 0.8233, 0.7453, 0.7453, 0.7453, 0.7453,
        0.6253, 0.6253, 0.6253, 0.6253, 0.492, 0.492, 0.492, 0.492, 0.366, 0.366, 0.2667, 0.2667,
        0.21, 0.1747, 0.1527, 0.108, 0.0853, 0.0407, 0.0187,
    ],
    head: &[],
    cycle: &[],
};
/// The flash dims in two steps.
static FLASH_TRACK: Tracks = Tracks {
    alphas: &[1.0, 0.71, 0.71, 0.4025, 0.4025],
    head: &[],
    cycle: &[],
};
/// The fishing splash repeats 0, 0, 1, 2 from a random phase (real tracks: `00012001...` and
/// `012001...`).
static FISHING_TRACKS: [Tracks; 4] = [
    Tracks {
        alphas: &[],
        head: &[],
        cycle: &[0, 0, 1, 2],
    },
    Tracks {
        alphas: &[],
        head: &[],
        cycle: &[0, 1, 2, 0],
    },
    Tracks {
        alphas: &[],
        head: &[],
        cycle: &[1, 2, 0, 0],
    },
    Tracks {
        alphas: &[],
        head: &[],
        cycle: &[2, 0, 0, 1],
    },
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Law {
    Track(&'static Tracks),
    /// One of several tables, picked at random at birth.
    TrackOf(&'static [Tracks]),
    Std,
    Town,
    Campfire,
    Lava,
    Still,
    /// The dust plume: gravity and friction that shrink with the age.
    Plume,
    /// A falling leaf: the wind it takes, the power of its growth and whether it turns.
    Leaf(f32, f32, bool),
    /// A falling drip and the index of what it becomes when it lands (`LANDS`).
    Fall(u8),
    /// A bubble in water (`Wet`) and the current going down.
    Wet,
    Current,
    Firefly,
    /// A hanging drip: the falling kind it becomes (an index into `FALLS`) and whether it cools.
    Hang(u8, bool),
}

#[derive(Debug, Clone, Copy)]
enum Size {
    /// `(1 + u) * mult` times the base size.
    Base(f32),
    Fixed(f32),
    /// The common size times `lo + (hi - lo) * u` (the bubbles).
    Scaled(f32, f32),
    /// One of two sizes by a coin toss (the leaves).
    Coin(f32, f32),
    /// Uniform in the range.
    Range(f32, f32),
    /// `lo + (hi - lo) * u^pow`.
    Skew(f32, f32, f32),
}

#[derive(Debug, Clone, Copy)]
enum Colour {
    White,
    Fixed([f32; 3]),
    /// One random grey in the range.
    Grey(f32, f32),
    /// One random grey in the range plus a fixed shift per channel (the dust plume).
    Shade(f32, f32, [f32; 3]),
    /// The colour of the packet's colour data.
    Data,
}

#[derive(Debug, Clone, Copy)]
struct Spec {
    id: i32,
    first: usize,
    law: Law,
    /// More than one start sprite: `first + below(pick)`.
    pick: u32,
    /// A random alpha in the range (dolphin).
    alpha_range: Option<[f32; 2]>,
    anim: Anim,
    friction: f32,
    gravity: f32,
    collides: bool,
    life: Life,
    size: Size,
    /// Start velocity: uniform per axis in the range, added to the packet's.
    vel: [[f64; 2]; 3],
    /// The start velocity ranges are `[mean, half width]` of a triangle (two uniforms) instead.
    normal: bool,
    colour: Colour,
    alpha: f32,
    fade: bool,
}

const ZERO: [[f64; 2]; 3] = [[0.0; 2]; 3];
const EFFECT_VEL: [[f64; 2]; 3] = [[-0.0145, 0.0145], [-0.0025, 0.0455], [-0.0145, 0.0145]];

const fn spell(id: i32, first: usize) -> Spec {
    Spec {
        id,
        first,
        law: Law::Std,
        pick: 0,
        alpha_range: None,
        anim: Anim::None,
        friction: 0.96,
        gravity: -0.1,
        collides: false,
        life: Life::Over(8.0, 0),
        size: Size::Base(0.75),
        vel: EFFECT_VEL,
        normal: false,
        colour: Colour::White,
        alpha: 1.0,
        fade: false,
    }
}

const fn still(id: i32, first: usize, frames: i32, life: Life, size: Size) -> Spec {
    Spec {
        id,
        first,
        law: Law::Std,
        pick: 0,
        alpha_range: None,
        anim: Anim::Forward {
            first: first as i32,
            frames,
        },
        friction: 0.98,
        gravity: 0.0,
        collides: false,
        life,
        size,
        vel: ZERO,
        normal: false,
        colour: Colour::White,
        alpha: 1.0,
        fade: false,
    }
}

/// The falling drip each hanging drip becomes, by particle id (`DRIP_FALL + index`).
pub const FALLS: [i32; 6] = [13, 10, 78, 87, 96, 94];

/// What a falling drip becomes where it lands, by particle id (`DRIP_LAND + index`): the splash,
/// the landing lava, honey and obsidian tear.
pub const LANDS: [i32; 4] = [68, 11, 79, 88];

const fn hang(id: i32, colour: [f32; 3], fall: u8, cooling: bool, life: i32, gravity: f32) -> Spec {
    Spec {
        law: Law::Hang(fall, cooling),
        gravity,
        collides: true,
        colour: Colour::Fixed(colour),
        anim: Anim::None,
        friction: 0.02,
        ..still(
            id,
            DRIP_HANG,
            1,
            Life::Range(life, life),
            Size::Skew(1.0, 2.0, 1.0),
        )
    }
}

const WATER: [f32; 3] = [0.2, 0.3, 1.0];
const LAVA_DRIP: [f32; 3] = [1.0, 0.28571, 0.08333];
const HONEY: [f32; 3] = [0.522, 0.408, 0.082];
const OBSIDIAN: [f32; 3] = [0.51172, 0.03125, 0.89062];
const NECTAR: [f32; 3] = [0.92, 0.782, 0.72];

const fn drip(id: i32, first: usize, colour: [f32; 3], over: f64, gravity: f32) -> Spec {
    Spec {
        friction: 0.98,
        gravity,
        collides: true,
        colour: Colour::Fixed(colour),
        anim: Anim::None,
        ..still(id, first, 1, Life::Over(over, 0), Size::Skew(1.0, 2.0, 1.0))
    }
}

const fn fall(id: i32, first: usize, colour: [f32; 3], over: f64, gravity: f32, land: u8) -> Spec {
    Spec {
        law: Law::Fall(land),
        ..drip(id, first, colour, over, gravity)
    }
}

const fn town(id: i32, first: usize, life: Life, colour: Colour, alpha: Option<[f32; 2]>) -> Spec {
    Spec {
        law: Law::Town,
        collides: true,
        anim: Anim::None,
        colour,
        alpha_range: alpha,
        vel: [[-0.0028, 0.0028], [-0.001, 0.0048], [-0.0028, 0.0028]],
        ..still(id, first, 1, life, Size::Skew(0.5, 2.05, 1.0))
    }
}

const fn campfire(id: i32, life: Life, alpha: f32) -> Spec {
    Spec {
        law: Law::Campfire,
        pick: 12,
        anim: Anim::None,
        collides: true,
        gravity: 7.5e-5,
        alpha,
        vel: [[0.0, 0.0], [0.0, 0.002], [0.0, 0.0]],
        ..still(id, BIG_SMOKE, 1, life, Size::Skew(3.0, 6.0, 1.0))
    }
}

const SPECS: &[Spec] = &[
    // infested, raid omen, trial omen: the effect motion with one sprite each.
    spell(33, INFESTED),
    spell(111, RAID_OMEN),
    spell(112, TRIAL_OMEN),
    // entity effect: the effect sprites with the packet's colour.
    Spec {
        anim: Anim::Reverse {
            first: 192,
            frames: 8,
        },
        colour: Colour::Data,
        ..spell(21, 199)
    },
    // sculk soul
    Spec {
        id: 37,
        first: SCULK_SOUL,
        law: Law::Std,
        pick: 0,
        alpha_range: None,
        anim: Anim::Forward {
            first: SCULK_SOUL as i32,
            frames: 11,
        },
        friction: 0.96,
        gravity: 0.0,
        collides: true,
        life: Life::Over(8.0, 4),
        size: Size::Base(1.5),
        vel: [[-0.00134, 0.00134], [-0.0002, 0.00255], [-0.00144, 0.0014]],
        normal: false,
        colour: Colour::White,
        alpha: 1.0,
        fade: false,
    },
    // sculk charge and its pop
    Spec {
        friction: 0.96,
        life: Life::Range(8, 19),
        size: Size::Base(1.5),
        ..still(38, SCULK_CHARGE, 7, Life::Range(8, 19), Size::Base(1.5))
    },
    Spec {
        friction: 0.96,
        ..still(39, SCULK_POP, 4, Life::Range(6, 9), Size::Base(1.0))
    },
    // shriek, flash and the fishing splash
    Spec {
        law: Law::Track(&SHRIEK_TRACK),
        vel: [[0.0; 2], [0.1, 0.1], [0.0; 2]],
        ..still(103, SHRIEK, 1, Life::Range(30, 30), Size::Fixed(8.5))
    },
    Spec {
        law: Law::Track(&FLASH_TRACK),
        ..still(42, FLASH, 1, Life::Range(4, 4), Size::Base(1.0))
    },
    Spec {
        law: Law::TrackOf(&FISHING_TRACKS),
        ..still(31, SPLASH, 1, Life::Over(8.0, 0), Size::Base(1.0))
    },
    // gusts: a still picture of 12 and 7 frames
    still(24, GUST, 12, Life::Range(12, 15), Size::Fixed(10.0)),
    still(25, SMALL_GUST, 7, Life::Range(12, 15), Size::Fixed(1.5)),
    // trial spawner detection (plain and ominous)
    Spec {
        friction: 0.96,
        gravity: -0.1,
        collides: true,
        vel: [[0.0, 0.0], [-0.0428, 0.2066], [0.0, 0.0]],
        ..still(106, TRIAL, 5, Life::Range(12, 23), Size::Base(1.125))
    },
    Spec {
        friction: 0.96,
        gravity: -0.1,
        collides: true,
        vel: [[0.0, 0.0], [-0.0428, 0.2066], [0.0, 0.0]],
        ..still(
            107,
            TRIAL_OMINOUS,
            5,
            Life::Range(12, 23),
            Size::Base(1.125),
        )
    },
    // underwater and the nether spores
    Spec {
        friction: 1.0,
        colour: Colour::Fixed([0.4, 0.4, 0.7]),
        life: Life::Over(16.0, 0),
        size: Size::Skew(0.239, 1.513, 1.0),
        anim: Anim::None,
        ..still(67, GENERIC, 1, Life::Over(16.0, 0), Size::Base(1.0))
    },
    Spec {
        friction: 1.0,
        colour: Colour::Fixed([0.9, 0.4, 0.5]),
        life: Life::Over(16.0, 0),
        size: Size::Skew(0.639, 2.276, 1.0),
        vel: [[-0.139, 0.126], [-0.0576, 0.2459], [-0.15, 0.117]],
        anim: Anim::None,
        ..still(83, GENERIC, 1, Life::Over(16.0, 0), Size::Base(1.0))
    },
    Spec {
        friction: 1.0,
        colour: Colour::Fixed([0.1, 0.1, 0.3]),
        life: Life::Over(16.0, 0),
        size: Size::Skew(0.656, 2.3, 1.0),
        vel: [[-0.1544, 0.161], [-0.0363, 0.2647], [-0.1463, 0.1262]],
        anim: Anim::None,
        ..still(84, GENERIC, 1, Life::Over(16.0, 0), Size::Base(1.0))
    },
    // spore blossom air: a long life, a slow sink
    Spec {
        friction: 1.0,
        gravity: 0.01,
        colour: Colour::Fixed([0.32, 0.5, 0.22]),
        vel: [[0.0, 0.09], [-0.02, 0.05], [0.003, 0.09]],
        normal: true,
        anim: Anim::None,
        ..still(
            85,
            DRIP_FALL,
            1,
            Life::Range(504, 989),
            Size::Skew(0.677, 2.208, 1.0),
        )
    },
    // the town aura: composter, mycelium, dolphin, egg crack
    town(44, GLINT, Life::Range(3, 7), Colour::White, None),
    town(
        55,
        GENERIC,
        Life::Over(20.0, 0),
        Colour::Grey(0.2, 0.3),
        None,
    ),
    town(
        74,
        GENERIC,
        Life::Over(10.0, 0),
        Colour::Fixed([0.3, 0.5, 1.0]),
        Some([0.3, 1.0]),
    ),
    town(104, GLINT, Life::Over(20.0, 0), Colour::White, None),
    // campfire smoke: a sprite of twelve at random
    campfire(75, Life::Range(80, 129), 0.9),
    campfire(76, Life::Range(280, 329), 0.95),
    // lava
    Spec {
        law: Law::Lava,
        gravity: 0.75,
        collides: true,
        friction: 0.999,
        life: Life::Over(16.0, 0),
        size: Size::Skew(0.28, 4.1, 1.3),
        vel: [[-0.11, 0.11], [0.05, 0.45], [-0.1, 0.1]],
        ..still(54, LAVA, 1, Life::Over(16.0, 0), Size::Base(1.0))
    },
    // sonic boom
    Spec {
        law: Law::Still,
        colour: Colour::Grey(0.4, 1.0),
        vel: [[-0.14, 0.16], [-0.04, 0.24], [-0.14, 0.13]],
        ..still(28, SONIC_BOOM, 16, Life::Range(16, 16), Size::Fixed(15.0))
    },
    // rain
    Spec {
        pick: 4,
        anim: Anim::None,
        friction: 0.98,
        gravity: 1.5,
        collides: true,
        vel: [[-0.04, 0.04], [0.1, 0.3], [-0.04, 0.04]],
        ..still(59, SPLASH, 1, Life::Over(8.0, 0), Size::Skew(1.0, 2.0, 1.0))
    },
    // the falling leaves: 300 ticks, a gust that grows with the age
    Spec {
        law: Law::Leaf(0.005, 1.25, false),
        pick: 12,
        anim: Anim::None,
        gravity: 0.00075,
        collides: true,
        vel: ZERO,
        ..still(34, CHERRY, 1, Life::Range(300, 300), Size::Coin(0.5, 0.75))
    },
    Spec {
        law: Law::Leaf(0.025, 1.0, true),
        pick: 12,
        anim: Anim::None,
        gravity: 0.00021,
        collides: true,
        vel: [[0.0, 0.0], [-0.021, -0.021], [0.0, 0.0]],
        ..still(35, PALE_OAK, 1, Life::Range(300, 300), Size::Coin(1.0, 1.5))
    },
    Spec {
        law: Law::Leaf(0.025, 1.0, true),
        pick: 12,
        anim: Anim::None,
        gravity: 0.00021,
        collides: true,
        colour: Colour::Data,
        vel: [[0.0, 0.0], [-0.021, -0.021], [0.0, 0.0]],
        ..still(36, LEAF, 1, Life::Range(300, 300), Size::Coin(1.0, 1.5))
    },
    // the dust plume
    Spec {
        law: Law::Plume,
        anim: Anim::Reverse {
            first: GENERIC as i32,
            frames: 8,
        },
        gravity: 0.5,
        friction: 0.96,
        collides: true,
        size: Size::Base(0.75),
        life: Life::Over(7.0, 0),
        colour: Colour::Shade(0.5347, 0.7275, [0.0, -0.0353, 0.0314]),
        vel: [[-0.105, 0.105], [0.115, 0.299], [-0.105, 0.105]],
        ..still(105, GENERIC, 1, Life::Over(7.0, 0), Size::Base(0.75))
    },
    // the bubble column going up and the current going down
    Spec {
        law: Law::Wet,
        anim: Anim::None,
        gravity: -0.125,
        friction: 0.85,
        collides: true,
        vel: [[-0.02, 0.02]; 3],
        ..still(72, BUBBLE, 1, Life::Over(40.0, 0), Size::Scaled(0.2, 0.8))
    },
    Spec {
        law: Law::Current,
        anim: Anim::None,
        gravity: 0.002,
        friction: 0.98,
        collides: false,
        vel: [[0.0, 0.0], [-0.05, -0.05], [0.0, 0.0]],
        ..still(71, BUBBLE, 1, Life::Range(30, 90), Size::Scaled(0.2, 0.8))
    },
    // the firefly: life 200 to 300, size 0.125 to 0.21
    Spec {
        law: Law::Firefly,
        anim: Anim::None,
        friction: 0.96,
        gravity: 0.0,
        collides: false,
        alpha: 0.0,
        vel: [[-0.13, 0.13], [-0.035, 0.198], [-0.13, 0.13]],
        ..still(
            114,
            FIREFLY,
            1,
            Life::Range(200, 300),
            Size::Range(0.1255, 0.2105),
        )
    },
    // the hanging drips
    hang(12, WATER, 0, false, 40, 0.03),
    hang(9, [1.0; 3], 1, true, 40, 0.03),
    hang(77, [0.622, 0.508, 0.082], 2, false, 100, 0.0003),
    hang(86, OBSIDIAN, 3, false, 100, 0.0003),
    hang(95, WATER, 4, false, 40, 0.03),
    hang(93, [1.0; 3], 5, true, 40, 0.03),
    // the falling drips: a gravity of 0.06 a tick (1.5 of the common 0.04 scale)
    fall(13, DRIP_FALL, WATER, 64.0, 1.5, 0),
    fall(96, DRIP_FALL, WATER, 64.0, 1.5, 0),
    fall(10, DRIP_LAND, LAVA_DRIP, 16.0, 1.5, 1),
    drip(11, DRIP_LAND, LAVA_DRIP, 16.0, 1.5),
    fall(94, DRIP_LAND, LAVA_DRIP, 16.0, 1.5, 1),
    fall(78, DRIP_LAND, HONEY, 128.0, 0.25, 2),
    drip(79, DRIP_LAND, HONEY, 128.0, 1.5),
    fall(87, DRIP_LAND, OBSIDIAN, 28.0, 0.25, 3),
    drip(88, DRIP_LAND, OBSIDIAN, 28.0, 1.5),
    drip(80, DRIP_FALL, NECTAR, 16.0, 0.175),
    Spec {
        life: Life::Wide(70.0),
        ..drip(81, DRIP_FALL, [0.32, 0.5, 0.22], 16.0, 0.125)
    },
];

/// The table row of a particle id.
pub fn find(id: i32) -> Option<usize> {
    SPECS.iter().position(|s| s.id == id)
}

/// The particle ids this module handles.
pub fn ids() -> impl Iterator<Item = i32> {
    SPECS.iter().map(|s| s.id)
}

fn argb(data: &ParticleData) -> [f32; 3] {
    match data {
        ParticleData::Color(c) => [
            ((c >> 16) & 255) as f32 / 255.0,
            ((c >> 8) & 255) as f32 / 255.0,
            (c & 255) as f32 / 255.0,
        ],
        ParticleData::Spell { color, .. } => [
            ((color >> 16) & 255) as f32 / 255.0,
            ((color >> 8) & 255) as f32 / 255.0,
            (color & 255) as f32 / 255.0,
        ],
        _ => [1.0; 3],
    }
}

/// Makes one particle of table row `row`.
pub fn make(
    row: usize,
    pos: [f64; 3],
    vel: [f64; 3],
    data: &ParticleData,
    rng: &mut Rng,
) -> Option<Particle> {
    let s = SPECS.get(row)?;
    let mut own = [0.0; 3];
    for (axis, r) in own.iter_mut().zip(s.vel) {
        *axis = if s.normal {
            r[0] + r[1] * (rng.unit() + rng.unit() - 1.0)
        } else {
            uni(rng, r[0], r[1])
        };
    }
    let v = plus(vel, own);
    let behaviour = match s.law {
        Law::Std => Behaviour::Std121 {
            friction: s.friction,
            anim: s.anim,
            fade: s.fade,
        },
        Law::Track(t) => Behaviour::Track {
            friction: s.friction,
            first: s.first as i32,
            alphas: t.alphas,
            head: t.head,
            cycle: t.cycle,
        },
        Law::TrackOf(tables) => {
            let t = &tables[rng.below(tables.len() as u32) as usize];
            Behaviour::Track {
                friction: s.friction,
                first: s.first as i32,
                alphas: t.alphas,
                head: t.head,
                cycle: t.cycle,
            }
        }
        Law::Town => Behaviour::Town,
        Law::Campfire => Behaviour::Campfire,
        Law::Lava => Behaviour::LavaSmoke,
        Law::Still => Behaviour::Still { anim: s.anim },
        Law::Plume => Behaviour::Plume { anim: s.anim },
        Law::Leaf(wind, pow, spins) => Behaviour::Leaf {
            wind,
            pow,
            spin: if spins {
                uni(rng, 0.07, 0.2) as f32
            } else {
                0.0
            },
            phase: if spins {
                0.0
            } else {
                uni(rng, 0.0, 1.05) as f32
            },
        },
        Law::Fall(land) => Behaviour::Fall {
            land: mako_particles::DRIP_LAND + land,
        },
        Law::Wet => Behaviour::Wet {
            friction: s.friction,
        },
        Law::Current => Behaviour::Current,
        Law::Firefly => Behaviour::Firefly,
        Law::Hang(fall, cooling) => Behaviour::Hang {
            cooling,
            fall: mako_particles::DRIP_FALL + fall,
        },
    };
    let mut p = Particle::new(pos, v, behaviour);
    p.gravity = s.gravity;
    p.collides = s.collides;
    let first = match s.anim {
        Anim::Reverse { first, frames } => first + frames - 1,
        Anim::Forward { first, .. } => first,
        Anim::None => {
            s.first as i32
                + if s.pick > 1 {
                    rng.below(s.pick) as i32
                } else {
                    0
                }
        }
    };
    p.set_index(first);
    p.scale = match s.size {
        Size::Base(m) => base_scale(rng) * m,
        Size::Fixed(v) => v,
        Size::Coin(a, b) => {
            if rng.unit() < 0.5 {
                a
            } else {
                b
            }
        }
        Size::Scaled(lo, hi) => base_scale(rng) * (lo + (hi - lo) * rng.unit() as f32),
        Size::Range(lo, hi) => lo + (hi - lo) * rng.unit() as f32,
        Size::Skew(lo, hi, pow) => lo + (hi - lo) * (rng.unit() as f32).powf(pow),
    };
    p.max_age = match s.life {
        Life::Over(over, add) => life_over(rng, over) + add,
        Life::Range(lo, hi) => lo + rng.below((hi - lo + 1) as u32) as i32,
        Life::Wide(base) => (base / (rng.unit() * 0.9 + 0.1)) as i32,
    };
    p.colour = match s.colour {
        Colour::White => [1.0; 3],
        Colour::Fixed(c) => c,
        Colour::Grey(lo, hi) => [lo + (hi - lo) * rng.unit() as f32; 3],
        Colour::Shade(lo, hi, shift) => {
            let c = lo + (hi - lo) * rng.unit() as f32;
            [c + shift[0], c + shift[1], c + shift[2]]
        }
        Colour::Data => argb(data),
    };
    p.alpha = match s.alpha_range {
        Some([lo, hi]) => lo + (hi - lo) * rng.unit() as f32,
        None => s.alpha,
    };
    p.max_age = p.max_age.max(1);
    Some(p)
}
