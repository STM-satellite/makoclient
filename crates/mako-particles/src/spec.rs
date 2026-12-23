use mako_physics::Aabb;
use mako_world::World;

use crate::{Particle, Rng, move_by};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sprite {
    Sheet { cell: [i32; 2] },
    Block { rect: [f32; 4], tint: [f32; 3] },
    Item { rect: [f32; 4] },
    Footprint,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockTexture {
    pub rect: [f32; 4],
    pub tint: [f32; 3],
}

impl BlockTexture {
    pub const fn plain(rect: [f32; 4]) -> Self {
        Self {
            rect,
            tint: [1.0; 3],
        }
    }
}

/// How a 1.21.11 particle picks its sprite from the cells of an animation as it ages
/// (the cell is `age * (frames - 1) / max_age`, counted forward or backward).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Anim {
    None,
    Forward { first: i32, frames: i32 },
    Reverse { first: i32, frames: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behaviour {
    /// The common 1.21.11 particle tick, measured from the real client's recorded motion: age,
    /// gravity (`0.04 * gravity`), the move, the friction on all three axes, 0.7 on the ground.
    Std121 {
        friction: f32,
        anim: Anim,
        /// The alpha falls from the middle of the life on (totem, end rod).
        fade: bool,
    },
    /// Dust that changes colour over its life (dust color transition): the common tick with the
    /// dust sprites and a colour moving from `from` to `to`.
    Fade {
        friction: f32,
        from: [f32; 3],
        to: [f32; 3],
    },
    Falling,
    /// Like `Std121` but the move comes first and the gravity after it (squid ink, bubble pop;
    /// measured: the first tick keeps the particle where it was born).
    Late {
        friction: f32,
        anim: Anim,
        fade: bool,
    },
    /// The 1.21 portal: the age counts first, then the position follows the new age.
    Portal121 {
        origin: [f64; 3],
    },
    /// The 1.21 enchanting glyph and nautilus: the age counts first, then the position follows.
    Enchant121 {
        origin: [f64; 3],
    },
    /// The vault's glyphs (1.21.11): the enchanting path, unseen for the first quarter of the
    /// life and then fading in to 0.6.
    Vault {
        origin: [f64; 3],
    },
    /// The ominous spawner's motes: straight from `origin + vel` to `origin`, their colour turning
    /// from `from` to white.
    Straight {
        origin: [f64; 3],
        from: [f32; 3],
    },
    /// Trail and vibration (1.21.11): each tick one part in the ticks left of the way to `target`.
    Glide {
        target: [f64; 3],
    },
    /// Falling dust (1.21.11): the move, then 0.003 more speed down, at most 0.14 a tick.
    /// Turns by `spin` radians every tick while it is in the air.
    FallingDust {
        spin: f32,
    },
    /// The 1.21.11 town aura (composter, mycelium, dolphin, egg crack): the move, then 0.99 on
    /// every axis, no gravity (measured).
    Town,
    /// The 1.21.11 campfire smoke: a random nudge of up to 0.0002 on x and z and the tiny gravity
    /// first, then the move without friction; the alpha falls by 0.015 a tick in the last 60 ticks.
    Campfire,
    /// The 1.21.11 lava spark: the lava motion, and a smoke particle at its place most ticks
    /// (a request with kind `LAVA_SMOKE`).
    LavaSmoke,
    /// A hanging drip (1.21.11): gravity first, the move, then 0.02 on every axis; the cooling
    /// lava drip fades its green and blue by the age. At the end of its life it asks for the
    /// falling drip `fall` (a request kind, see `DRIP_FALL`).
    Hang {
        cooling: bool,
        fall: u8,
    },
    /// The dust plume (1.21.11, measured): the gravity and the friction both shrink every tick
    /// (gravity by 0.88, friction from 0.96 by 0.92 a tick), so the puff stalls as it rises.
    Plume {
        anim: Anim,
    },
    /// The common tick with the alpha and the picture read from tables by age (shriek, flash,
    /// fishing): `alphas[age]` (the last one after the end), the picture `first + head[age]`, then
    /// `cycle` repeated.
    Track {
        friction: f32,
        first: i32,
        alphas: &'static [f32],
        head: &'static [u8],
        cycle: &'static [u8],
    },
    /// A falling leaf (1.21.11, measured, 300 ticks): gravity takes `gravity` off the fall every
    /// tick, and a gust adds `wind * (age / max_age)^pow` to the sideways speed, turning by
    /// `spin` radians a tick (or, with no spin, along the fixed direction `phase`).
    Leaf {
        wind: f32,
        pow: f32,
        spin: f32,
        phase: f32,
    },
    /// The firefly (1.21.11, measured): no gravity, 0.96 on every axis, and a new random slow
    /// drift (+-0.045 a tick on each axis) at age 1 and then about one tick in eleven. The alpha
    /// rises by 2 / life a tick to 1 at half the life, stays, and from 0.7 of the life falls by
    /// 10 / (3 * life) a tick.
    Firefly,
    /// A falling drip (1.21.11): the common tick with 0.98 on every axis; when it touches the
    /// ground it ends and asks for what it becomes there (`land`, a request kind, see `DRIP_LAND`).
    Fall {
        land: u8,
    },
    /// A bubble in water (1.21.11, measured): the age, the gravity (negative lifts), the move, the
    /// friction; it ends where the water ends (bubble column up).
    Wet {
        friction: f32,
    },
    /// The current going down (1.21.11, measured): it sinks 0.05 a tick and its sideways speed is
    /// `0.07 * old + 0.042 * (cos, sin)(0.08 * (age - 1))`, a swirl; it ends where the water ends.
    Current,
    /// A picture that stays where it is while its frames run (sonic boom).
    Still {
        anim: Anim,
    },
    /// The snowflake: gravity, the move, then 0.95 on x and z and 0.9 on y (measured).
    Snow,
    Smoke {
        drag: f32,
        base: i32,
        lift: bool,
    },
    Crit,
    /// The 1.21.11 critical hit physics: gravity first, then the move, then the 0.7 drag
    /// (measured from the real client's recorded motion, no collision).
    Crit121,
    Drift {
        drag: f32,
        animate: bool,
        lift: bool,
    },
    Countdown {
        drag: f64,
    },
    Splash,
    Wake,
    Lava,
    Shovel,
    Spark,
    Burst {
        fade: Option<[f32; 3]>,
        flicker: bool,
        trail: bool,
    },
    Portal {
        origin: [f64; 3],
    },
    Enchant {
        origin: [f64; 3],
    },
    Bubble,
    Suspended,
    Drip {
        lava: bool,
        hang: i32,
    },
    Fixed {
        frame: i32,
        frames: i32,
    },
    Frames {
        first: i32,
        frames: i32,
    },
}

pub fn sheet_uv(cell: [i32; 2]) -> [f32; 4] {
    let u = cell[0].rem_euclid(16) as f32 / 16.0;
    let v = cell[1].rem_euclid(16) as f32 / 16.0;
    [u, v, u + 1.0 / 16.0, v + 1.0 / 16.0]
}

/// The sheet's uv rectangle of a cell for a sheet `rows` cells tall (16 wide).
pub fn sheet_uv_rows(cell: [i32; 2], rows: i32) -> [f32; 4] {
    let rows = rows.max(1);
    let u = cell[0].rem_euclid(16) as f32 / 16.0;
    let v = cell[1].rem_euclid(rows) as f32 / rows as f32;
    [u, v, u + 1.0 / 16.0, v + 1.0 / rows as f32]
}

const BURST_FADE_RATE: f32 = 0.2;

fn aged_out(p: &mut Particle) -> bool {
    let old = p.age;
    p.age += 1;
    old >= p.max_age
}

fn counted_out(p: &mut Particle) -> bool {
    let old = p.max_age;
    p.max_age -= 1;
    old <= 0
}

fn fade_index(p: &Particle) -> i32 {
    7 - p.age * 8 / p.max_age
}

fn scale_velocity(p: &mut Particle, factor: f64) {
    for v in &mut p.vel {
        *v *= factor;
    }
}

fn ground_friction(p: &mut Particle) {
    if p.on_ground {
        p.vel[0] *= f64::from(0.7f32);
        p.vel[2] *= f64::from(0.7f32);
    }
}

fn water_at(world: &World, pos: [f64; 3]) -> bool {
    let id = world
        .block(
            pos[0].floor() as i32,
            pos[1].floor() as i32,
            pos[2].floor() as i32,
        )
        .id();
    matches!(id, 8 | 9)
}

fn below_liquid_surface(world: &World, pos: [f64; 3]) -> bool {
    let (x, y, z) = (
        pos[0].floor() as i32,
        pos[1].floor() as i32,
        pos[2].floor() as i32,
    );
    let state = world.block(x, y, z);
    if !matches!(state.id(), 8..=11) {
        return false;
    }
    let level = if state.meta() >= 8 { 0 } else { state.meta() };
    let surface = (y + 1) as f32 - f32::from(level + 1) / 9.0;
    pos[1] < f64::from(surface)
}

fn animate(p: &mut Particle, anim: Anim) {
    let (first, frames, reverse) = match anim {
        Anim::None => return,
        Anim::Forward { first, frames } => (first, frames, false),
        Anim::Reverse { first, frames } => (first, frames, true),
    };
    let step = (p.age * (frames - 1) / p.max_age.max(1)).clamp(0, frames - 1);
    p.set_index(first + if reverse { frames - 1 - step } else { step });
}

pub(crate) fn tick(p: &mut Particle, world: &World, boxes: &mut Vec<Aabb>, rng: &mut Rng) -> bool {
    match p.behaviour {
        Behaviour::Fade { friction, from, to } => {
            let dead = aged_out(p);
            animate(
                p,
                Anim::Reverse {
                    first: 0,
                    frames: 8,
                },
            );
            let t = p.age as f32 / (p.max_age + 1) as f32;
            p.colour = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t);
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(friction));
            ground_friction(p);
            !dead
        }
        Behaviour::Std121 {
            friction,
            anim,
            fade,
        } => {
            let dead = aged_out(p);
            animate(p, anim);
            if fade && p.age > p.max_age / 2 {
                p.alpha = 1.0 - (p.age - p.max_age / 2) as f32 / p.max_age as f32;
            }
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(friction));
            ground_friction(p);
            !dead
        }
        Behaviour::Late {
            friction,
            anim,
            fade,
        } => {
            let dead = aged_out(p);
            animate(p, anim);
            if fade && p.age > p.max_age / 2 {
                p.alpha = 1.0 - (p.age - p.max_age / 2) as f32 / p.max_age as f32;
            }
            move_by(p, world, boxes);
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            scale_velocity(p, f64::from(friction));
            ground_friction(p);
            !dead
        }
        Behaviour::Portal121 { origin } => {
            let dead = aged_out(p);
            let f = p.age as f32 / p.max_age as f32;
            let g = 1.0 - (-f + f * f * 2.0);
            p.pos = [
                origin[0] + p.vel[0] * f64::from(g),
                origin[1] + p.vel[1] * f64::from(g) + f64::from(1.0 - f),
                origin[2] + p.vel[2] * f64::from(g),
            ];
            !dead
        }
        Behaviour::Enchant121 { origin } => {
            let dead = aged_out(p);
            let f = 1.0 - p.age as f32 / p.max_age as f32;
            let h = 1.0 - f;
            let h = h * h;
            let h = h * h;
            p.pos = [
                origin[0] + p.vel[0] * f64::from(f),
                origin[1] + p.vel[1] * f64::from(f) - f64::from(h * 1.2),
                origin[2] + p.vel[2] * f64::from(f),
            ];
            !dead
        }
        Behaviour::Vault { origin } => {
            let dead = aged_out(p);
            let t = p.age as f32 / p.max_age.max(1) as f32;
            let f = 1.0 - t;
            let h = t * t * t * t;
            p.pos = [
                origin[0] + p.vel[0] * f64::from(f),
                origin[1] + p.vel[1] * f64::from(f) - f64::from(h * 1.2),
                origin[2] + p.vel[2] * f64::from(f),
            ];
            p.alpha = ((t - 0.25) / 0.75).clamp(0.0, 1.0) * 0.6;
            !dead
        }
        Behaviour::Straight { origin, from } => {
            let dead = aged_out(p);
            let t = p.age as f32 / p.max_age.max(1) as f32;
            p.pos = std::array::from_fn(|i| origin[i] + p.vel[i] * f64::from(1.0 - t));
            p.colour = from.map(|c| c + (1.0 - c) * t);
            !dead
        }
        Behaviour::Glide { target } => {
            let dead = aged_out(p);
            let left = f64::from((p.max_age - p.age).max(1));
            p.pos = std::array::from_fn(|i| p.pos[i] + (target[i] - p.pos[i]) / left);
            !dead
        }
        Behaviour::FallingDust { spin } => {
            let dead = aged_out(p);
            animate(
                p,
                Anim::Reverse {
                    first: 0,
                    frames: 8,
                },
            );
            p.prev_roll = p.roll;
            p.roll += spin;
            move_by(p, world, boxes);
            if p.on_ground {
                p.roll = 0.0;
                p.prev_roll = 0.0;
            }
            p.vel[1] = (p.vel[1] - 0.003).max(-0.14);
            !dead
        }
        Behaviour::Town => {
            let dead = aged_out(p);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.99f32));
            !dead
        }
        Behaviour::Campfire => {
            let dead = aged_out(p);
            p.vel[0] += rng.signed() * 0.0002;
            p.vel[2] += rng.signed() * 0.0002;
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            if p.age >= p.max_age - 60 && p.alpha > 0.01 {
                p.alpha -= 0.015;
            }
            !dead
        }
        Behaviour::LavaSmoke => {
            let dead = aged_out(p);
            p.vel[1] -= 0.03;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.999f32));
            ground_friction(p);
            if rng.unit() as f32 > p.age as f32 / p.max_age as f32 {
                p.spawn = Some(crate::SpawnRequest {
                    kind: crate::LAVA_SMOKE,
                    pos: p.pos,
                    vel: p.vel,
                });
            }
            !dead
        }
        Behaviour::Hang { cooling, fall } => {
            let dead = aged_out(p);
            if cooling {
                let age = p.age as f32;
                p.colour[1] = 16.0 / (age + 15.0);
                p.colour[2] = 8.0 / (14.0 + 2.0 * age);
            }
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.02f32));
            if dead {
                p.spawn = Some(crate::SpawnRequest {
                    kind: fall,
                    pos: p.pos,
                    vel: [0.0; 3],
                });
            }
            !dead
        }
        Behaviour::Plume { anim } => {
            let dead = aged_out(p);
            animate(p, anim);
            p.gravity *= 0.88;
            let friction = 0.96 * 0.92f64.powi(p.age);
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, friction);
            ground_friction(p);
            !dead
        }
        Behaviour::Track {
            friction,
            first,
            alphas,
            head,
            cycle,
        } => {
            let dead = aged_out(p);
            let age = p.age.max(0) as usize;
            if let Some(&alpha) = alphas.get(age).or(alphas.last()) {
                p.alpha = alpha;
            }
            let frame = head
                .get(age)
                .or_else(|| (!cycle.is_empty()).then(|| &cycle[(age - head.len()) % cycle.len()]))
                .or(head.last());
            if let Some(&frame) = frame {
                p.set_index(first + i32::from(frame));
            }
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(friction));
            ground_friction(p);
            !dead
        }
        Behaviour::Leaf {
            wind,
            pow,
            spin,
            phase,
        } => {
            let dead = aged_out(p);
            let age = p.age as f32;
            let gust = f64::from(wind * (age / p.max_age.max(1) as f32).powf(pow));
            let angle = if spin > 0.0 {
                f64::from(spin * age)
            } else {
                f64::from(phase)
            };
            p.vel[0] += gust * angle.cos();
            p.vel[2] += gust * angle.sin();
            p.vel[1] -= f64::from(p.gravity);
            move_by(p, world, boxes);
            ground_friction(p);
            !dead
        }
        Behaviour::Firefly => {
            let dead = aged_out(p);
            let life = p.max_age.max(1) as f32;
            let age = p.age as f32;
            p.alpha = (2.0 * age / life)
                .min((life - age) * 10.0 / (3.0 * life))
                .clamp(0.0, 1.0);
            if p.age == 1 || rng.unit() < 0.09 {
                p.vel = [
                    rng.signed() * 0.045,
                    rng.signed() * 0.045,
                    rng.signed() * 0.045,
                ];
            }
            move_by(p, world, boxes);
            scale_velocity(p, 0.96);
            !dead
        }
        Behaviour::Fall { land } => {
            let dead = aged_out(p);
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            ground_friction(p);
            if p.on_ground && !dead {
                p.spawn = Some(crate::SpawnRequest {
                    kind: land,
                    pos: p.pos,
                    vel: [0.0; 3],
                });
                return false;
            }
            !dead
        }
        Behaviour::Wet { friction } => {
            let dead = aged_out(p);
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(friction));
            !dead && water_at(world, p.pos)
        }
        Behaviour::Current => {
            let dead = aged_out(p);
            let angle = 0.08f32 * (p.age - 1) as f32;
            p.vel[0] = 0.07 * p.vel[0] + 0.042 * f64::from(mako_physics::cos(angle));
            p.vel[2] = 0.07 * p.vel[2] + 0.042 * f64::from(mako_physics::sin(angle));
            p.vel[1] = -0.05;
            move_by(p, world, boxes);
            !dead && water_at(world, p.pos)
        }
        Behaviour::Still { anim } => {
            let dead = aged_out(p);
            animate(p, anim);
            !dead
        }
        Behaviour::Snow => {
            let dead = aged_out(p);
            animate(
                p,
                Anim::Reverse {
                    first: 0,
                    frames: 8,
                },
            );
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            p.vel[0] *= f64::from(0.95f32);
            p.vel[1] *= f64::from(0.9f32);
            p.vel[2] *= f64::from(0.95f32);
            ground_friction(p);
            !dead
        }
        Behaviour::Falling => {
            let dead = aged_out(p);
            p.vel[1] -= 0.04 * f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Smoke { drag, base, lift } => {
            let dead = aged_out(p);
            p.set_index(base + fade_index(p));
            p.vel[1] += 0.004;
            move_by(p, world, boxes);
            if lift && p.pos[1] == p.prev[1] {
                p.vel[0] *= 1.1;
                p.vel[2] *= 1.1;
            }
            scale_velocity(p, f64::from(drag));
            ground_friction(p);
            !dead
        }
        Behaviour::Crit => {
            let dead = aged_out(p);
            p.colour[1] = (f64::from(p.colour[1]) * 0.96) as f32;
            p.colour[2] = (f64::from(p.colour[2]) * 0.9) as f32;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.7f32));
            p.vel[1] -= f64::from(0.02f32);
            ground_friction(p);
            !dead
        }
        Behaviour::Crit121 => {
            let dead = aged_out(p);
            p.colour[1] = (f64::from(p.colour[1]) * 0.96) as f32;
            p.colour[2] = (f64::from(p.colour[2]) * 0.9) as f32;
            p.vel[1] -= f64::from(0.02f32);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.7f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Drift {
            drag,
            animate,
            lift,
        } => {
            let dead = aged_out(p);
            if animate {
                p.set_index(fade_index(p));
            }
            move_by(p, world, boxes);
            if lift && p.pos[1] == p.prev[1] {
                p.vel[0] *= 1.1;
                p.vel[2] *= 1.1;
            }
            scale_velocity(p, f64::from(drag));
            ground_friction(p);
            !dead
        }
        Behaviour::Countdown { drag } => {
            move_by(p, world, boxes);
            scale_velocity(p, drag);
            !counted_out(p)
        }
        Behaviour::Splash => {
            p.vel[1] -= f64::from(p.gravity);
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            let mut alive = !counted_out(p);
            if p.on_ground {
                if rng.unit() < 0.5 {
                    alive = false;
                }
                p.vel[0] *= f64::from(0.7f32);
                p.vel[2] *= f64::from(0.7f32);
            }
            alive && !water_at(world, p.pos)
        }
        Behaviour::Wake => {
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            let i = 60 - p.max_age;
            p.set_index(19 + i.rem_euclid(4));
            !counted_out(p)
        }
        Behaviour::Lava => {
            let dead = aged_out(p);
            p.vel[1] -= 0.03;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.999f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Shovel => {
            let dead = aged_out(p);
            p.set_index(fade_index(p));
            p.vel[1] -= 0.03;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.99f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Spark => {
            let dead = aged_out(p);
            if p.age > p.max_age / 2 {
                p.alpha = 1.0 - (p.age - p.max_age / 2) as f32 / p.max_age as f32;
            }
            p.set_index(160 + fade_index(p));
            p.vel[1] -= 0.004;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.91f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Burst { fade, .. } => {
            let dead = aged_out(p);
            let half = p.max_age / 2;
            if p.age > half {
                p.alpha = 1.0 - (p.age - half) as f32 / p.max_age as f32;
                if let Some(fade) = fade {
                    for (c, f) in p.colour.iter_mut().zip(fade) {
                        *c += (f - *c) * BURST_FADE_RATE;
                    }
                }
            }
            p.set_index(160 + fade_index(p));
            p.vel[1] -= 0.004;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.91f32));
            ground_friction(p);
            !dead
        }
        Behaviour::Portal { origin } => {
            let f = p.age as f32 / p.max_age as f32;
            let g = 1.0 - (-f + f * f * 2.0);
            p.pos = [
                origin[0] + p.vel[0] * f64::from(g),
                origin[1] + p.vel[1] * f64::from(g) + f64::from(1.0 - f),
                origin[2] + p.vel[2] * f64::from(g),
            ];
            !aged_out(p)
        }
        Behaviour::Enchant { origin } => {
            let f = 1.0 - p.age as f32 / p.max_age as f32;
            let h = 1.0 - f;
            let h = h * h;
            let h = h * h;
            p.pos = [
                origin[0] + p.vel[0] * f64::from(f),
                origin[1] + p.vel[1] * f64::from(f) - f64::from(h * 1.2),
                origin[2] + p.vel[2] * f64::from(f),
            ];
            !aged_out(p)
        }
        Behaviour::Bubble => {
            p.vel[1] += 0.002;
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.85f32));
            let alive = water_at(world, p.pos);
            !counted_out(p) && alive
        }
        Behaviour::Suspended => {
            move_by(p, world, boxes);
            let alive = water_at(world, p.pos);
            !counted_out(p) && alive
        }
        Behaviour::Drip { lava, hang } => {
            if lava {
                p.colour = [
                    1.0,
                    16.0 / (40 - hang + 16) as f32,
                    4.0 / (40 - hang + 8) as f32,
                ];
            } else {
                p.colour = [0.2, 0.3, 1.0];
            }
            p.vel[1] -= f64::from(p.gravity);
            p.behaviour = Behaviour::Drip {
                lava,
                hang: hang - 1,
            };
            if hang > 0 {
                p.vel = [p.vel[0] * 0.02, p.vel[1] * 0.02, p.vel[2] * 0.02];
                p.set_index(113);
            } else {
                p.set_index(112);
            }
            move_by(p, world, boxes);
            scale_velocity(p, f64::from(0.98f32));
            let alive = !counted_out(p);
            if p.on_ground {
                if !lava {
                    return false;
                }
                p.set_index(114);
                p.vel[0] *= f64::from(0.7f32);
                p.vel[2] *= f64::from(0.7f32);
            }
            alive && !below_liquid_surface(world, p.pos)
        }
        Behaviour::Frames { first, frames } => {
            let dead = aged_out(p);
            let step = p.age * (frames - 1) / p.max_age.max(1);
            p.set_index(first + step.clamp(0, frames - 1));
            !dead
        }
        Behaviour::Fixed { frame, frames } => {
            let frame = frame + 1;
            p.behaviour = Behaviour::Fixed { frame, frames };
            frame < frames
        }
    }
}
