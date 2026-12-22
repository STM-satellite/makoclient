//! The particles the 1.21.11 server asks for with the Level Particles packet,
//! and the hit effects the client makes itself (critical hit, enchanted hit,
//! sweep attack, damage indicator). They run on the shared particle system of
//! `mako-particles`; the sprites come from a sheet built from the player's own
//! 1.21.11 particle textures.

use mako_particles::firework;
use mako_particles::spawn::{
    BLOCK_DUST, BUBBLE, CLOUD, CRIT, CRIT_MAGIC, DROPLET, EXPLOSION_NORMAL, FLAME, HEART, SMOKE,
    SMOKE_LARGE,
};
use mako_particles::{Anim, Behaviour, Particle, ParticleSystem, Rng, Setting, Sprite, make};
use mako_protocol::v774::metadata::ParticleData;
use mako_protocol::v774::play::clientbound::{Explosion, LevelParticles};
use mako_protocol::v774::slot::FireworkExplosion;
use mako_render::ParticleBatch;
use mako_world::World;

use crate::v774_level_events::Dust;
use crate::v774_more_particles::{self as more, ItemTexture, More};
use crate::v774_particles::Texture;

const ID_BLOCK: i32 = 1;
const ID_BUBBLE: i32 = 3;
const ID_SPLASH: i32 = 68;
const ID_CLOUD: i32 = 4;
const ID_CRIT: i32 = 6;
const ID_DAMAGE_INDICATOR: i32 = 7;
const ID_ENCHANTED_HIT: i32 = 18;
const ID_EXPLOSION_EMITTER: i32 = 22;
const ID_GUST: i32 = 24;
const ID_GUST_EMITTER_LARGE: i32 = 26;
const ID_GUST_EMITTER_SMALL: i32 = 27;
const ID_EXPLOSION: i32 = 23;
const ID_FLAME: i32 = 32;
const ID_HEART: i32 = 45;
const ID_LARGE_SMOKE: i32 = 53;
const ID_POOF: i32 = 57;
const ID_SMOKE: i32 = 60;
const ID_SWEEP_ATTACK: i32 = 65;
const ID_BLOCK_CRUMBLE: i32 = 113;

const GENERIC_CELL: usize = 0;
const BUBBLE_CELL: usize = 32;
const FLAME_CELL: usize = 48;
const CRIT_CELL: usize = 65;
const ENCHANTED_HIT_CELL: usize = 66;
const HEART_CELL: usize = 80;
const SWEEP_CELL: usize = 128;
const DAMAGE_CELL: usize = 144;
const EXPLOSION_CELL: usize = 160;
const SWEEP_FRAMES: i32 = 8;
const EXPLOSION_FRAMES: i32 = 16;
const SWEEP_LIFETIME: i32 = 4;
const DAMAGE_LIFETIME: i32 = 20;
/// The four rain splash frames; the shared particle system picks one of the
/// cells 19 to 22 for a droplet.
const SPLASH_CELL: usize = 19;
const SPLASH_FRAMES: usize = 4;
/// A rain splash lives this long at most: it hops and is gone before it can
/// fall through the ground it came from (this system has no blocks).
const SPLASH_LIFETIME: i32 = 6;

const NEAR_SQUARED: f64 = 32.0 * 32.0;
/// The particle types that are shown at any distance and whatever the Particles option says
/// (block marker, damage indicator, elder guardian, explosions, gusts, sonic boom, sculk charge
/// and pop, vibration, campfire smoke, poof, spit, squid inks, sweep, glow, waxing, scraping,
/// electric spark, trial spawner detection, vault connection, ominous spawning).
const FORCED: [i32; 28] = [
    2, 7, 17, 22, 23, 24, 26, 27, 28, 38, 39, 48, 57, 63, 64, 65, 75, 76, 97, 98, 99, 100, 101,
    102, 106, 107, 108, 110,
];
const MAX_PER_PACKET: i32 = 1000;
const MAX_DEBRIS: i32 = 512;
const MAX_STARS: usize = 64;
const ID_FLASH: i32 = 42;
const MAX_DEBRIS_RADIUS: f64 = 64.0;
const MAX_EMITTERS: usize = 64;
/// How much of the player's motion a sprint piece takes (fitted to the real client).
const SPRINT_PUSH: f64 = 0.0711;
/// The real client's burst runs three rounds of sixteen tries: two on its first tick and one on
/// the next (recorded: 14 then 7 crit particles, `1.21.11-particles/05_crit_jump`).
const TRACKING_TICKS: i32 = 2;
const TRACKING_ROUNDS: usize = 3;
const TRACKING_TRIES: usize = 16;
/// The totem burst runs 29 ticks, 30 rounds (recorded: 240 particles in ticks 11 to 39, 17 on the first).
const TOTEM_TICKS: i32 = 29;
const SWIRL_ONE_IN: u32 = 4;
/// One tick in this many a flying spectral arrow leaves a ring (fitted from a real frame series).
const ARROW_RING_ONE_IN: u32 = 3;
/// A ring's start velocity upward and its least life in ticks (first fit, from the same series).
const ARROW_RING_RISE: [f64; 3] = [0.0, 0.05, 0.0];
const ARROW_RING_LIFE: i32 = 18;
const ITEM_BURST_PIECES: usize = 8;
const ID_SHRIEK: i32 = 103;
const SHRIEK_EVERY: i32 = 5;
const SPLASH_POTION_SPELLS: usize = 100;
const EXPLOSION_EMITTER_TICKS: i32 = 8;
const EXPLOSION_EMITTER_CHILDREN: usize = 6;
const EXPLOSION_EMITTER_SPREAD: f64 = 4.0;

/// The cells of the particle sheet and the 1.21.11 textures that fill them.
/// The first 128 cells keep the layout the shared particle system expects.
/// How many rows of 16 cells the particle sheet has (the 1.8.9 sheet has 16).
pub const SHEET_ROWS: i32 = 32;

pub fn sheet_cells() -> Vec<(usize, String)> {
    let mut cells = Vec::new();
    for frame in 0..8 {
        cells.push((GENERIC_CELL + frame, format!("generic_{frame}")));
        cells.push((SWEEP_CELL + frame, format!("sweep_{frame}")));
    }
    for frame in 0..EXPLOSION_FRAMES as usize {
        cells.push((EXPLOSION_CELL + frame, format!("explosion_{frame}")));
    }
    for frame in 0..SPLASH_FRAMES {
        cells.push((SPLASH_CELL + frame, format!("splash_{frame}")));
    }
    for (cell, name) in [
        (BUBBLE_CELL, "bubble"),
        (FLAME_CELL, "flame"),
        (CRIT_CELL, "critical_hit"),
        (ENCHANTED_HIT_CELL, "critical_hit"),
        (HEART_CELL, "heart"),
        (DAMAGE_CELL, "damage"),
    ] {
        cells.push((cell, name.to_string()));
    }
    cells.extend(more::sheet_cells());
    cells
}

/// The block marker lives this many ticks.
const MARKER_LIFETIME: i32 = 80;
const ID_BLOCK_MARKER: i32 = 2;
const ID_DUST_PILLAR: i32 = 109;

/// A vector given in the look's frame (x to the right, y up, z ahead) turned to the world: pitched
/// by `pitch` degrees (positive looks down), then yawed by `yaw`.
fn look_frame(v: [f64; 3], yaw: f32, pitch: f32) -> [f64; 3] {
    let (sp, cp) = (-f64::from(pitch).to_radians()).sin_cos();
    let (sy, cy) = (-f64::from(yaw).to_radians()).sin_cos();
    let (y, z) = (v[1] * cp + v[2] * sp, v[2] * cp - v[1] * sp);
    [v[0] * cy + z * sy, y, z * cy - v[0] * sy]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The types of `v774_more_particles`.
    More(More),
    Plain(i32),
    Block,
    /// A block crumbling (the Block Crumble particle): block pieces that live 1 to 10 ticks and
    /// start at rest.
    Crumble,
    /// The dust pillar: block pieces thrown up and down for 20 to 39 ticks (measured).
    Pillar,
    /// The block marker: the block's whole texture, still, for 80 ticks.
    Marker,
    Sweep,
    Explosion,
    ExplosionEmitter,
    Gusts(bool),
    Damage,
}

/// The effect for a 1.21.11 particle type id, `None` for the types the client
/// does not draw yet.
fn kind(id: i32) -> Option<Kind> {
    Some(match id {
        ID_CRIT => Kind::Plain(CRIT),
        ID_ENCHANTED_HIT => Kind::Plain(CRIT_MAGIC),
        ID_DAMAGE_INDICATOR => Kind::Damage,
        ID_SWEEP_ATTACK => Kind::Sweep,
        ID_EXPLOSION => Kind::Explosion,
        ID_EXPLOSION_EMITTER => Kind::ExplosionEmitter,
        ID_GUST_EMITTER_LARGE => Kind::Gusts(true),
        ID_GUST_EMITTER_SMALL => Kind::Gusts(false),
        ID_SMOKE => Kind::Plain(SMOKE),
        ID_LARGE_SMOKE => Kind::Plain(SMOKE_LARGE),
        ID_POOF => Kind::Plain(EXPLOSION_NORMAL),
        ID_CLOUD => Kind::Plain(CLOUD),
        ID_FLAME => Kind::Plain(FLAME),
        ID_HEART => Kind::Plain(HEART),
        ID_BUBBLE => Kind::Plain(BUBBLE),
        ID_BLOCK => Kind::Block,
        ID_BLOCK_CRUMBLE => Kind::Crumble,
        ID_BLOCK_MARKER => Kind::Marker,
        ID_DUST_PILLAR => Kind::Pillar,
        _ => Kind::More(more::kind(id)?),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EmitterKind {
    Tracking {
        base: [f64; 3],
        width: f64,
        height: f64,
        magic: bool,
    },
    Explosion {
        pos: [f64; 3],
    },
    /// A wind burst's gusts: the large emitter throws three a tick for eight ticks, the small one
    /// three on its first and fourth.
    Gusts {
        pos: [f64; 3],
        large: bool,
    },
    Shriek {
        pos: [f64; 3],
    },
    /// The totem of undying burst around an entity: the crit burst's tries with totem particles,
    /// for 29 ticks.
    Totem {
        base: [f64; 3],
        width: f64,
        height: f64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Emitter {
    kind: EmitterKind,
    age: i32,
}

pub struct Effects {
    system: ParticleSystem,
    world: World,
    emitters: Vec<Emitter>,
    /// How many particles blocks asked for through `spawn_id` (for the emitter tests).
    block_spawns: u64,
    /// Firework stars still to go off: ticks left, place, shape.
    stars: Vec<(u32, [f64; 3], firework::Explosion)>,
    /// Explosion debris made since the last tick.
    debris: i32,
    /// The camera, for the 32 block limit of particles the client makes itself.
    viewer: Option<[f64; 3]>,
    requests: Vec<mako_particles::SpawnRequest>,
}

fn frames(pos: [f64; 3], first: usize, count: i32, max_age: i32) -> Particle {
    let mut particle = Particle::new(
        pos,
        [0.0; 3],
        Behaviour::Frames {
            first: first as i32,
            frames: count,
        },
    );
    particle.collides = false;
    particle.full_bright = true;
    particle.max_age = max_age;
    particle.set_index(first as i32);
    particle
}

impl Effects {
    pub fn new(seed: u64) -> Self {
        Self {
            system: {
                let mut system = ParticleSystem::new(seed);
                system.sheet_rows = SHEET_ROWS;
                system.spark_cell = Some(more::SPARK_CELL as i32);
                system.sparks_always = true;
                system
            },
            world: World::new(),
            emitters: Vec::new(),
            requests: Vec::with_capacity(64),
            block_spawns: 0,
            viewer: None,
            debris: 0,
            stars: Vec::new(),
        }
    }

    pub fn clear(&mut self) {
        self.system.clear();
        self.emitters.clear();
        self.stars.clear();
    }

    pub fn set_setting(&mut self, setting: Setting) {
        self.system.setting = setting;
    }

    pub fn set_viewer(&mut self, eye: [f64; 3]) {
        self.viewer = Some(eye);
    }

    /// Whether one particle of type `id` at `at` is made. Forced types (`long` or the forced
    /// list) always are. The rest need to be within 32 blocks of the camera and pass the
    /// Particles option: Decreased keeps two in three; Minimal keeps none, except one in fifteen
    /// of those sent as always visible.
    fn admit(&mut self, id: i32, at: [f64; 3], long: bool, always: bool) -> bool {
        if long || FORCED.contains(&id) {
            return true;
        }
        let far = self.viewer.is_some_and(|eye| {
            let distance: f64 = [0, 1, 2].map(|i| (eye[i] - at[i]).powi(2)).iter().sum();
            distance > NEAR_SQUARED
        });
        if far {
            return false;
        }
        if always && self.system.setting == Setting::Minimal {
            return self.system.rng.below(10) == 0 && self.system.rng.below(3) != 0;
        }
        self.system.allowed()
    }

    fn spawn(&mut self, kind: Kind, pos: [f64; 3], vel: [f64; 3], sprite: Option<Sprite>) {
        self.spawn_with(kind, pos, vel, sprite, &ParticleData::None, None);
    }

    fn spawn_with(
        &mut self,
        kind: Kind,
        pos: [f64; 3],
        vel: [f64; 3],
        sprite: Option<Sprite>,
        data: &ParticleData,
        item: Option<&ItemTexture>,
    ) {
        let rng = &mut self.system.rng;
        let particle = match kind {
            Kind::More(kind) => more::make(kind, pos, vel, data, item, rng).map(|mut p| {
                // Falling dust takes the colour the game found for its block.
                if let (More::FallingDust, Some(Sprite::Block { tint, .. })) = (kind, sprite) {
                    p.colour = tint;
                }
                p
            }),
            Kind::Plain(id) => make(id, pos, vel, None, rng).map(|p| modern(id, p, vel, rng)),
            Kind::Block => {
                make(BLOCK_DUST, pos, vel, sprite, rng).map(|p| modern(BLOCK_DUST, p, vel, rng))
            }
            Kind::Crumble => make(BLOCK_DUST, pos, vel, sprite, rng).map(|mut particle| {
                // Measured on the real client: life 1 to 10 ticks, no start speed.
                particle.vel = vel;
                particle.max_age = 1 + rng.below(10) as i32;
                particle
            }),
            Kind::Pillar => make(BLOCK_DUST, pos, [0.0; 3], sprite, rng).map(|mut particle| {
                // Measured: sideways +-0.1, up and down +-1.1, life 20 to 39.
                particle.vel = [
                    vel[0] + rng.signed() * 0.1,
                    vel[1] + rng.signed() * 1.1,
                    vel[2] + rng.signed() * 0.1,
                ];
                particle.max_age = 20 + rng.below(20) as i32;
                particle
            }),
            Kind::Marker => match sprite {
                Some(sprite @ Sprite::Block { .. }) => {
                    let mut particle = Particle::new(
                        pos,
                        [0.0; 3],
                        Behaviour::Std121 {
                            friction: 0.98,
                            anim: Anim::None,
                            fade: false,
                        },
                    );
                    particle.gravity = 0.0;
                    particle.collides = false;
                    particle.full_bright = true;
                    particle.max_age = MARKER_LIFETIME;
                    particle.scale = 1.0 + rng.unit() as f32;
                    particle.sprite = sprite;
                    Some(particle)
                }
                _ => None,
            },
            Kind::Sweep => Some(sweep(pos, vel[0], rng)),
            Kind::Explosion => Some(explosion(pos, vel[0], rng)),
            Kind::Damage => {
                make(CRIT, pos, [vel[0], vel[1] + 1.0, vel[2]], None, rng).map(|particle| {
                    let mut particle = modern(CRIT, particle, vel, rng);
                    particle.max_age = DAMAGE_LIFETIME;
                    particle.set_index(DAMAGE_CELL as i32);
                    particle
                })
            }
            Kind::ExplosionEmitter | Kind::Gusts(_) => None,
        };
        if let Some(particle) = particle {
            self.system.push(particle);
        }
    }

    /// Handles a Level Particles packet. `block` gives the particle texture
    /// of a block state id. `eye` is the camera position.
    pub fn on_packet(
        &mut self,
        packet: &LevelParticles,
        eye: [f64; 3],
        block: impl Fn(i32) -> Option<Texture>,
    ) {
        self.on_packet_with_item(packet, eye, block, None);
    }

    /// The live particles, for tests and statistics.
    pub fn particles(&self) -> &[Particle] {
        self.system.particles()
    }

    /// Like `on_packet`, with the texture of the item an Item particle carries.
    pub fn on_packet_with_item(
        &mut self,
        packet: &LevelParticles,
        eye: [f64; 3],
        block: impl Fn(i32) -> Option<Texture>,
        item: Option<ItemTexture>,
    ) {
        let Some(kind) = kind(packet.particle.id) else {
            return;
        };
        let at = packet.position;
        let id = packet.particle.id;
        let (long, always) = (packet.long_distance, packet.always_show);
        self.viewer = Some(eye);
        let sprite = match (&packet.particle.data, kind) {
            (
                ParticleData::BlockState(state),
                Kind::Block | Kind::Crumble | Kind::Pillar | Kind::Marker,
            ) => {
                let texture = block(*state);
                match texture {
                    Some(texture) => Some(Sprite::Block {
                        rect: texture.rect,
                        tint: texture.tint,
                    }),
                    None => return,
                }
            }
            (_, Kind::Block | Kind::Crumble | Kind::Pillar | Kind::Marker) => return,
            (ParticleData::BlockState(state), Kind::More(More::FallingDust)) => {
                match block(*state) {
                    Some(texture) => Some(Sprite::Block {
                        rect: texture.rect,
                        tint: texture.tint,
                    }),
                    None => return,
                }
            }
            (_, Kind::More(More::FallingDust)) => return,
            (_, Kind::More(More::Item | More::ItemFixed)) if item.is_none() => return,
            _ => None,
        };
        // The count is a plain Int. Zero means one particle that uses the
        // offset as its velocity; a negative count gets the same treatment
        // instead of nothing, and a huge one is capped below.
        if packet.count <= 0 {
            let vel = [0, 1, 2].map(|axis| f64::from(packet.offset[axis] * packet.speed));
            if self.admit(id, at, long, always) {
                self.spawn_packet(kind, at, vel, sprite, &packet.particle.data, item.as_ref());
            }
            return;
        }
        let speed = f64::from(packet.speed);
        let count = packet.count.min(MAX_PER_PACKET) as usize;
        for _ in 0..count {
            let rng = &mut self.system.rng;
            let pos =
                [0, 1, 2].map(|axis| at[axis] + rng.gaussian() * f64::from(packet.offset[axis]));
            let vel = [
                rng.gaussian() * speed,
                rng.gaussian() * speed,
                rng.gaussian() * speed,
            ];
            if self.admit(id, pos, long, always) {
                self.spawn_packet(kind, pos, vel, sprite, &packet.particle.data, item.as_ref());
            }
        }
    }

    fn spawn_packet(
        &mut self,
        kind: Kind,
        pos: [f64; 3],
        vel: [f64; 3],
        sprite: Option<Sprite>,
        data: &ParticleData,
        item: Option<&ItemTexture>,
    ) {
        if kind == Kind::ExplosionEmitter {
            self.add_emitter(EmitterKind::Explosion { pos });
        } else if let Kind::Gusts(large) = kind {
            self.add_emitter(EmitterKind::Gusts { pos, large });
        } else {
            self.spawn_with(kind, pos, vel, sprite, data, item);
        }
    }

    /// The crumbs of a meal the local player eats: `count` item pieces born in front of the face,
    /// 0.6 ahead and 0.3 to 0.9 below the eye and within 0.15 to each side, thrown up (local
    /// `+-0.05`, `0.1..0.2`, then 0.05 more up) in the look's frame (positions, speeds and the 5
    /// and 16 piece bursts measured on the real client: `1.21.11-use-particles`, Oracle run
    /// 50546871048).
    pub fn eat_crumbs(
        &mut self,
        eye: [f64; 3],
        yaw: f32,
        pitch: f32,
        count: usize,
        item: ItemTexture,
    ) {
        for _ in 0..count {
            if !self.system.allowed() {
                continue;
            }
            let rng = &mut self.system.rng;
            let side = (rng.unit() - 0.5) * 0.3;
            let down = -rng.unit() * 0.6 - 0.3;
            let vx = (rng.unit() - 0.5) * 0.1;
            let vy = rng.unit() * 0.1 + 0.1;
            let local = look_frame([side, down, 0.6], yaw, pitch);
            let vel = look_frame([vx, vy, 0.0], yaw, pitch);
            let pos = [eye[0] + local[0], eye[1] + local[1], eye[2] + local[2]];
            self.spawn_with(
                Kind::More(More::Item),
                pos,
                [vel[0], vel[1] + 0.05, vel[2]],
                None,
                &ParticleData::None,
                Some(&item),
            );
        }
    }

    /// The block pieces a sprinting player kicks up: one a tick, at a random spot under the feet
    /// (`width` wide, 0.1 above the ground), thrown up and back from the player's `motion`
    /// (numbers fitted to the real client's recorded sprint, scenario `12_sprint`).
    pub fn sprint(&mut self, feet: [f64; 3], motion: [f64; 3], width: f64, texture: Texture) {
        if !self.system.allowed() {
            return;
        }
        let rng = &mut self.system.rng;
        let pos = [
            feet[0] + (rng.unit() - 0.5) * width,
            feet[1] + 0.1,
            feet[2] + (rng.unit() - 0.5) * width,
        ];
        let sprite = Sprite::Block {
            rect: texture.rect,
            tint: texture.tint,
        };
        if let Some(mut particle) = make(BLOCK_DUST, pos, [0.0; 3], Some(sprite), rng) {
            particle.vel = [
                rng.signed() * 0.032 + SPRINT_PUSH * -4.0 * motion[0],
                0.1 + rng.signed() * 0.05 + SPRINT_PUSH * 1.5,
                rng.signed() * 0.032 + SPRINT_PUSH * -4.0 * motion[2],
            ];
            self.system.push(particle);
        }
    }

    pub fn block_spawns(&self) -> u64 {
        self.block_spawns
    }

    /// True with chance `p`, for the block emitters.
    pub fn roll(&mut self, p: f64) -> bool {
        self.system.rng.unit() < p
    }

    pub fn unit(&mut self) -> f64 {
        self.system.rng.unit()
    }

    pub fn signed(&mut self) -> f64 {
        self.system.rng.signed()
    }

    /// One particle of registry type `id` at `pos` with the velocity `vel` (a block made it).
    pub fn spawn_id(&mut self, id: i32, pos: [f64; 3], vel: [f64; 3]) {
        self.spawn_id_with(id, pos, vel, &ParticleData::None);
    }

    /// Like `spawn_id`, with the particle's own data (the colour of a tinted leaf).
    pub fn spawn_id_with(&mut self, id: i32, pos: [f64; 3], vel: [f64; 3], data: &ParticleData) {
        self.spawn_from_client(id, pos, vel, data, false);
    }

    /// An entity effect swirl of `colour` (0xRRGGBB).
    pub fn entity_effect(&mut self, id: i32, pos: [f64; 3], colour: i32) {
        let data = ParticleData::Color(colour | 0xFF00_0000u32 as i32);
        self.spawn_id_with(id, pos, [0.0; 3], &data);
    }

    /// Like `spawn_id` for what the game marks as always visible (bubble columns).
    pub fn spawn_id_always(&mut self, id: i32, pos: [f64; 3], vel: [f64; 3]) {
        self.spawn_from_client(id, pos, vel, &ParticleData::None, true);
    }

    /// The dust trickling out under a block that has nothing to hold it.
    pub fn falling_dust(&mut self, pos: [f64; 3], colour: [f32; 3]) {
        if !self.admit(more::ID_FALLING_DUST, pos, false, false) {
            return;
        }
        self.block_spawns += 1;
        let sprite = Sprite::Block {
            rect: [0.0; 4],
            tint: colour,
        };
        self.spawn_with(
            Kind::More(More::FallingDust),
            pos,
            [0.0; 3],
            Some(sprite),
            &ParticleData::None,
            None,
        );
    }

    fn spawn_from_client(
        &mut self,
        id: i32,
        pos: [f64; 3],
        vel: [f64; 3],
        data: &ParticleData,
        always: bool,
    ) {
        if !self.admit(id, pos, false, always) {
            return;
        }
        self.block_spawns += 1;
        if let Some(kind) = kind(id) {
            self.spawn_packet(kind, pos, vel, None, data, None);
        }
    }

    /// A player splashing into water: `1 + floor(20 * width)` bubbles and as many splash drops
    /// at the surface (the block row above the feet), each within `width` of the middle on x and
    /// z. The bubbles take the player's `motion` (they fall at a fifth of its speed), the drops
    /// start still and fly up by themselves (counts, spread and speeds from the recorded landing,
    /// `1.21.11-particles-world/24_water_land`: 13 and 13 for a 0.6 wide player at -1.08).
    pub fn water_entry(&mut self, feet: [f64; 3], width: f64, motion: [f64; 3]) {
        let count = 1 + (width * 20.0) as usize;
        let surface = feet[1].floor() + 1.0;
        for id in [ID_BUBBLE, ID_SPLASH] {
            let Some(kind) = kind(id) else {
                continue;
            };
            for _ in 0..count {
                if !self.system.allowed() {
                    continue;
                }
                let rng = &mut self.system.rng;
                let pos = [
                    feet[0] + rng.signed() * width,
                    surface,
                    feet[2] + rng.signed() * width,
                ];
                let vel = if id == ID_BUBBLE { motion } else { [0.0; 3] };
                self.spawn_with(kind, pos, vel, None, &ParticleData::None, None);
            }
        }
    }

    /// The note a note block plays (0 to 24) rising above it at `block`.
    pub fn note_block(&mut self, block: [i32; 3], note: u8) {
        if !self.system.allowed() {
            return;
        }
        let at = [
            f64::from(block[0]) + 0.5,
            f64::from(block[1]) + 1.2,
            f64::from(block[2]) + 0.5,
        ];
        self.spawn_with(
            Kind::More(More::Note),
            at,
            [f64::from(note) / 24.0, 0.0, 0.0],
            None,
            &ParticleData::None,
            None,
        );
    }

    /// One particle of a level event. Particles allowed by the setting only.
    pub fn level_particle(&mut self, dust: Dust, pos: [f64; 3], velocity: [f64; 3]) {
        let (id, kind) = match dust {
            Dust::Smoke => (ID_SMOKE, Kind::Plain(SMOKE)),
            Dust::LargeSmoke => (ID_LARGE_SMOKE, Kind::Plain(SMOKE_LARGE)),
            Dust::Flame => (ID_FLAME, Kind::Plain(FLAME)),
            Dust::Poof => (ID_POOF, Kind::Plain(EXPLOSION_NORMAL)),
            Dust::Cloud => (ID_CLOUD, Kind::Plain(CLOUD)),
            Dust::Explosion => (ID_EXPLOSION, Kind::Explosion),
            Dust::ExplosionEmitter => (ID_EXPLOSION_EMITTER, Kind::ExplosionEmitter),
        };
        debug_assert_eq!(Some(kind), self::kind(id));
        if self.admit(id, pos, false, false) {
            self.spawn_packet(kind, pos, velocity, None, &ParticleData::None, None);
        }
    }

    /// The eight pieces a thrown item breaks into at `at` (splash potions and eyes of ender).
    pub fn item_burst(&mut self, at: [f64; 3], item: &ItemTexture) {
        for _ in 0..ITEM_BURST_PIECES {
            let rng = &mut self.system.rng;
            // Recorded: sideways speeds spread like a gaussian of 0.16, upward 0.0 to 0.2.
            let vel = [
                rng.gaussian() * 0.16,
                rng.unit() * 0.2,
                rng.gaussian() * 0.16,
            ];
            if let Some(mut piece) = more::make(
                More::ItemFixed,
                at,
                [0.0; 3],
                &ParticleData::None,
                Some(item),
                rng,
            ) {
                piece.vel = vel;
                self.system.push(piece);
            }
        }
    }

    /// One block piece thrown with exactly `vel`, living 20 to 39 ticks (the dust a smash attack
    /// throws up, measured on level event 2013).
    pub fn thrown_piece(&mut self, pos: [f64; 3], vel: [f64; 3], texture: Texture) {
        if !self.system.allowed() {
            return;
        }
        let sprite = Sprite::Block {
            rect: texture.rect,
            tint: texture.tint,
        };
        let rng = &mut self.system.rng;
        if let Some(mut piece) = make(BLOCK_DUST, pos, [0.0; 3], Some(sprite), rng) {
            piece.vel = vel;
            piece.max_age = 20 + rng.below(20) as i32;
            self.system.push(piece);
        }
    }

    /// The ten shriek rings a sculk shrieker sends up from `pos`, one every five ticks.
    pub fn shriek(&mut self, pos: [f64; 3]) {
        self.add_emitter(EmitterKind::Shriek { pos });
    }

    pub fn gaussian(&mut self) -> f64 {
        self.system.rng.gaussian()
    }

    /// A firework rocket going off at `at`: its stars one every two ticks, or a puff of two to
    /// four poofs without any.
    pub fn firework(&mut self, at: [f64; 3], stars: &[FireworkExplosion]) {
        if stars.is_empty() {
            for _ in 0..2 + (self.unit() * 3.0) as usize {
                let velocity = [self.gaussian() * 0.05, 0.005, self.gaussian() * 0.05];
                self.spawn_id(ID_POOF, at, velocity);
            }
            return;
        }
        let colours = |list: &[i32]| list.iter().map(|c| (*c as u32) & 0x00FF_FFFF).collect();
        for (i, star) in stars.iter().enumerate().take(MAX_STARS) {
            if self.stars.len() >= MAX_STARS {
                break;
            }
            let shape = match star.shape {
                1 => firework::Shape::LargeBall,
                2 => firework::Shape::Star,
                3 => firework::Shape::Creeper,
                4 => firework::Shape::Burst,
                _ => firework::Shape::SmallBall,
            };
            self.stars.push((
                2 * i as u32,
                at,
                firework::Explosion {
                    shape,
                    flicker: star.has_twinkle,
                    trail: star.has_trail,
                    colours: colours(&star.colors),
                    fades: colours(&star.fade_colors),
                },
            ));
        }
    }

    /// The spark a flying rocket leaves each tick.
    pub fn rocket_trail(&mut self, at: [f64; 3], motion: [f64; 3]) {
        firework::rocket_trail(&mut self.system, at, motion);
    }

    fn tick_stars(&mut self) {
        let mut i = 0;
        while i < self.stars.len() {
            if self.stars[i].0 > 0 {
                self.stars[i].0 -= 1;
                i += 1;
                continue;
            }
            let (_, at, star) = self.stars.remove(i);
            let first = star.colours.first().copied().unwrap_or(0);
            firework::burst(&mut self.system, at, std::slice::from_ref(&star));
            let data = ParticleData::Color(first as i32);
            self.spawn_id_with(ID_FLASH, at, [0.0; 3], &data);
        }
    }

    /// What an Explosion packet shows: one of its particle at the middle and, with all particles
    /// on, up to 512 pieces a tick of its block particle list inside the radius, thrown outward.
    /// `air` tells whether a point is in an air block.
    pub fn explosion_packet(&mut self, packet: &Explosion, air: impl Fn([f64; 3]) -> bool) {
        let center = packet.center;
        if !center.iter().all(|v| v.is_finite()) {
            return;
        }
        let id = packet.particle.id;
        if let Some(kind) = kind(id)
            && self.admit(id, center, false, false)
        {
            self.spawn_packet(
                kind,
                center,
                [1.0, 0.0, 0.0],
                None,
                &packet.particle.data,
                None,
            );
        }
        let radius = f64::from(packet.radius);
        let total: i64 = packet
            .block_particles
            .iter()
            .map(|entry| i64::from(entry.weight.max(0)))
            .sum();
        if self.system.setting != Setting::All || total == 0 || !radius.is_finite() || radius <= 0.0
        {
            return;
        }
        let radius = radius.min(MAX_DEBRIS_RADIUS);
        let count = packet.block_count.clamp(0, MAX_DEBRIS - self.debris);
        self.debris += count;
        for _ in 0..count {
            let rng = &mut self.system.rng;
            let d = [rng.signed(), rng.signed(), rng.signed()];
            let length = d.iter().map(|v| v * v).sum::<f64>().sqrt();
            if length <= 0.0 {
                continue;
            }
            let dir = d.map(|v| v / length);
            let far = rng.unit().cbrt() * radius;
            let point = [0, 1, 2].map(|i| center[i] + dir[i] * far);
            if !air(point) {
                continue;
            }
            let mut pick = (rng.unit() * total as f64) as i64;
            let Some(entry) = packet.block_particles.iter().find(|entry| {
                pick -= i64::from(entry.weight.max(0));
                pick < 0
            }) else {
                continue;
            };
            let speed = (rng.unit() * rng.unit() * 0.5 / (far / radius + 0.1) + 0.3)
                * f64::from(entry.speed);
            let pos = [0, 1, 2].map(|i| center[i] + dir[i] * far * f64::from(entry.scaling));
            let vel = dir.map(|v| v * speed);
            let id = entry.particle.id;
            if let Some(kind) = kind(id)
                && self.admit(id, pos, false, false)
            {
                self.spawn_packet(kind, pos, vel, None, &entry.particle.data, None);
            }
        }
    }

    /// A raindrop splashing on the ground at `at`.
    pub fn rain_drop(&mut self, at: [f64; 3]) {
        if !self.system.allowed() {
            return;
        }
        if let Some(mut particle) = make(DROPLET, at, [0.0; 3], None, &mut self.system.rng) {
            particle.max_age = particle.max_age.min(SPLASH_LIFETIME);
            self.system.push(particle);
        }
    }

    fn add_emitter(&mut self, kind: EmitterKind) {
        if self.emitters.len() < MAX_EMITTERS {
            self.emitters.push(Emitter { kind, age: 0 });
        }
    }

    /// The burst of critical hit (or, with `magic`, enchanted hit) particles
    /// around a struck entity: three rounds of up to sixteen tries (two on the first tick) inside
    /// its box, like the server's Animate packet with action 4 or 5 makes.
    /// `feet` is the entity position, `width` and `height` its box.
    pub fn crit_burst(&mut self, feet: [f64; 3], width: f64, height: f64, magic: bool) {
        self.add_emitter(EmitterKind::Tracking {
            base: feet,
            width,
            height,
            magic,
        });
    }

    /// The totem of undying burst (Entity Event 35) around an entity at `feet` with a box of
    /// `width` x `height`.
    pub fn totem_burst(&mut self, feet: [f64; 3], width: f64, height: f64) {
        self.add_emitter(EmitterKind::Totem {
            base: feet,
            width,
            height,
        });
    }

    /// The burst of a splash potion breaking (Level Event 2002, or 2007 with `instant`) in the
    /// block at `block`, with the potion's `colour`: eight pieces of the potion item at the
    /// block's feet and a hundred effect particles inside 0.4 blocks of the block's middle, 0.3
    /// up. Their start speed and the colour shade (0.75 to 1.0) are fitted to the real client
    /// (`1.21.11-particles/14_splash_potion`: the sideways speed is about the distance from the
    /// middle, the upward speed 0.1 minus 0.73 of it).
    pub fn splash_potion(
        &mut self,
        block: [f64; 3],
        colour: i32,
        instant: bool,
        item: Option<ItemTexture>,
    ) {
        let middle = [block[0] + 0.5, block[1], block[2] + 0.5];
        if let Some(texture) = item {
            self.item_burst(middle, &texture);
        }
        let kind = if instant {
            More::InstantEffect
        } else {
            More::Effect
        };
        for _ in 0..SPLASH_POTION_SPELLS {
            if !self.system.allowed() {
                continue;
            }
            let rng = &mut self.system.rng;
            let (reach, angle, push) = (
                0.4 * rng.unit(),
                std::f64::consts::TAU * rng.unit(),
                std::f64::consts::TAU * rng.unit(),
            );
            let pos = [
                middle[0] + angle.cos() * reach,
                middle[1] + 0.3,
                middle[2] + angle.sin() * reach,
            ];
            // The sideways speed is the distance from the middle plus a gaussian of 0.07.
            let sideways = (reach * 0.97 + rng.gaussian() * 0.07).max(0.0);
            let vel = [
                push.cos() * sideways,
                0.1 - 0.73 * reach + rng.signed() * 0.03,
                push.sin() * sideways,
            ];
            let shade = (0.75 + 0.25 * rng.unit()) as f32;
            let data = ParticleData::Spell {
                color: colour,
                power: 1.0,
            };
            if let Some(mut particle) = more::make(kind, pos, [0.0; 3], &data, None, rng) {
                particle.vel = vel;
                particle.colour = particle.colour.map(|c| c * shade);
                self.system.push(particle);
            }
        }
    }

    /// One tick of the potion swirl around an entity with active effects: a quarter of the ticks
    /// one effect particle, in the colour of one of the visible effects (picked at random, not
    /// blended), at a random point of the entity's box. Recorded on a player with speed and
    /// strength: 95 particles in 414 ticks (0.23 a tick), colours exactly the effects' own.
    pub fn entity_effect_swirl(
        &mut self,
        feet: [f64; 3],
        width: f64,
        height: f64,
        colours: &[i32],
    ) {
        if colours.is_empty() || !self.system.allowed() {
            return;
        }
        let rng = &mut self.system.rng;
        if rng.below(SWIRL_ONE_IN) != 0 {
            return;
        }
        let colour = colours[rng.below(colours.len() as u32) as usize];
        let pos = [
            feet[0] + (rng.unit() - 0.5) * width,
            feet[1] + rng.unit() * height,
            feet[2] + (rng.unit() - 0.5) * width,
        ];
        let data = ParticleData::Spell {
            color: colour,
            power: 1.0,
        };
        if let Some(particle) = more::make(More::Effect, pos, [0.0; 3], &data, None, rng) {
            self.system.push(particle);
        }
    }

    /// A critical arrow's four crit particles of one tick: from `from` a quarter of its `motion`
    /// apart, thrown back against it and a little up.
    pub fn arrow_crit_trail(&mut self, from: [f64; 3], motion: [f64; 3]) {
        for i in 0..4 {
            let f = f64::from(i) / 4.0;
            self.spawn_id(
                ID_CRIT,
                [
                    from[0] + motion[0] * f,
                    from[1] + motion[1] * f,
                    from[2] + motion[2] * f,
                ],
                [-motion[0], -motion[1] + 0.2, -motion[2]],
            );
        }
    }

    /// The effect particles of a tipped arrow: `count` of them in its colour at random points of
    /// its 0.5 by 0.5 box (`1.21.11-arrow-particles`: within 0.25 of the middle and from its feet
    /// up to 0.5, nearly still).
    pub fn tipped_arrow_trail(&mut self, feet: [f64; 3], colour: i32, count: u8) {
        if !self.system.allowed() {
            return;
        }
        let data = ParticleData::Spell {
            color: colour,
            power: 1.0,
        };
        for _ in 0..count {
            let rng = &mut self.system.rng;
            let pos = [
                feet[0] + (rng.unit() - 0.5) * 0.5,
                feet[1] + rng.unit() * 0.5,
                feet[2] + (rng.unit() - 0.5) * 0.5,
            ];
            if let Some(particle) = more::make(More::Effect, pos, [0.0; 3], &data, None, rng) {
                self.system.push(particle);
            }
        }
    }

    /// A white effect ring at a flying spectral arrow, now and then (the real frames show a
    /// hollow ring, which is the swirl sprite, not the instant-effect cross).
    pub fn spectral_arrow_trail(&mut self, at: [f64; 3]) {
        if !self.system.allowed() {
            return;
        }
        let data = ParticleData::Spell {
            color: 0x00FF_FFFF,
            power: 1.0,
        };
        let rng = &mut self.system.rng;
        // Real frames (24 ticks, two arrows): three to six rings alive at once, each rising about
        // 6 px a tick for 16 ticks or more: roughly one ring in three ticks, not one every tick.
        if rng.below(ARROW_RING_ONE_IN) != 0 {
            return;
        }
        if let Some(mut particle) = more::make(More::Effect, at, ARROW_RING_RISE, &data, None, rng)
        {
            particle.max_age = particle.max_age.max(ARROW_RING_LIFE);
            self.system.push(particle);
        }
    }

    fn tick_emitters(&mut self) {
        let mut emitters = std::mem::take(&mut self.emitters);
        for emitter in &mut emitters {
            match emitter.kind {
                EmitterKind::Tracking {
                    base,
                    width,
                    height,
                    magic,
                } => {
                    let id = if magic { CRIT_MAGIC } else { CRIT };
                    let rounds = if emitter.age == 0 {
                        TRACKING_ROUNDS - 1
                    } else {
                        1
                    };
                    for _ in 0..TRACKING_TRIES * rounds {
                        let rng = &mut self.system.rng;
                        let d = [rng.signed(), rng.signed(), rng.signed()];
                        if d.iter().map(|v| v * v).sum::<f64>() > 1.0 {
                            continue;
                        }
                        let pos = [
                            base[0] + width * d[0] / 4.0,
                            base[1] + height * (0.5 + d[1] / 4.0),
                            base[2] + width * d[2] / 4.0,
                        ];
                        let particle = if magic { ID_ENCHANTED_HIT } else { ID_CRIT };
                        if !self.admit(particle, pos, false, false) {
                            continue;
                        }
                        self.spawn(Kind::Plain(id), pos, [d[0], d[1] + 0.2, d[2]], None);
                    }
                }
                EmitterKind::Totem {
                    base,
                    width,
                    height,
                } => {
                    let rounds = if emitter.age == 0 {
                        TRACKING_ROUNDS - 1
                    } else {
                        1
                    };
                    for _ in 0..TRACKING_TRIES * rounds {
                        let rng = &mut self.system.rng;
                        let d = [rng.signed(), rng.signed(), rng.signed()];
                        if d.iter().map(|v| v * v).sum::<f64>() > 1.0 || !self.system.allowed() {
                            continue;
                        }
                        let pos = [
                            base[0] + width * d[0] / 4.0,
                            base[1] + height * (0.5 + d[1] / 4.0),
                            base[2] + width * d[2] / 4.0,
                        ];
                        self.spawn(Kind::More(More::Totem), pos, [d[0], d[1] + 0.2, d[2]], None);
                    }
                }
                EmitterKind::Shriek { pos } => {
                    if emitter.age % SHRIEK_EVERY == 0 {
                        self.spawn_id(ID_SHRIEK, pos, [0.0; 3]);
                    }
                }
                EmitterKind::Gusts { pos, large } => {
                    let spread = if large { 3.0 } else { 1.0 };
                    if large || emitter.age % 3 == 0 {
                        for _ in 0..3 {
                            let rng = &mut self.system.rng;
                            let at = [0, 1, 2]
                                .map(|axis| pos[axis] + (rng.unit() - rng.unit()) * spread);
                            self.spawn_id(ID_GUST, at, [0.0; 3]);
                        }
                    }
                }
                EmitterKind::Explosion { pos } => {
                    let scale = f64::from(emitter.age as f32 / EXPLOSION_EMITTER_TICKS as f32);
                    for _ in 0..EXPLOSION_EMITTER_CHILDREN {
                        let rng = &mut self.system.rng;
                        let at = [0, 1, 2].map(|axis| {
                            pos[axis] + (rng.unit() - rng.unit()) * EXPLOSION_EMITTER_SPREAD
                        });
                        self.spawn(Kind::Explosion, at, [scale, 0.0, 0.0], None);
                    }
                }
            }
            emitter.age += 1;
        }
        emitters.retain(|emitter| {
            let life = match emitter.kind {
                EmitterKind::Tracking { .. } => TRACKING_TICKS,
                EmitterKind::Explosion { .. } => EXPLOSION_EMITTER_TICKS,
                EmitterKind::Gusts { large: true, .. } => 8,
                EmitterKind::Gusts { .. } => 4,
                EmitterKind::Totem { .. } => TOTEM_TICKS,
                EmitterKind::Shriek { .. } => SHRIEK_EVERY * 10,
            };
            emitter.age < life
        });
        self.emitters = emitters;
    }

    /// Advances every particle one game tick. `light` gives the sky and block
    /// light at a block position.
    pub fn tick(&mut self, light: impl Fn(i32, i32, i32) -> [u8; 2]) {
        self.debris = 0;
        self.tick_stars();
        self.tick_emitters();
        self.system.tick_with_light(&self.world, light);
        self.system.take_requests(&mut self.requests);
        while let Some(request) = self.requests.pop() {
            if request.kind == mako_particles::LAVA_SMOKE && self.system.allowed() {
                self.spawn(Kind::Plain(SMOKE), request.pos, request.vel, None);
            } else if let Some(&id) = request
                .kind
                .checked_sub(mako_particles::DRIP_LAND)
                .and_then(|n| crate::v774_registry_particles::LANDS.get(usize::from(n)))
                && let Some(kind) = more::kind(id)
            {
                self.spawn(Kind::More(kind), request.pos, request.vel, None);
            } else if let Some(&id) = request
                .kind
                .checked_sub(mako_particles::DRIP_FALL)
                .and_then(|n| crate::v774_registry_particles::FALLS.get(usize::from(n)))
                && let Some(kind) = more::kind(id)
            {
                self.spawn(Kind::More(kind), request.pos, request.vel, None);
            }
        }
    }

    /// Adds the particles to the batch. It clears the batch first, so call it
    /// before the other particle layers fill theirs.
    pub fn fill(&self, batch: &mut ParticleBatch, partial: f64) {
        self.system.fill(batch, partial);
    }
}

/// Cuts a random number `u` in [0, 1) through the deciles of a measured distribution.
fn quantile(deciles: &[f32; 11], u: f64) -> f32 {
    let at = u * 10.0;
    let low = (at.floor() as usize).min(9);
    let t = (at - low as f64) as f32;
    deciles[low] + (deciles[low + 1] - deciles[low]) * t
}

/// Half sizes of 100 real poof particles at the 0, 10, ... 100 % marks.
const POOF_SIZE: [f32; 11] = [
    0.101, 0.114, 0.133, 0.159, 0.191, 0.234, 0.269, 0.316, 0.365, 0.505, 0.616,
];

/// The speed a smoke type is born with: the packet's velocity plus a tenth of the random kick
/// every particle gets, and a small lift (the real client's measured start velocities).
fn born_slowly(vel: [f64; 3], rng: &mut Rng) -> [f64; 3] {
    let mut kick = [rng.signed() * 0.4, rng.signed() * 0.4, rng.signed() * 0.4];
    let length = kick.iter().map(|v| v * v).sum::<f64>().sqrt();
    let speed = (rng.unit() + rng.unit() + 1.0) * 0.15;
    if length > 0.0 {
        kick = kick.map(|v| v / length * speed * 0.4);
    }
    [
        vel[0] + kick[0] * 0.1,
        vel[1] + kick[1] * 0.1 + 0.01,
        vel[2] + kick[2] * 0.1,
    ]
}

/// What the 1.21.11 client does differently from the 1.8.9 particle the shared system makes:
/// numbers measured from the real client's particle engine (scenario
/// `1.21.11-particles/01_packet_types`, 100 particles of each type, see the checklist).
fn modern(id: i32, mut particle: Particle, vel: [f64; 3], rng: &mut Rng) -> Particle {
    // The lifetime of the smoke family: 8, 16 or 18 over 0.2 to 1.0.
    let life = |rng: &mut Rng, over: f64| (over / (rng.unit() * 0.8 + 0.2)) as i32;
    match id {
        CRIT | CRIT_MAGIC => {
            particle.behaviour = Behaviour::Crit121;
            particle.collides = false;
        }
        SMOKE => {
            particle.scale *= 0.75;
            particle.vel = born_slowly(vel, rng);
        }
        SMOKE_LARGE => {
            particle.scale *= 0.75;
            particle.max_age = (life(rng, 8.0) as f64 * 2.5) as i32;
            particle.vel = born_slowly(vel, rng);
        }
        CLOUD => {
            particle.scale = (rng.unit() * 0.5 + 0.5) as f32 * 2.0 * 0.75 * 2.5;
            particle.max_age = life(rng, 16.0);
            particle.collides = false;
            particle.vel = born_slowly(vel, rng);
        }
        BLOCK_DUST => {
            // Block pieces are thrown like the ones of a broken block: the same random kick
            // with a lift of 0.1 (measured start speeds 0.02 to 0.25).
            let kick = born_slowly([0.0; 3], rng).map(|v| v * 10.0);
            particle.vel = [vel[0] + kick[0], vel[1] + kick[1], vel[2] + kick[2]];
        }
        EXPLOSION_NORMAL => {
            particle.max_age = life(rng, 18.0);
            particle.scale = quantile(&POOF_SIZE, rng.unit()) * 10.0;
        }
        _ => {}
    }
    particle
}

fn sweep(pos: [f64; 3], strength: f64, rng: &mut Rng) -> Particle {
    let mut particle = frames(pos, SWEEP_CELL, SWEEP_FRAMES, SWEEP_LIFETIME);
    let shade = (rng.unit() * 0.6 + 0.4) as f32;
    particle.colour = [shade; 3];
    particle.scale = 10.0 * (1.0 - strength as f32 * 0.5);
    particle
}

fn explosion(pos: [f64; 3], progress: f64, rng: &mut Rng) -> Particle {
    let mut particle = frames(
        pos,
        EXPLOSION_CELL,
        EXPLOSION_FRAMES,
        6 + rng.below(4) as i32,
    );
    let shade = (rng.unit() * 0.6 + 0.4) as f32;
    particle.colour = [shade; 3];
    particle.scale = 20.0 * (1.0 - progress as f32 * 0.5);
    particle
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::metadata::Particle as WireParticle;

    use super::*;

    fn packet(id: i32, count: i32, at: [f64; 3]) -> LevelParticles {
        LevelParticles {
            long_distance: false,
            always_show: true,
            position: at,
            offset: [0.25, 0.25, 0.25],
            speed: 0.1,
            count,
            particle: WireParticle {
                id,
                data: ParticleData::None,
            },
        }
    }

    /// An item with a texture cell shows the texels of one quarter of its icon, not a flat colour.
    #[test]
    fn crumbs_of_an_item_with_a_cell_show_its_texels() {
        let rects = [
            [0.1, 0.1, 0.2, 0.2],
            [0.2, 0.1, 0.3, 0.2],
            [0.1, 0.2, 0.2, 0.3],
            [0.2, 0.2, 0.3, 0.3],
        ];
        let texture = ItemTexture {
            solid: [0.0, 0.0, 1.0, 1.0],
            quarters: [[0.5; 3]; 4],
            texels: Some(rects),
        };
        let mut effects = Effects::new(7);
        effects.eat_crumbs([0.5, 5.62, 0.5], 0.0, 0.0, 100, texture);
        let mut seen = [false; 4];
        for p in effects.particles() {
            let mako_particles::Sprite::Item { rect } = p.sprite else {
                panic!("a crumb without texels");
            };
            assert_eq!(p.colour, [1.0; 3]);
            seen[rects.iter().position(|r| *r == rect).expect("a quarter")] = true;
        }
        assert!(seen.iter().all(|s| *s), "every quarter shows up");
    }

    /// The meal's crumbs on the real client's numbers (`1.21.11-use-particles`, Oracle run
    /// 50546871048): born 0.6 ahead of the eye in the look's frame, 0.3 to 0.9 below it and within
    /// 0.15 to each side, thrown up and a little ahead; looking down 20 degrees and up 30 degrees
    /// with a quarter turn.
    #[test]
    fn eat_crumbs_are_born_where_the_real_ones_were() {
        let texture = ItemTexture {
            solid: [0.0, 0.0, 1.0, 1.0],
            quarters: [[0.5; 3]; 4],
            texels: None,
        };
        for (yaw, pitch) in [(0.0f32, 20.0f32), (90.0, -30.0)] {
            let mut effects = Effects::new(7);
            let eye = [0.5, 5.62, 0.5];
            effects.eat_crumbs(eye, yaw, pitch, 200, texture);
            assert_eq!(effects.particles().len(), 200);
            let (sp, cp) = (
                f64::from(pitch).to_radians().sin(),
                f64::from(pitch).to_radians().cos(),
            );
            let (sy, cy) = (
                f64::from(yaw).to_radians().sin(),
                f64::from(yaw).to_radians().cos(),
            );
            for p in effects.particles() {
                let d = [p.pos[0] - eye[0], p.pos[1] - eye[1], p.pos[2] - eye[2]];
                // Back into the look's frame: yaw first, then pitch.
                let (x, z) = (d[0] * cy + d[2] * sy, d[2] * cy - d[0] * sy);
                let (y, z) = (d[1] * cp + z * sp, z * cp - d[1] * sp);
                assert!(x.abs() <= 0.15 + 1e-9, "side {x}");
                assert!((-0.9 - 1e-9..=-0.3 + 1e-9).contains(&y), "down {y}");
                assert!((z - 0.6).abs() < 1e-9, "ahead {z}");
                assert!(p.vel[1] > 0.1 && p.vel[1] < 0.28, "rise {}", p.vel[1]);
            }
        }
    }

    const EYE: [f64; 3] = [0.0, 64.0, 0.0];

    fn no_block(_: i32) -> Option<Texture> {
        None
    }

    fn lit(_: i32, _: i32, _: i32) -> [u8; 2] {
        [12, 3]
    }

    /// Prints what our particles of each hit and smoke type do, to set beside the real
    /// 1.21.11 client's recorded particles (`tools/oracle-compare.py` docs, scenario
    /// `1.21.11-particles/01_packet_types`): lifetime, drawn half size, speed when born and the
    /// mean displacement after 1, 3 and 5 ticks in open air.
    /// Run: `cargo test -p mako-client-v774 print_particle_stats -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints numbers for the particle checklist rows"]
    fn print_particle_stats() {
        let at = [0.0, 100.0, 0.0];
        for (name, id) in [
            ("crit", ID_CRIT),
            ("enchanted_hit", ID_ENCHANTED_HIT),
            ("damage_indicator", ID_DAMAGE_INDICATOR),
            ("sweep_attack", ID_SWEEP_ATTACK),
            ("smoke", ID_SMOKE),
            ("large_smoke", ID_LARGE_SMOKE),
            ("explosion", ID_EXPLOSION),
            ("poof", ID_POOF),
            ("cloud", ID_CLOUD),
            ("flame", ID_FLAME),
            ("heart", ID_HEART),
            ("bubble", ID_BUBBLE),
        ] {
            let mut effects = Effects::new(7);
            let mut quiet = packet(id, 400, at);
            quiet.offset = [0.0; 3];
            quiet.speed = 0.0;
            effects.on_packet(&quiet, [0.0, 100.0, 0.0], no_block);
            let born: Vec<Particle> = effects.system.particles().to_vec();
            if born.is_empty() {
                println!("{name}: nothing spawned");
                continue;
            }
            let n = born.len() as f64;
            let lives: Vec<i32> = born.iter().map(|p| p.max_age).collect();
            let halves: Vec<f32> = born.iter().map(|p| 0.1 * p.scale).collect();
            let speeds: Vec<f64> = born
                .iter()
                .map(|p| p.vel.iter().map(|v| v * v).sum::<f64>().sqrt())
                .collect();
            let mean_life = lives.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
            let mut line = format!(
                "{name}: n={} life {}..{} mean {:.1} half {:.3}..{:.3} speed0 {:.3}..{:.3} gravity {}",
                born.len(),
                lives.iter().min().unwrap(),
                lives.iter().max().unwrap(),
                mean_life,
                halves.iter().cloned().fold(f32::MAX, f32::min),
                halves.iter().cloned().fold(0.0, f32::max),
                speeds.iter().cloned().fold(f64::MAX, f64::min),
                speeds.iter().cloned().fold(0.0, f64::max),
                born[0].gravity,
            );
            for tick in 1..=5 {
                effects.tick(lit);
                if [1, 3, 5].contains(&tick) {
                    let live = effects.system.particles();
                    let m = live.len().max(1) as f64;
                    let dy = live.iter().map(|p| p.pos[1] - at[1]).sum::<f64>() / m;
                    let dh = live
                        .iter()
                        .map(|p| (p.pos[0].powi(2) + p.pos[2].powi(2)).sqrt())
                        .sum::<f64>()
                        / m;
                    line += &format!(" | t{tick}: dy {dy:.3} dh {dh:.3} alive {}", live.len());
                }
            }
            println!("{line}");
        }
        for (name, id) in [("block", ID_BLOCK), ("block_crumble", ID_BLOCK_CRUMBLE)] {
            let mut effects = Effects::new(7);
            let mut quiet = packet(id, 400, at);
            quiet.offset = [0.0; 3];
            quiet.speed = 0.0;
            quiet.particle.data = ParticleData::BlockState(9);
            let texture = Texture {
                rect: [0.25, 0.5, 0.5, 0.75],
                tint: [1.0; 3],
            };
            effects.on_packet(&quiet, [0.0, 100.0, 0.0], |_| Some(texture));
            let born = effects.system.particles();
            let lives: Vec<i32> = born.iter().map(|p| p.max_age).collect();
            let halves: Vec<f32> = born.iter().map(|p| 0.1 * p.scale).collect();
            let speeds: Vec<f64> = born
                .iter()
                .map(|p| p.vel.iter().map(|v| v * v).sum::<f64>().sqrt())
                .collect();
            println!(
                "{name}: n={} life {}..{} half {:.3}..{:.3} speed0 {:.3}..{:.3}",
                born.len(),
                lives.iter().min().unwrap(),
                lives.iter().max().unwrap(),
                halves.iter().cloned().fold(f32::MAX, f32::min),
                halves.iter().cloned().fold(0.0, f32::max),
                speeds.iter().cloned().fold(f64::MAX, f64::min),
                speeds.iter().cloned().fold(0.0, f64::max),
            );
        }
    }

    #[test]
    fn the_hit_particle_ids_match_the_1_21_11_registry_order() {
        assert_eq!(kind(6), Some(Kind::Plain(CRIT)));
        assert_eq!(kind(7), Some(Kind::Damage));
        assert_eq!(kind(18), Some(Kind::Plain(CRIT_MAGIC)));
        assert_eq!(kind(65), Some(Kind::Sweep));
        assert_eq!(kind(23), Some(Kind::Explosion));
        assert_eq!(kind(22), Some(Kind::ExplosionEmitter));
        assert_eq!(kind(60), Some(Kind::Plain(SMOKE)));
        assert_eq!(kind(53), Some(Kind::Plain(SMOKE_LARGE)));
        assert_eq!(kind(1), Some(Kind::Block));
        assert_eq!(kind(113), Some(Kind::Crumble));
    }

    #[test]
    fn a_player_landing_in_water_makes_thirteen_bubbles_and_drops() {
        let mut effects = Effects::new(3);
        effects.water_entry([0.5, 9.2, 9.5], 0.6, [0.0, -1.08, 0.0]);
        let live = effects.system.particles();
        assert_eq!(live.len(), 26);
        for p in live {
            assert_eq!(p.pos[1], 10.0);
            assert!((p.pos[0] - 0.5).abs() <= 0.6 && (p.pos[2] - 9.5).abs() <= 0.6);
        }
        let falling = live.iter().filter(|p| p.vel[1] < 0.0).count();
        assert_eq!(falling, 13);
        for p in live.iter().filter(|p| p.vel[1] < 0.0) {
            assert!((-0.26..=-0.17).contains(&p.vel[1]), "bubble {}", p.vel[1]);
        }
        for p in live.iter().filter(|p| p.vel[1] > 0.0) {
            assert!((0.09..=0.31).contains(&p.vel[1]), "drop {}", p.vel[1]);
        }
    }

    #[test]
    fn a_firefly_fades_in_stays_and_fades_out() {
        let mut effects = Effects::new(1);
        effects.on_packet(&packet(114, 1, [0.5, 64.0, 0.5]), EYE, no_block);
        let life = effects.system.particles()[0].max_age;
        assert!((200..=300).contains(&life));
        let mut seen = Vec::new();
        for tick in 1..life {
            effects.tick(lit);
            let Some(p) = effects.system.particles().first() else {
                break;
            };
            seen.push((tick, p.alpha));
        }
        let at = |t: i32| seen.iter().find(|(n, _)| *n == t).map(|(_, a)| *a).unwrap();
        let l = life as f32;
        assert!((at(1) - 2.0 / l).abs() < 1e-4);
        assert!((at(life / 2 + 5) - 1.0).abs() < 1e-4);
        assert!((at(life - 8) - 80.0 / (3.0 * l)).abs() < 1e-3);
    }

    #[test]
    fn unknown_particle_types_are_skipped() {
        let mut effects = Effects::new(1);
        for id in [115, 116, 500, -1] {
            effects.on_packet(&packet(id, 4, [0.0; 3]), [0.0; 3], no_block);
        }
        assert_eq!(effects.system.len(), 0);
    }

    #[test]
    fn a_packet_spawns_its_count_inside_the_range() {
        let mut effects = Effects::new(1);
        effects.on_packet(&packet(ID_CRIT, 12, [1.0, 64.0, 1.0]), EYE, no_block);
        assert_eq!(effects.system.len(), 12);
        let mut far = packet(ID_CRIT, 12, [100.0, 64.0, 0.0]);
        effects.on_packet(&far, EYE, no_block);
        assert_eq!(effects.system.len(), 12);
        far.long_distance = true;
        effects.on_packet(&far, EYE, no_block);
        assert_eq!(effects.system.len(), 24);
        effects.on_packet(&packet(ID_CRIT, 0, [1.0, 64.0, 1.0]), EYE, no_block);
        assert_eq!(effects.system.len(), 25);
    }

    #[test]
    fn a_huge_count_is_capped() {
        let mut effects = Effects::new(1);
        effects.on_packet(&packet(ID_SMOKE, 100_000, [0.0; 3]), [0.0; 3], no_block);
        assert_eq!(effects.system.len(), MAX_PER_PACKET as usize);
        let mut effects = Effects::new(1);
        effects.on_packet(&packet(ID_SMOKE, i32::MAX, [0.0; 3]), [0.0; 3], no_block);
        assert_eq!(effects.system.len(), MAX_PER_PACKET as usize);
    }

    #[test]
    fn a_negative_count_spawns_one_particle_like_zero() {
        let mut effects = Effects::new(1);
        for count in [-1, -50, i32::MIN] {
            effects.on_packet(&packet(ID_CRIT, count, [0.0; 3]), [0.0; 3], no_block);
        }
        assert_eq!(effects.system.len(), 3);
    }

    #[test]
    fn minimal_drops_packets_and_keeps_only_a_few_always_show_ones() {
        let mut effects = Effects::new(3);
        effects.set_setting(Setting::Minimal);
        let mut shown = packet(ID_CRIT, 1000, [0.0; 3]);
        shown.always_show = false;
        effects.on_packet(&shown, [0.0; 3], no_block);
        assert_eq!(effects.system.len(), 0);
        shown.always_show = true;
        effects.on_packet(&shown, [0.0; 3], no_block);
        let kept = effects.system.len();
        assert!((35..110).contains(&kept), "{kept}");
    }

    #[test]
    fn a_block_particle_needs_the_block_state_and_its_texture() {
        let mut effects = Effects::new(1);
        let mut block = packet(ID_BLOCK, 5, [0.0; 3]);
        effects.on_packet(&block, [0.0; 3], |_| unreachable!());
        assert_eq!(effects.system.len(), 0);
        block.particle.data = ParticleData::BlockState(9);
        effects.on_packet(&block, [0.0; 3], no_block);
        assert_eq!(effects.system.len(), 0);
        let texture = Texture {
            rect: [0.25, 0.5, 0.5, 0.75],
            tint: [1.0; 3],
        };
        effects.on_packet(&block, [0.0; 3], |state| {
            assert_eq!(state, 9);
            Some(texture)
        });
        assert_eq!(effects.system.len(), 5);
        assert!(
            effects
                .system
                .particles()
                .iter()
                .all(|p| matches!(p.sprite, Sprite::Block { .. }))
        );
    }

    #[test]
    fn a_sweep_slash_plays_eight_frames_in_four_ticks() {
        let mut effects = Effects::new(1);
        effects.spawn(Kind::Sweep, [0.0, 70.0, 0.0], [1.0, 0.0, 0.0], None);
        let cell = |effects: &Effects| match effects.system.particles()[0].sprite {
            Sprite::Sheet { cell } => cell[1] * 16 + cell[0],
            _ => -1,
        };
        assert_eq!(cell(&effects), SWEEP_CELL as i32);
        assert!((effects.system.particles()[0].scale - 5.0).abs() < 1e-6);
        let mut seen = Vec::new();
        for _ in 0..4 {
            effects.tick(lit);
            seen.push(cell(&effects) - SWEEP_CELL as i32);
        }
        assert_eq!(seen, [1, 3, 5, 7]);
        effects.tick(lit);
        assert_eq!(effects.system.len(), 0);
    }

    #[test]
    fn a_damage_indicator_lives_twenty_ticks_and_rises() {
        let mut effects = Effects::new(1);
        effects.on_packet(
            &packet(ID_DAMAGE_INDICATOR, 0, [0.0; 3]),
            [0.0; 3],
            no_block,
        );
        let particle = effects.system.particles()[0];
        assert_eq!(particle.max_age, DAMAGE_LIFETIME);
        assert!(particle.vel[1] > 0.2);
        assert_eq!(
            particle.sprite,
            Sprite::Sheet {
                cell: [DAMAGE_CELL as i32 % 16, DAMAGE_CELL as i32 / 16]
            }
        );
    }

    #[test]
    fn a_crit_burst_runs_three_rounds_over_two_ticks_inside_the_entity() {
        let mut effects = Effects::new(2);
        effects.crit_burst([10.0, 64.0, 10.0], 0.6, 1.8, false);
        let mut total = 0;
        let mut first = 0;
        for tick in 0..5 {
            effects.tick(lit);
            if tick == 0 {
                first = effects.system.len();
            }
            if tick == 2 {
                total = effects.system.len();
            }
        }
        assert!(
            total > 10 && total <= TRACKING_ROUNDS * TRACKING_TRIES,
            "{total}"
        );
        assert!(first > total / 2, "{first} of {total} on the first tick");
        assert!(effects.emitters.is_empty());
        for particle in effects.system.particles() {
            assert!((particle.pos[0] - 10.0).abs() < 3.0);
            assert!(particle.pos[1] > 63.0 && particle.pos[1] < 70.0);
        }
    }

    #[test]
    fn an_explosion_emitter_ends_after_eight_ticks() {
        let mut effects = Effects::new(1);
        effects.on_packet(
            &packet(ID_EXPLOSION_EMITTER, 0, [0.0; 3]),
            [0.0; 3],
            no_block,
        );
        assert_eq!(effects.emitters.len(), 1);
        for _ in 0..8 {
            effects.tick(lit);
        }
        assert!(effects.emitters.is_empty());
        assert!(!effects.system.is_empty());
    }

    #[test]
    fn fill_puts_sheet_particles_in_the_sheet_layer_with_the_world_light() {
        let mut effects = Effects::new(1);
        effects.spawn(Kind::Sweep, [0.0, 70.0, 0.0], [0.0, 0.0, 0.0], None);
        effects.tick(lit);
        let mut batch = ParticleBatch::default();
        effects.fill(&mut batch, 1.0);
        assert_eq!(batch.sheet.len(), 1);
        assert!(batch.blocks.is_empty());
    }

    #[test]
    fn a_tipped_arrow_sheds_effect_particles_inside_its_box() {
        // `1.21.11-arrow-particles`: within 0.25 of the middle, from its feet up to 0.5.
        let mut effects = Effects::new(7);
        let feet = [0.5, 5.5, 1.2];
        effects.tipped_arrow_trail(feet, 0x0033_EBFF, 2);
        effects.arrow_crit_trail(feet, [0.0, 0.0, 2.979]);
        assert_eq!(effects.particles().len(), 6);
        for p in effects.particles().iter().take(2) {
            assert!((p.pos[0] - feet[0]).abs() <= 0.25);
            assert!((0.0..=0.5).contains(&(p.pos[1] - feet[1])));
            assert!((p.pos[2] - feet[2]).abs() <= 0.25);
        }
    }

    #[test]
    fn the_sheet_has_a_cell_for_every_sprite_the_effects_use() {
        let cells = sheet_cells();
        for cell in [
            CRIT_CELL,
            ENCHANTED_HIT_CELL,
            DAMAGE_CELL,
            SWEEP_CELL + 7,
            EXPLOSION_CELL + 15,
            GENERIC_CELL + 7,
            SPLASH_CELL + SPLASH_FRAMES - 1,
        ] {
            assert!(cells.iter().any(|(c, _)| *c == cell), "{cell}");
        }
        assert!(cells.iter().all(|(c, _)| *c < 16 * SHEET_ROWS as usize));
    }
}
