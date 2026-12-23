//! More 1.21.11 particle types a server can send in the Level Particles packet: dust and dust
//! transition, note, happy and angry villager, splash, end rod, totem, the effect family, soul
//! and soul fire flame, small flame and item crack. Every number comes from the real client's
//! particle engine recorded by the oracle (`1.21.11-particles/09_packet_more_a`, `10_...b`,
//! `11_packet_shapes`, `01_packet_types`; see the checklist row and the difftest
//! `particles_1211`). The random parts are fitted to the recorded ranges and medians.

use mako_particles::spawn::{BLOCK_DUST, HEART, WATER_SPLASH, make as make_old};
use mako_particles::{Anim, Behaviour, Particle, Rng, Sprite};
use mako_protocol::v774::metadata::{ParticleData, PositionSource};

pub const ID_ANGRY_VILLAGER: i32 = 0;
pub const ID_DUST: i32 = 14;
pub const ID_DUST_COLOR_TRANSITION: i32 = 15;
pub const ID_EFFECT: i32 = 16;
pub const ID_END_ROD: i32 = 20;
pub const ID_SOUL_FIRE_FLAME: i32 = 40;
pub const ID_SOUL: i32 = 41;
pub const ID_HAPPY_VILLAGER: i32 = 43;
pub const ID_INSTANT_EFFECT: i32 = 46;
pub const ID_ITEM: i32 = 47;
pub const ID_NOTE: i32 = 56;
pub const ID_TOTEM_OF_UNDYING: i32 = 66;
pub const ID_SPLASH: i32 = 68;
pub const ID_WITCH: i32 = 69;
pub const ID_SMALL_FLAME: i32 = 91;
pub const ID_COPPER_FIRE_FLAME: i32 = 5;
pub const ID_DRAGON_BREATH: i32 = 8;
pub const ID_ENCHANT: i32 = 19;
pub const ID_FIREWORK: i32 = 30;
pub const ID_ITEM_SLIME: i32 = 50;
const ID_ITEM_COBWEB: i32 = 51;
pub const ID_ITEM_SNOWBALL: i32 = 52;
pub const ID_PORTAL: i32 = 58;
pub const ID_WHITE_SMOKE: i32 = 61;
pub const ID_SNEEZE: i32 = 62;
pub const ID_SPIT: i32 = 63;
pub const ID_SQUID_INK: i32 = 64;
pub const ID_BUBBLE_POP: i32 = 70;
pub const ID_NAUTILUS: i32 = 73;
pub const ID_FALLING_DUST: i32 = 29;
pub const ID_VIBRATION: i32 = 48;
pub const ID_TRAIL: i32 = 49;
pub const ID_VAULT_CONNECTION: i32 = 108;
pub const ID_OMINOUS_SPAWNING: i32 = 110;
pub const ID_ASH: i32 = 82;
pub const ID_REVERSE_PORTAL: i32 = 89;
pub const ID_WHITE_ASH: i32 = 90;
pub const ID_SNOWFLAKE: i32 = 92;
pub const ID_GLOW_SQUID_INK: i32 = 97;
pub const ID_GLOW: i32 = 98;
pub const ID_WAX_ON: i32 = 99;
pub const ID_WAX_OFF: i32 = 100;
pub const ID_ELECTRIC_SPARK: i32 = 101;
pub const ID_SCRAPE: i32 = 102;

const NOTE_CELL: usize = 176;
const GLINT_CELL: usize = 177;
const ANGRY_CELL: usize = 178;
const SOUL_FIRE_CELL: usize = 179;
const GLITTER_CELL: usize = 184;
const EFFECT_CELL: usize = 192;
const SPELL_CELL: usize = 200;
const SOUL_CELL: usize = 208;
/// The 26 enchanting glyphs (`sga_a` to `sga_z`).
const SGA_CELL: usize = 96;
const SGA_GLYPHS: usize = 26;
pub(crate) const SPARK_CELL: usize = 236;
const SPARK_FRAMES: i32 = 8;
const BUBBLE_POP_CELL: usize = 244;
const BUBBLE_POP_FRAMES: i32 = 5;
const GLOW_CELL: usize = 249;
const NAUTILUS_CELL: usize = 250;
const COPPER_FIRE_CELL: usize = 251;
const VAULT_CELL: usize = 384;
const OMINOUS_CELL: usize = 385;
const VIBRATION_CELL: usize = 386;
const GENERIC_CELL: usize = 0;
const FLAME_CELL: usize = 48;
const GLITTER_FRAMES: i32 = 8;
const SOUL_FRAMES: i32 = 11;
const GENERIC_FRAMES: i32 = 8;
/// A server can ask for any duration; no particle outlives this.
const MAX_GLIDE_TICKS: i32 = 600;

/// The dust colour of the blocks that keep their own (measured, `particles-events3/types_b`).
pub fn dust_colour(block: &str) -> Option<[f32; 3]> {
    let value = match block {
        "sand" => 0xDBD3A0,
        "red_sand" => 0xA95821,
        "gravel" => 0x807C7B,
        "suspicious_sand" => 0xF7E9A3,
        "suspicious_gravel" => 0x707070,
        "anvil" | "chipped_anvil" | "damaged_anvil" => 0xA7A7A7,
        "dragon_egg" => 0x000000,
        "stone" => 0x707070,
        "dirt" => 0x976D4D,
        "oak_planks" => 0x8F7748,
        "white_concrete_powder" => 0xFFFFFF,
        "orange_concrete_powder" => 0xD87F33,
        "magenta_concrete_powder" => 0xB24CD8,
        "light_blue_concrete_powder" => 0x6699D8,
        "yellow_concrete_powder" => 0xE5E533,
        "lime_concrete_powder" => 0x7FCC19,
        "pink_concrete_powder" => 0xF27FA5,
        "gray_concrete_powder" => 0x4C4C4C,
        "light_gray_concrete_powder" => 0x999999,
        "cyan_concrete_powder" => 0x4C7F99,
        "purple_concrete_powder" => 0x7F3FB2,
        "blue_concrete_powder" => 0x334CB2,
        "brown_concrete_powder" => 0x664C33,
        "green_concrete_powder" => 0x667F33,
        "red_concrete_powder" => 0x993333,
        "black_concrete_powder" => 0x191919,
        _ => return None,
    };
    Some(rgb(value))
}

/// The extra cells these particles use in the particle sheet, with the 1.21.11 texture names.
pub fn sheet_cells() -> Vec<(usize, String)> {
    let mut cells = vec![
        (NOTE_CELL, "note".to_string()),
        (GLINT_CELL, "glint".to_string()),
        (ANGRY_CELL, "angry".to_string()),
        (SOUL_FIRE_CELL, "soul_fire_flame".to_string()),
        (GLOW_CELL, "glow".to_string()),
        (NAUTILUS_CELL, "nautilus".to_string()),
        (COPPER_FIRE_CELL, "copper_fire_flame".to_string()),
        (VAULT_CELL, "vault_connection".to_string()),
        (OMINOUS_CELL, "ominous_spawning".to_string()),
        (VIBRATION_CELL, "vibration".to_string()),
    ];
    for glyph in 0..SGA_GLYPHS {
        let letter = char::from(b'a' + glyph as u8);
        cells.push((SGA_CELL + glyph, format!("sga_{letter}")));
    }
    for frame in 0..SPARK_FRAMES as usize {
        cells.push((SPARK_CELL + frame, format!("spark_{frame}")));
    }
    for frame in 0..BUBBLE_POP_FRAMES as usize {
        cells.push((BUBBLE_POP_CELL + frame, format!("bubble_pop_{frame}")));
    }
    for frame in 0..GLITTER_FRAMES as usize {
        cells.push((GLITTER_CELL + frame, format!("glitter_{frame}")));
        cells.push((EFFECT_CELL + frame, format!("effect_{frame}")));
        cells.push((SPELL_CELL + frame, format!("spell_{frame}")));
    }
    for frame in 0..SOUL_FRAMES as usize {
        cells.push((SOUL_CELL + frame, format!("soul_{frame}")));
    }
    cells.extend(crate::v774_registry_particles::sheet_cells());
    cells
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum More {
    Dust,
    DustTransition,
    Effect,
    InstantEffect,
    Witch,
    EndRod,
    SoulFireFlame,
    SmallFlame,
    Soul,
    Happy,
    Angry,
    Item,
    /// The slime ball and snowball pieces (no item data, their own random start speed).
    ItemFixed,
    Note,
    Totem,
    Splash,
    Glow,
    WaxOn,
    WaxOff,
    Scrape,
    ElectricSpark,
    Snowflake,
    Firework,
    Spit,
    SquidInk,
    GlowSquidInk,
    Ash,
    WhiteAsh,
    WhiteSmoke,
    Sneeze,
    DragonBreath,
    BubblePop,
    CopperFire,
    Portal,
    ReversePortal,
    Enchant,
    Nautilus,
    FallingDust,
    Trail,
    Vibration,
    VaultConnection,
    OminousSpawning,
    /// A row of the registry table of `v774_registry_particles`.
    Registry(u16),
}

/// The type behind a 1.21.11 particle id, `None` for the ones this module does not draw.
pub fn kind(id: i32) -> Option<More> {
    Some(match id {
        ID_DUST => More::Dust,
        ID_DUST_COLOR_TRANSITION => More::DustTransition,
        ID_EFFECT => More::Effect,
        ID_INSTANT_EFFECT => More::InstantEffect,
        ID_WITCH => More::Witch,
        ID_END_ROD => More::EndRod,
        ID_SOUL_FIRE_FLAME => More::SoulFireFlame,
        ID_SMALL_FLAME => More::SmallFlame,
        ID_SOUL => More::Soul,
        ID_HAPPY_VILLAGER => More::Happy,
        ID_ANGRY_VILLAGER => More::Angry,
        ID_ITEM => More::Item,
        ID_NOTE => More::Note,
        ID_TOTEM_OF_UNDYING => More::Totem,
        ID_SPLASH => More::Splash,
        ID_ITEM_SLIME | ID_ITEM_COBWEB | ID_ITEM_SNOWBALL => More::ItemFixed,
        ID_GLOW => More::Glow,
        ID_WAX_ON => More::WaxOn,
        ID_WAX_OFF => More::WaxOff,
        ID_SCRAPE => More::Scrape,
        ID_ELECTRIC_SPARK => More::ElectricSpark,
        ID_SNOWFLAKE => More::Snowflake,
        ID_FIREWORK => More::Firework,
        ID_SPIT => More::Spit,
        ID_SQUID_INK => More::SquidInk,
        ID_GLOW_SQUID_INK => More::GlowSquidInk,
        ID_ASH => More::Ash,
        ID_WHITE_ASH => More::WhiteAsh,
        ID_WHITE_SMOKE => More::WhiteSmoke,
        ID_SNEEZE => More::Sneeze,
        ID_DRAGON_BREATH => More::DragonBreath,
        ID_BUBBLE_POP => More::BubblePop,
        ID_COPPER_FIRE_FLAME => More::CopperFire,
        ID_PORTAL => More::Portal,
        ID_REVERSE_PORTAL => More::ReversePortal,
        ID_ENCHANT => More::Enchant,
        ID_NAUTILUS => More::Nautilus,
        ID_FALLING_DUST => More::FallingDust,
        ID_TRAIL => More::Trail,
        ID_VIBRATION => More::Vibration,
        ID_VAULT_CONNECTION => More::VaultConnection,
        ID_OMINOUS_SPAWNING => More::OminousSpawning,
        _ => return crate::v774_registry_particles::find(id).map(|row| More::Registry(row as u16)),
    })
}

/// The item whose pieces a particle without item data breaks into (slime and snowball), by name.
pub fn fixed_item(id: i32) -> Option<&'static str> {
    match id {
        ID_ITEM_SLIME => Some("slime_ball"),
        ID_ITEM_SNOWBALL => Some("snowball"),
        ID_ITEM_COBWEB => Some("cobweb"),
        _ => None,
    }
}

/// What an item crack particle needs from the item: a solid tile of the block atlas and the
/// average colour of each quarter of the item's icon (the real particle shows one quarter of the
/// icon; here it is drawn as the flat colour of that quarter).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemTexture {
    pub solid: [f32; 4],
    pub quarters: [[f32; 3]; 4],
    /// Sheet UV rectangles of the four quarters of the item's icon, when it has a texture cell:
    /// the particle then shows that quarter's texels instead of its average colour.
    pub texels: Option<[[f32; 4]; 4]>,
}

/// A random kick: each axis uniform in `-0.4 * scale ..= 0.4 * scale`.
fn kick(rng: &mut Rng, scale: f64) -> [f64; 3] {
    [
        rng.signed() * 0.4 * scale,
        rng.signed() * 0.4 * scale,
        rng.signed() * 0.4 * scale,
    ]
}

pub(crate) fn plus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `(1..2) * 0.1` half sizes of the common particle: `scale` is the half size over 0.1.
pub(crate) fn base_scale(rng: &mut Rng) -> f32 {
    ((rng.unit() * 0.5 + 0.5) * 2.0) as f32
}

/// 8 over 0.2 to 1.0, the lifetime law of the smoke family.
pub(crate) fn life_over(rng: &mut Rng, over: f64) -> i32 {
    life(rng, over)
}

fn life(rng: &mut Rng, over: f64) -> i32 {
    (over / (rng.unit() * 0.8 + 0.2)) as i32
}

/// Uniform in `lo..hi`.
pub(crate) fn uni(rng: &mut Rng, lo: f64, hi: f64) -> f64 {
    lo + (hi - lo) * rng.unit()
}

/// A start velocity uniform in each axis' recorded range, added to the packet's.
fn spread(rng: &mut Rng, vel: [f64; 3], x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> [f64; 3] {
    [
        vel[0] + uni(rng, x[0], x[1]),
        vel[1] + uni(rng, y[0], y[1]),
        vel[2] + uni(rng, z[0], z[1]),
    ]
}

fn rgb(color: i32) -> [f32; 3] {
    [
        ((color >> 16) & 255) as f32 / 255.0,
        ((color >> 8) & 255) as f32 / 255.0,
        (color & 255) as f32 / 255.0,
    ]
}

fn std(
    pos: [f64; 3],
    vel: [f64; 3],
    friction: f32,
    gravity: f32,
    anim: Anim,
    cell: usize,
) -> Particle {
    let mut p = Particle::new(
        pos,
        vel,
        Behaviour::Std121 {
            friction,
            anim,
            fade: false,
        },
    );
    p.gravity = gravity;
    p.collides = false;
    p.set_index(cell as i32);
    p
}

fn generic() -> Anim {
    Anim::Reverse {
        first: GENERIC_CELL as i32,
        frames: GENERIC_FRAMES,
    }
}

/// The dust shade: the colour is dimmed by a random 0.5 to 0.97 (recorded red 0.50..0.95).
fn dust_shade(rng: &mut Rng) -> f32 {
    (0.5 + rng.unit() * 0.47) as f32
}

/// Makes one particle of `kind` born at `pos` with the packet's velocity `vel`.
pub fn make(
    kind: More,
    pos: [f64; 3],
    vel: [f64; 3],
    data: &ParticleData,
    item: Option<&ItemTexture>,
    rng: &mut Rng,
) -> Option<Particle> {
    let mut p = match kind {
        More::Dust | More::DustTransition => {
            let (scale, from, to) = match data {
                ParticleData::Dust { color, scale } => (*scale, rgb(*color), rgb(*color)),
                ParticleData::DustColorTransition {
                    from_color,
                    to_color,
                    scale,
                } => (*scale, rgb(*from_color), rgb(*to_color)),
                _ => (1.0, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            };
            let scale = if scale.is_finite() {
                scale.clamp(0.01, 4.0)
            } else {
                1.0
            };
            let mut p = std(pos, kick(rng, 0.04), 0.96, 0.0, generic(), GENERIC_CELL + 7);
            p.scale = base_scale(rng) * 0.75 * scale;
            p.max_age = (life(rng, 8.0) as f64 * f64::from(scale)) as i32;
            let shade = dust_shade(rng);
            p.colour = from.map(|c| c * shade);
            if kind == More::DustTransition {
                // Each end of the fade has its own random shade (recorded: the red end 0.72, the
                // blue end 0.77 on one particle).
                let end_shade = dust_shade(rng);
                p.behaviour = Behaviour::Fade {
                    friction: 0.96,
                    from: p.colour,
                    to: to.map(|c| c * end_shade),
                };
            }
            p
        }
        More::Effect | More::InstantEffect | More::Witch => {
            let (first, colour) = match (kind, data) {
                (More::Effect, ParticleData::Spell { color, .. }) => (EFFECT_CELL, rgb(*color)),
                (More::InstantEffect, ParticleData::Spell { color, .. }) => {
                    (SPELL_CELL, rgb(*color))
                }
                (More::Effect, _) => (EFFECT_CELL, [1.0; 3]),
                _ => (SPELL_CELL, [1.0; 3]),
            };
            let mut p = std(
                pos,
                plus(kick(rng, 0.058), vel),
                0.96,
                -0.1,
                Anim::Reverse {
                    first: first as i32,
                    frames: GLITTER_FRAMES,
                },
                first + 7,
            );
            p.scale = base_scale(rng) * 0.75;
            p.max_age = life(rng, 8.0);
            p.colour = colour;
            if kind == More::Witch {
                let c = (0.35 + rng.unit() * 0.5) as f32;
                p.colour = [c, 0.0, c];
            }
            p
        }
        More::EndRod | More::Totem => {
            let totem = kind == More::Totem;
            let mut p = std(
                pos,
                vel,
                if totem { 0.6 } else { 0.91 },
                if totem { 1.25 } else { 0.0125 },
                Anim::Reverse {
                    first: GLITTER_CELL as i32,
                    frames: GLITTER_FRAMES,
                },
                GLITTER_CELL + 7,
            );
            p.scale = base_scale(rng) * 0.75;
            p.max_age = 60 + rng.below(12) as i32;
            p.behaviour = Behaviour::Std121 {
                friction: if totem { 0.6 } else { 0.91 },
                anim: Anim::Reverse {
                    first: GLITTER_CELL as i32,
                    frames: GLITTER_FRAMES,
                },
                fade: true,
            };
            if totem {
                // Two palettes were recorded: greens and yellows.
                let t = rng.unit() as f32;
                p.colour = if rng.below(4) != 0 {
                    [0.1 + 0.18 * t, 0.4 + 0.3 * t, rng.unit() as f32 * 0.2]
                } else {
                    [0.62 + 0.17 * t, 0.65 + 0.24 * t, rng.unit() as f32 * 0.2]
                };
            }
            p
        }
        More::SoulFireFlame | More::SmallFlame => {
            let soul = kind == More::SoulFireFlame;
            let cell = if soul { SOUL_FIRE_CELL } else { FLAME_CELL };
            let mut p = std(
                pos,
                plus(kick(rng, 0.0037), vel),
                0.96,
                0.0,
                Anim::None,
                cell,
            );
            p.scale = base_scale(rng) * if soul { 1.0 } else { 0.5 };
            p.max_age = life(rng, 8.0) + 4;
            p.full_bright = true;
            p
        }
        More::Soul => {
            let mut p = std(
                pos,
                plus(kick(rng, 0.0041), vel),
                0.96,
                0.0,
                Anim::Forward {
                    first: SOUL_CELL as i32,
                    frames: SOUL_FRAMES,
                },
                SOUL_CELL,
            );
            p.scale = base_scale(rng) * 1.5;
            p.max_age = life(rng, 8.0) + 4;
            p
        }
        More::Happy => {
            let mut p = Particle::new(pos, kick(rng, 0.0081), Behaviour::Countdown { drag: 0.99 });
            p.collides = false;
            p.set_index(GLINT_CELL as i32);
            p.scale = base_scale(rng) * (0.5 + 0.55 * rng.unit() as f32);
            p.max_age = (life(rng, 8.0) as f64 * 2.5) as i32;
            p
        }
        More::Angry => {
            // The heart's motion with the angry cloud sprite, born half a block higher.
            let mut p = make_old(HEART, [pos[0], pos[1] + 0.5, pos[2]], [0.0; 3], None, rng)?;
            let k = kick(rng, 0.0035);
            p.vel = plus(p.vel, k);
            p.set_index(ANGRY_CELL as i32);
            p.collides = false;
            p
        }
        More::Note => {
            let mut p = std(pos, [0.0; 3], 0.66, 0.0, Anim::None, NOTE_CELL);
            let k = kick(rng, 0.0035);
            p.vel = [k[0], k[1] + 0.2, k[2]];
            let hue = vel[0] as f32 * std::f32::consts::TAU;
            let third = std::f32::consts::TAU / 3.0;
            p.colour = [
                (hue.sin() * 0.65 + 0.35).max(0.0),
                ((hue + third).sin() * 0.65 + 0.35).max(0.0),
                ((hue + 2.0 * third).sin() * 0.65 + 0.35).max(0.0),
            ];
            p.scale = base_scale(rng) * 1.5;
            p.max_age = 6;
            p
        }
        More::Splash => {
            // The splash of 1.8.9 keeps the same motion; the gravity is 0.04.
            make_old(WATER_SPLASH, pos, vel, None, rng)?
        }
        More::Glow | More::WaxOn | More::WaxOff | More::Scrape | More::ElectricSpark => {
            let v = if kind == More::Glow {
                spread(
                    rng,
                    vel,
                    [-0.0143, 0.0147],
                    [-0.0041, 0.0479],
                    [-0.0143, 0.0151],
                )
            } else if kind == More::ElectricSpark {
                vel.map(|v| v * 0.25)
            } else {
                vel
            };
            let mut p = std(pos, v, 0.96, 0.0, Anim::None, GLOW_CELL);
            p.scale = base_scale(rng) * 0.75;
            p.max_age = match kind {
                More::Glow => life(rng, 8.0),
                More::ElectricSpark => 2 + rng.below(2) as i32,
                // Recorded: 10 to 39, median 23: close to uniform.
                _ => 10 + rng.below(30) as i32,
            };
            let first = rng.unit() < 0.52;
            p.colour = match kind {
                More::Glow if first => [0.6, 1.0, 0.8],
                More::Glow => [0.08, 0.4, 0.4],
                More::WaxOn => [0.91, 0.55, 0.08],
                More::Scrape if first => [0.43, 0.77, 0.62],
                More::Scrape => [0.29, 0.58, 0.51],
                _ => [1.0, 0.9, 1.0],
            };
            p
        }
        More::Snowflake | More::Spit => {
            let snow = kind == More::Snowflake;
            let mut p = std(
                pos,
                plus(vel, [0.0; 3]),
                if snow { 1.0 } else { 0.9 },
                if snow { 0.225 } else { 0.5 },
                generic(),
                GENERIC_CELL + 7,
            );
            p.behaviour = if snow { Behaviour::Snow } else { p.behaviour };
            p.collides = true;
            let v = [
                rng.signed() * 0.0497,
                rng.signed() * 0.0497,
                rng.signed() * 0.0497,
            ];
            p.vel = plus(v, vel);
            p.scale = if snow {
                {
                    let u = rng.unit() as f32;
                    1.0 + 0.88 * u * u
                }
            } else {
                let u = rng.unit() as f32;
                1.0 + 4.8 * u * u
            };
            p.max_age = life(rng, 18.0);
            p.colour = if snow {
                [0.923, 0.964, 0.999]
            } else {
                [(0.7 + 0.3 * rng.unit()) as f32; 3]
            };
            p
        }
        More::Firework => {
            let mut p = std(
                pos,
                vel,
                0.91,
                0.1,
                Anim::Reverse {
                    first: SPARK_CELL as i32,
                    frames: SPARK_FRAMES,
                },
                SPARK_CELL + 7,
            );
            p.behaviour = Behaviour::Std121 {
                friction: 0.91,
                anim: Anim::Reverse {
                    first: SPARK_CELL as i32,
                    frames: SPARK_FRAMES,
                },
                fade: true,
            };
            p.collides = true;
            p.scale = base_scale(rng) * 0.75;
            p.max_age = 48 + rng.below(12) as i32;
            p.alpha = 0.99;
            p
        }
        More::SquidInk | More::GlowSquidInk => {
            let glow = kind == More::GlowSquidInk;
            let mut p = std(pos, vel, 0.92, 0.20109, generic(), GENERIC_CELL + 7);
            p.behaviour = Behaviour::Late {
                friction: 0.92,
                anim: generic(),
                fade: true,
            };
            p.scale = 5.0;
            // Recorded: 6 to 28, median 10, so most live a short while.
            let u = rng.unit();
            p.max_age = 6 + (u * u * if glow { 23.0 } else { 22.0 }) as i32;
            p.colour = if glow { [0.2, 0.8, 0.6] } else { [0.0; 3] };
            p
        }
        More::Ash | More::WhiteAsh => {
            let white = kind == More::WhiteAsh;
            let v = if white {
                {
                    // Recorded: mostly small, with a tail to -0.18 / -0.21 / -0.17.
                    let (a, b, c) = (rng.unit(), rng.unit(), rng.unit());
                    [
                        vel[0] + 0.006 - 0.188 * a * a,
                        vel[1] - 0.0044 - 0.2048 * b * b,
                        vel[2] + 0.0113 - 0.1803 * c * c,
                    ]
                }
            } else {
                spread(
                    rng,
                    vel,
                    [-0.0111, 0.0103],
                    [-0.0208, 0.0016],
                    [-0.0116, 0.0104],
                )
            };
            let mut p = std(
                pos,
                v,
                0.96,
                if white { 0.0125 } else { 0.1 },
                Anim::None,
                GENERIC_CELL,
            );
            p.scale = base_scale(rng) * 0.75;
            p.max_age = life(rng, 20.0);
            p.colour = if white {
                [0.7294, 0.6941, 0.7608]
            } else {
                [(0.5 * rng.unit()) as f32; 3]
            };
            p
        }
        More::WhiteSmoke => {
            let v = spread(
                rng,
                vel,
                [-0.0146, 0.012],
                [-0.0044, 0.0248],
                [-0.0141, 0.0169],
            );
            let mut p = std(pos, v, 0.96, -0.1, generic(), GENERIC_CELL + 7);
            p.collides = true;
            p.scale = base_scale(rng) * 0.75;
            p.max_age = life(rng, 8.0);
            p.colour = [0.7294, 0.6941, 0.7608];
            p
        }
        More::Sneeze => {
            let v = spread(
                rng,
                vel,
                [-0.0165, 0.0133],
                [-0.0029, 0.0239],
                [-0.0136, 0.0126],
            );
            let mut p = std(pos, v, 0.96, 0.0, generic(), GENERIC_CELL + 7);
            p.scale = base_scale(rng) * 1.85;
            p.max_age = life(rng, 13.0) + 4;
            p.colour = [0.22, 1.0, 0.53];
            p.alpha = 0.4;
            p
        }
        More::DragonBreath => {
            let mut p = std(
                pos,
                vel,
                0.96,
                0.0,
                Anim::Forward {
                    first: (GENERIC_CELL + 5) as i32,
                    frames: 3,
                },
                GENERIC_CELL + 5,
            );
            p.scale = base_scale(rng) * 0.75;
            p.max_age = life(rng, 20.0);
            let t = rng.unit() as f32;
            p.colour = [0.718 + 0.153 * t, 0.0, 0.8236 + 0.1528 * t];
            p
        }
        More::BubblePop => {
            let mut p = std(
                pos,
                vel,
                1.0,
                0.2,
                Anim::Forward {
                    first: BUBBLE_POP_CELL as i32,
                    frames: BUBBLE_POP_FRAMES,
                },
                BUBBLE_POP_CELL,
            );
            p.collides = true;
            p.scale = base_scale(rng);
            p.max_age = 4;
            p
        }
        More::CopperFire => {
            let v = spread(
                rng,
                vel,
                [-0.0015, 0.0013],
                [-0.0005, 0.0026],
                [-0.0015, 0.0015],
            );
            let mut p = std(pos, v, 0.96, 0.0, Anim::None, COPPER_FIRE_CELL);
            p.scale = base_scale(rng);
            p.max_age = life(rng, 8.0) + 4;
            p.full_bright = true;
            p
        }
        More::Portal | More::ReversePortal => {
            let reverse = kind == More::ReversePortal;
            let mut p = std(pos, vel, 0.98, 0.0, Anim::None, GENERIC_CELL);
            p.set_index((GENERIC_CELL + rng.below(8) as usize) as i32);
            if !reverse {
                p.behaviour = Behaviour::Portal121 { origin: pos };
                p.scale = (0.5 + 0.2 * rng.unit()) as f32;
                p.max_age = 40 + rng.below(10) as i32;
            } else {
                p.collides = true;
                p.scale = (0.75 + 0.3 * rng.unit()) as f32;
                p.max_age = 60 + rng.below(2) as i32;
            }
            let k = (0.4 + 0.6 * rng.unit()) as f32;
            p.colour = [k * 0.9, k * 0.3, k];
            p
        }
        More::Enchant | More::Nautilus => {
            let mut p = std(pos, vel, 0.98, 0.0, Anim::None, NAUTILUS_CELL);
            if kind == More::Enchant {
                p.set_index((SGA_CELL + rng.below(SGA_GLYPHS as u32) as usize) as i32);
            }
            p.behaviour = Behaviour::Enchant121 { origin: pos };
            p.scale = (0.2 + 0.5 * rng.unit()) as f32;
            p.max_age = 30 + rng.below(10) as i32;
            let k = (0.4 + 0.6 * rng.unit()) as f32;
            p.colour = [k * 0.9, k * 0.9, k];
            p
        }
        More::VaultConnection => {
            let mut p = std(pos, vel, 0.98, 0.0, Anim::None, VAULT_CELL);
            p.behaviour = Behaviour::Vault { origin: pos };
            p.pos = plus(pos, vel);
            p.prev = p.pos;
            p.scale = ((0.2 + 0.5 * rng.unit()) * 1.5) as f32;
            p.max_age = 30 + rng.below(10) as i32;
            let k = (0.4 + 0.6 * rng.unit()) as f32;
            p.colour = [k * 0.9, k * 0.9, k];
            p.alpha = 0.0;
            p.full_bright = true;
            p
        }
        More::OminousSpawning => {
            let from = rgb(0x45AEFE);
            let mut p = std(pos, vel, 0.98, 0.0, Anim::None, OMINOUS_CELL);
            p.behaviour = Behaviour::Straight { origin: pos, from };
            p.pos = plus(pos, vel);
            p.prev = p.pos;
            p.scale = ((0.2 + 0.5 * rng.unit()) * (3.0 + 2.0 * rng.unit())) as f32;
            p.max_age = 25 + rng.below(5) as i32;
            p.colour = from;
            p.full_bright = true;
            p
        }
        More::Trail => {
            let ParticleData::Trail {
                target,
                color,
                duration,
            } = data
            else {
                return None;
            };
            if !target.iter().all(|v| v.is_finite()) {
                return None;
            }
            let mut p = std(pos, [0.0; 3], 0.98, 0.0, Anim::None, GENERIC_CELL);
            p.behaviour = Behaviour::Glide { target: *target };
            p.scale = 2.6;
            p.max_age = (*duration).clamp(1, MAX_GLIDE_TICKS);
            p.colour = rgb(*color).map(|c| (c * (0.875 + 0.25 * rng.unit() as f32)).min(1.0));
            p.full_bright = true;
            p
        }
        More::Vibration => {
            // The game turns a target that is an entity into the trail's form, at its place now.
            let (target, ticks) = match data {
                ParticleData::Vibration {
                    source: PositionSource::Block(at),
                    ticks,
                } => ([at.x, at.y, at.z].map(|v| f64::from(v) + 0.5), *ticks),
                ParticleData::Trail {
                    target, duration, ..
                } if target.iter().all(|v| v.is_finite()) => (*target, *duration),
                _ => return None,
            };
            let mut p = std(pos, [0.0; 3], 0.98, 0.0, Anim::None, VIBRATION_CELL);
            p.behaviour = Behaviour::Glide { target };
            p.scale = 3.0;
            p.max_age = ticks.clamp(1, MAX_GLIDE_TICKS);
            p.full_bright = true;
            p
        }
        More::FallingDust => {
            let mut p = std(pos, [0.0; 3], 1.0, 0.0, Anim::None, GENERIC_CELL + 7);
            // A random angle to start from and a turn of up to 18 degrees a tick either way.
            p.roll = (rng.unit() as f32) * std::f32::consts::TAU;
            p.prev_roll = p.roll;
            p.behaviour = Behaviour::FallingDust {
                spin: (rng.unit() as f32 - 0.5) * 36.0f32.to_radians(),
            };
            p.collides = true;
            p.scale = base_scale(rng) * 0.675;
            let life = (32.0 / (0.2 + 0.8 * rng.unit())) as i32;
            p.max_age = ((f64::from(life) * 0.9) as i32).max(1);
            p
        }
        More::Registry(row) => {
            crate::v774_registry_particles::make(usize::from(row), pos, vel, data, rng)?
        }
        More::Item | More::ItemFixed => {
            let texture = item?;
            let mut p = make_old(
                BLOCK_DUST,
                pos,
                [0.0; 3],
                Some(Sprite::Block {
                    rect: texture.solid,
                    tint: [1.0; 3],
                }),
                rng,
            )?;
            // Item pieces fall like the old item crack: gravity 1, friction 0.98, life 4 to 39,
            // half size 0.05..0.10, born with the packet's velocity and a small kick.
            p.vel = if kind == More::ItemFixed {
                // Recorded for the slime ball and snowball: x and z within +-0.14, y -0.03..0.22.
                spread(rng, vel, [-0.14, 0.12], [-0.0285, 0.2212], [-0.13, 0.15])
            } else {
                plus(kick(rng, 0.04), vel)
            };
            p.scale = base_scale(rng) * 0.5;
            p.max_age = (4.0 / (rng.unit() * 0.9 + 0.1)) as i32;
            let quarter = rng.below(4) as usize;
            p.colour = texture.quarters[quarter];
            if let Some(texels) = texture.texels {
                p.sprite = Sprite::Item {
                    rect: texels[quarter],
                };
                p.colour = [1.0; 3];
            }
            p.gravity = 1.0;
            p
        }
    };
    p.max_age = p.max_age.max(1);
    Some(p)
}

/// The swirl colour of a mob effect by its registry name, `None` for the instant effects, which
/// have no swirl, and for names it does not know.
pub fn effect_colour(name: &str) -> Option<i32> {
    if matches!(
        name,
        "minecraft:instant_health" | "minecraft:instant_damage" | "minecraft:saturation"
    ) {
        return None;
    }
    match crate::v774_effect_colors::effect_color(name) {
        0 => None,
        colour => i32::try_from(colour).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::effect_colour;

    #[test]
    fn swirls_take_the_colour_of_their_own_effect() {
        assert_eq!(effect_colour("minecraft:hunger"), Some(0x58_7653));
        assert_eq!(effect_colour("minecraft:night_vision"), Some(0xC2_FF66));
        assert_eq!(effect_colour("minecraft:instant_health"), None);
        assert_eq!(effect_colour("minecraft:unheard_of"), None);
    }
}
