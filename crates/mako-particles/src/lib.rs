mod effects;
pub mod firework;
mod rng;
pub mod spawn;
mod spec;

use mako_physics::{Aabb, collision_boxes};
use mako_render::{ParticleBatch, ParticleInstance};
use mako_world::{BlockState, Column, ColumnPos, SECTIONS_PER_COLUMN, WORLD_HEIGHT, World};

pub use effects::{
    ambient, break_block, critical_wave, death_puff, explosion, hit_block, item_crack, note,
    potion_swirl, rain_splashes, sprint_dust, thrown_impact, water_entry, world_effect,
};
pub use rng::Rng;
pub use spawn::{entity_status, from_packet, make};
pub use spec::{Anim, Behaviour, BlockTexture, Sprite, sheet_uv, sheet_uv_rows};

pub const CAP: usize = 4000;
const MAX_PER_PACKET: i32 = 1000;
const NEAR_SQUARED: f64 = 256.0;
const FOOTPRINT_UV: [f32; 4] = [0.0, 1.0, 1.0, 0.0];
const FAR_SQUARED: f64 = 65536.0;

#[cfg(test)]
mod fill_tests {
    use super::*;

    #[test]
    fn footprints_go_flat_into_their_own_layer_and_fade_out() {
        let mut system = ParticleSystem::new(1);
        let mut rng = Rng::new(1);
        let p = make(spawn::FOOTSTEP, [0.0; 3], [0.0; 3], None, &mut rng).unwrap();
        system.push(p);
        let mut batch = ParticleBatch::default();
        system.fill(&mut batch, 0.0);
        assert_eq!(batch.footprints.len(), 1);
        let step = batch.footprints[0];
        assert_eq!(step.light[3], 255);
        assert!((step.half_size - 0.125).abs() < 1e-6);
        assert_eq!(step.color[3], (0.2f32 * 255.0) as u8);
        let mut old = p;
        old.behaviour = Behaviour::Fixed {
            frame: 190,
            frames: 200,
        };
        assert!(footprint_alpha(&old, 0.0) < 0.2 * 0.2);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Particle {
    /// A particle this one wants made at the end of its tick (see `ParticleSystem::take_requests`).
    pub spawn: Option<SpawnRequest>,
    pub pos: [f64; 3],
    pub prev: [f64; 3],
    pub vel: [f64; 3],
    pub bb: Aabb,
    pub age: i32,
    pub max_age: i32,
    pub scale: f32,
    pub colour: [f32; 3],
    pub alpha: f32,
    pub gravity: f32,
    pub sprite: Sprite,
    pub behaviour: Behaviour,
    pub on_ground: bool,
    pub collides: bool,
    pub full_bright: bool,
    pub light: [u8; 2],
    pub light_cell: [i32; 3],
    /// How far the square is turned about the line of sight, radians, and a tick ago.
    pub roll: f32,
    pub prev_roll: f32,
}

/// The request kind of the smoke a 1.21.11 lava spark leaves.
pub const LAVA_SMOKE: u8 = 1;
/// The first request kind of the falling drips a hanging drip lets go: `DRIP_FALL + n` is the
/// n-th entry of the owner's list.
pub const DRIP_FALL: u8 = 2;
/// The first request kind of what a falling drip becomes when it lands: `DRIP_LAND + n` is the
/// n-th entry of the owner's list.
pub const DRIP_LAND: u8 = 16;

/// A request for a new particle: `kind` is the owner's own code.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpawnRequest {
    pub kind: u8,
    pub pos: [f64; 3],
    pub vel: [f64; 3],
}

impl Particle {
    pub fn new(pos: [f64; 3], vel: [f64; 3], behaviour: Behaviour) -> Self {
        let half = f64::from(0.2f32) / 2.0;
        let height = f64::from(0.2f32);
        Self {
            spawn: None,
            pos,
            prev: pos,
            vel,
            bb: Aabb::new(
                pos[0] - half,
                pos[1],
                pos[2] - half,
                pos[0] + half,
                pos[1] + height,
                pos[2] + half,
            ),
            age: 0,
            max_age: 0,
            scale: 1.0,
            colour: [1.0; 3],
            alpha: 1.0,
            gravity: 0.0,
            sprite: Sprite::Sheet { cell: [0, 0] },
            behaviour,
            on_ground: false,
            collides: true,
            full_bright: false,
            light: [15, 0],
            light_cell: [i32::MIN; 3],
            roll: 0.0,
            prev_roll: 0.0,
        }
    }

    pub fn set_index(&mut self, index: i32) {
        self.sprite = Sprite::Sheet {
            cell: [index % 16, index / 16],
        };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Setting {
    #[default]
    All,
    Decreased,
    Minimal,
}

impl Setting {
    pub fn from_option(value: u8) -> Self {
        match value {
            1 => Self::Decreased,
            2 => Self::Minimal,
            _ => Self::All,
        }
    }
}

const HUGE_EXPLOSION_TICKS: i32 = 8;
const HUGE_EXPLOSION_CHILDREN: usize = 6;
const HUGE_EXPLOSION_SPREAD: f64 = 4.0;
const MAX_EMITTERS: usize = 64;
const MAX_PENDING: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Emitter {
    pos: [f64; 3],
    age: i32,
}

pub struct ParticleSystem {
    items: Vec<Particle>,
    cursor: usize,
    pub rng: Rng,
    pub setting: Setting,
    /// How many cells tall the sprite sheet is (16 wide); 16 for the 1.8.9 sheet.
    pub sheet_rows: i32,
    /// The first of the eight spark cells on a sheet that does not keep them at 160.
    pub spark_cell: Option<i32>,
    /// Firework sparks ignore the Particles option (1.21.11).
    pub sparks_always: bool,
    boxes: Vec<Aabb>,
    requests: Vec<SpawnRequest>,
    emitters: Vec<Emitter>,
    spawned: Vec<Particle>,
    pending: Vec<firework::Pending>,
    scratch: Vec<[f64; 3]>,
}

impl ParticleSystem {
    pub fn new(seed: u64) -> Self {
        Self {
            items: Vec::with_capacity(CAP),
            cursor: 0,
            rng: Rng::new(seed),
            setting: Setting::All,
            sheet_rows: 16,
            spark_cell: None,
            sparks_always: false,
            boxes: Vec::with_capacity(16),
            requests: Vec::with_capacity(32),
            emitters: Vec::new(),
            spawned: Vec::with_capacity(64),
            pending: Vec::new(),
            scratch: Vec::with_capacity(400),
        }
    }

    pub fn huge_explosion(&mut self, pos: [f64; 3]) {
        if self.emitters.len() < MAX_EMITTERS {
            self.emitters.push(Emitter { pos, age: 0 });
        }
    }

    pub fn emitter_count(&self) -> usize {
        self.emitters.len()
    }

    fn tick_emitters(&mut self) {
        let mut emitters = std::mem::take(&mut self.emitters);
        for emitter in &mut emitters {
            let scale = f64::from(emitter.age as f32 / HUGE_EXPLOSION_TICKS as f32);
            for _ in 0..HUGE_EXPLOSION_CHILDREN {
                let rng = &mut self.rng;
                let pos = [
                    emitter.pos[0] + (rng.unit() - rng.unit()) * HUGE_EXPLOSION_SPREAD,
                    emitter.pos[1] + (rng.unit() - rng.unit()) * HUGE_EXPLOSION_SPREAD,
                    emitter.pos[2] + (rng.unit() - rng.unit()) * HUGE_EXPLOSION_SPREAD,
                ];
                if self.allowed()
                    && let Some(p) = make(
                        spawn::EXPLOSION_LARGE,
                        pos,
                        [scale, 0.0, 0.0],
                        None,
                        &mut self.rng,
                    )
                {
                    self.push(p);
                }
            }
            emitter.age += 1;
        }
        emitters.retain(|e| e.age < HUGE_EXPLOSION_TICKS);
        self.emitters = emitters;
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn queue_explosion(&mut self, pending: firework::Pending) {
        if self.pending.len() < MAX_PENDING {
            self.pending.push(pending);
        }
    }

    fn tick_pending(&mut self) {
        let mut pending = std::mem::take(&mut self.pending);
        pending.retain_mut(|p| {
            let due = p.tick();
            if due {
                p.fire(self);
            }
            !due
        });
        self.pending = pending;
    }

    pub fn clear(&mut self) {
        self.pending.clear();
        self.items.clear();
        self.emitters.clear();
        self.cursor = 0;
    }

    pub fn particles(&self) -> &[Particle] {
        &self.items
    }

    pub fn push(&mut self, particle: Particle) {
        if self.items.len() < CAP {
            self.items.push(particle);
        } else {
            self.items[self.cursor] = particle;
            self.cursor = (self.cursor + 1) % CAP;
        }
    }

    pub fn allowed(&mut self) -> bool {
        match self.setting {
            Setting::All => true,
            Setting::Decreased => self.rng.below(3) != 0,
            Setting::Minimal => false,
        }
    }

    pub fn in_range(eye: [f64; 3], at: [f64; 3], long_distance: bool) -> bool {
        let d = [eye[0] - at[0], eye[1] - at[1], eye[2] - at[2]];
        let squared = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
        squared
            <= if long_distance {
                FAR_SQUARED
            } else {
                NEAR_SQUARED
            }
    }

    pub fn clamp_count(count: i32) -> usize {
        count.clamp(0, MAX_PER_PACKET) as usize
    }

    pub fn tick(&mut self, world: &World) {
        self.run(world, None);
    }

    pub fn tick_with_light(&mut self, world: &World, light: impl Fn(i32, i32, i32) -> [u8; 2]) {
        self.run(world, Some(&light));
    }

    fn run(&mut self, world: &World, light: Option<&dyn Fn(i32, i32, i32) -> [u8; 2]>) {
        profiling::scope!("particles tick");
        self.tick_emitters();
        self.tick_pending();
        let mut i = 0;
        while i < self.items.len() {
            let alive = step(&mut self.items[i], world, &mut self.boxes, &mut self.rng);
            if let Some(request) = self.items[i].spawn.take() {
                self.requests.push(request);
            }
            if alive {
                let p = self.items[i];
                if firework::trails(&p) {
                    self.spawned.push(firework::trail_spark(&p, &mut self.rng));
                }
                if let Some(light) = light {
                    let p = &mut self.items[i];
                    let [x, y, z] = p.pos.map(|v| v.floor() as i32);
                    p.light = light(x, y, z);
                }
                i += 1;
            } else {
                self.items.swap_remove(i);
                if self.cursor >= self.items.len() {
                    self.cursor = 0;
                }
            }
        }
        while let Some(p) = self.spawned.pop() {
            self.push(p);
        }
    }

    /// The particles that other particles asked for during the last tick (a hanging drip that
    /// lets go, a lava spark that smokes); the owner makes them and pushes them.
    pub fn take_requests(&mut self, out: &mut Vec<SpawnRequest>) {
        out.append(&mut self.requests);
    }

    pub fn fill(&self, batch: &mut ParticleBatch, partial: f64) {
        profiling::scope!("particles fill");
        batch.clear();
        let t = partial.clamp(0.0, 1.0);
        // Relative to the batch's origin in f64, so particles keep their
        // precision far from 0,0.
        let origin = batch.origin.as_dvec3().to_array();
        for p in &self.items {
            if firework::twinkling_off(p) {
                continue;
            }
            let position: [f32; 3] = std::array::from_fn(|i| {
                (p.prev[i] + (p.pos[i] - p.prev[i]) * t - origin[i]) as f32
            });
            let mut light = if p.full_bright {
                ParticleInstance::FULL_BRIGHT
            } else {
                ParticleInstance::lit(p.light[0], p.light[1])
            };
            let mut alpha = p.alpha;
            let (uv, layer) = match p.sprite {
                Sprite::Sheet { mut cell } => {
                    if let Some(first) = self.spark_cell
                        && matches!(p.behaviour, Behaviour::Burst { .. })
                    {
                        let index = first + cell[1] * 16 + cell[0] - 160;
                        cell = [index % 16, index / 16];
                    }
                    (sheet_uv_rows(cell, self.sheet_rows), &mut batch.sheet)
                }
                Sprite::Block { rect, .. } => (rect, &mut batch.blocks),
                Sprite::Item { rect } => (rect, &mut batch.items),
                Sprite::Footprint => {
                    light = ParticleInstance::flat(light);
                    alpha = footprint_alpha(p, t);
                    (FOOTPRINT_UV, &mut batch.footprints)
                }
            };
            let roll = p.prev_roll + (p.roll - p.prev_roll) * t as f32;
            if roll != 0.0 && light[3] == 0 {
                light = ParticleInstance::turned(light, roll);
            }
            layer.push(ParticleInstance {
                position,
                half_size: 0.1 * p.scale,
                uv,
                color: [
                    (p.colour[0].clamp(0.0, 1.0) * 255.0) as u8,
                    (p.colour[1].clamp(0.0, 1.0) * 255.0) as u8,
                    (p.colour[2].clamp(0.0, 1.0) * 255.0) as u8,
                    (alpha.clamp(0.0, 1.0) * 255.0) as u8,
                ],
                light,
            });
        }
    }
}

fn footprint_alpha(p: &Particle, partial: f64) -> f32 {
    let Behaviour::Fixed { frame, frames } = p.behaviour else {
        return p.alpha;
    };
    let f = (frame as f32 + partial as f32) / frames.max(1) as f32;
    let f = f * f;
    (2.0 - f * 2.0).min(1.0) * 0.2
}

pub fn step(p: &mut Particle, world: &World, boxes: &mut Vec<Aabb>, rng: &mut Rng) -> bool {
    p.prev = p.pos;
    let alive = spec::tick(p, world, boxes, rng);
    if alive {
        refresh_light(p, world);
    }
    alive
}

fn refresh_light(p: &mut Particle, world: &World) {
    if p.full_bright {
        return;
    }
    let cell = [
        p.pos[0].floor() as i32,
        p.pos[1].floor() as i32,
        p.pos[2].floor() as i32,
    ];
    if cell != p.light_cell {
        p.light_cell = cell;
        let (sky, block) = world.entity_light(cell[0], cell[1], cell[2]);
        p.light = [sky, block];
    }
}

fn column_block(column: Option<&Column>, bx: i32, by: i32, bz: i32) -> BlockState {
    if !(0..WORLD_HEIGHT).contains(&by) {
        return BlockState::AIR;
    }
    let Some(column) = column else {
        return BlockState::AIR;
    };
    let sy = (by >> 4) as usize;
    if sy >= SECTIONS_PER_COLUMN {
        return BlockState::AIR;
    }
    let Some(section) = &column.sections[sy] else {
        return BlockState::AIR;
    };
    if section.is_empty() {
        return BlockState::AIR;
    }
    section.get((bx & 15) as usize, (by & 15) as usize, (bz & 15) as usize)
}

fn move_by(p: &mut Particle, world: &World, boxes: &mut Vec<Aabb>) {
    let [ox, oy, oz] = p.vel;
    let (mut dx, mut dy, mut dz) = (ox, oy, oz);
    let mut bb = p.bb;
    if p.collides {
        let sweep = bb.add_coord(dx, dy, dz);
        boxes.clear();
        let (x0, x1) = (
            sweep.min_x.floor() as i32,
            (sweep.max_x + 1.0).floor() as i32,
        );
        let (y0, y1) = (
            (sweep.min_y.floor() as i32 - 1).max(0),
            ((sweep.max_y + 1.0).floor() as i32).min(WORLD_HEIGHT),
        );
        let (z0, z1) = (
            sweep.min_z.floor() as i32,
            (sweep.max_z + 1.0).floor() as i32,
        );
        let mut cached_pos = ColumnPos {
            x: i32::MIN,
            z: i32::MIN,
        };
        let mut cached_col = None;
        for bx in x0..x1 {
            let cx = bx >> 4;
            for bz in z0..z1 {
                let cz = bz >> 4;
                if cx != cached_pos.x || cz != cached_pos.z {
                    cached_pos = ColumnPos { x: cx, z: cz };
                    cached_col = world.column(cached_pos);
                }
                let Some(col) = cached_col else {
                    continue;
                };
                for by in y0..y1 {
                    let state = column_block(Some(col), bx, by, bz);
                    if !state.is_air() {
                        collision_boxes(world, bx, by, bz, state, &sweep, boxes);
                    }
                }
            }
        }
        for b in boxes.iter() {
            dy = b.calculate_y_offset(&bb, dy);
        }
        bb = bb.offset(0.0, dy, 0.0);
        for b in boxes.iter() {
            dx = b.calculate_x_offset(&bb, dx);
        }
        bb = bb.offset(dx, 0.0, 0.0);
        for b in boxes.iter() {
            dz = b.calculate_z_offset(&bb, dz);
        }
        bb = bb.offset(0.0, 0.0, dz);
    } else {
        bb = bb.offset(dx, dy, dz);
    }
    p.bb = bb;
    p.pos = [
        (bb.min_x + bb.max_x) / 2.0,
        bb.min_y,
        (bb.min_z + bb.max_z) / 2.0,
    ];
    p.on_ground = oy != dy && oy < 0.0;
    if ox != dx {
        p.vel[0] = 0.0;
    }
    if oy != dy {
        p.vel[1] = 0.0;
    }
    if oz != dz {
        p.vel[2] = 0.0;
    }
}
