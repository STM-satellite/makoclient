use mako_world::{BlockState, World};

use crate::aabb::Aabb;
use crate::combat::{
    Point, intercept, trace_any_block_hit, trace_any_block_point, trace_block_hit,
};
use crate::dropped::collide;
use crate::math::{JavaRandom, atan2, floor_double};
use crate::shapes::is_water;

const VELOCITY_SCALE: f64 = 8000.0;
const WATER_CONTRACT: f64 = 0.001;
const THROWN_DRAG: f32 = 0.99;
const THROWN_WATER_DRAG: f32 = 0.8;
const ARROW_GRAVITY: f32 = 0.05;
const ARROW_DRAG: f32 = 0.99;
const ARROW_WATER_DRAG: f32 = 0.6;
const ARROW_BACK_OFF: f32 = 0.05;
const ARROW_SHAKE_TICKS: i32 = 7;
const BOBBER_GRAVITY: f32 = 0.04;
const BOBBER_DRAG: f32 = 0.92;
const BOBBER_GLIDE_TICKS: u32 = 3;
const BOBBER_GROUND_DRAG: f32 = 0.5;
const BOBBER_WATER_DRAG: f64 = 0.9;
const BOBBER_WATER_SINK: f64 = 0.8;
const BOBBER_SLICES: u32 = 5;
const GROUND_SCATTER: f32 = 0.2;
const ARROW_BOUNCE: f32 = -0.1;
const OWNER_GRACE_TICKS: u32 = 5;
const HIT_MARGIN: f32 = 0.3;
const HIT_SEARCH: f64 = 1.0;
const ROTATION_FOLLOW: f32 = 0.2;
const FIREBALL_ACCELERATION: f64 = 0.1;
const FIREBALL_DRAG: f32 = 0.95;
const FIREBALL_WATER_DRAG: f32 = 0.8;
const FIREBALL_WATER_PROBE: f64 = 0.4;
const FIREBALL_LARGE_SIZE: f32 = 1.0;
const FIREBALL_SMALL_SIZE: f32 = 0.3125;
const FALLING_GRAVITY: f64 = 0.03999999910593033;
const FALLING_DRAG: f64 = 0.9800000190734863;
const FALLING_SIZE: f32 = 0.98;
const TNT_GROUND_SLIDE: f64 = 0.699999988079071;
const TNT_GROUND_BOUNCE: f64 = -0.5;
const ROCKET_SIZE: f32 = 0.25;
const ROCKET_SPREAD: f64 = 1.15;
const ROCKET_LIFT: f64 = 0.04;
const ROCKET_LAUNCH_LIFT: f64 = 0.05;
const TELEPORT_IGNORE_XZ: f64 = 0.03125;
const TELEPORT_IGNORE_Y: f64 = 0.015625;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProjectileKind {
    Arrow,
    Thrown { gravity: f32 },
    Bobber,
    Fireball { size: f32 },
    Falling { slides: bool },
    Rocket,
}

impl ProjectileKind {
    pub fn of_object(kind: u8) -> Option<Self> {
        Some(match kind {
            60 => Self::Arrow,
            61 | 62 | 65 => Self::Thrown { gravity: 0.03 },
            73 => Self::Thrown { gravity: 0.05 },
            75 => Self::Thrown { gravity: 0.07 },
            90 => Self::Bobber,
            63 => Self::Fireball {
                size: FIREBALL_LARGE_SIZE,
            },
            64 | 66 => Self::Fireball {
                size: FIREBALL_SMALL_SIZE,
            },
            50 => Self::Falling { slides: true },
            70 => Self::Falling { slides: false },
            76 => Self::Rocket,
            _ => return None,
        })
    }

    fn size(self) -> f32 {
        match self {
            Self::Arrow => 0.5,
            Self::Thrown { .. } | Self::Bobber => 0.25,
            Self::Fireball { size } => size,
            Self::Falling { .. } => FALLING_SIZE,
            Self::Rocket => ROCKET_SIZE,
        }
    }

    fn turns_with_motion(self) -> bool {
        matches!(self, Self::Arrow | Self::Thrown { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityHit {
    Bounce,
    Remove,
    Pass,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HitBox {
    pub id: i32,
    pub bb: Aabb,
    pub hit: EntityHit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectileSample {
    pub position: Point,
    pub yaw: f32,
    pub pitch: f32,
    pub shake: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Glide {
    pos: Point,
    yaw: f32,
    pitch: f32,
    steps: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projectile {
    kind: ProjectileKind,
    half_width: f64,
    height: f64,
    pos: Point,
    bounds: Aabb,
    prev: Point,
    motion: Point,
    acceleration: Point,
    yaw: f32,
    pitch: f32,
    prev_yaw: f32,
    prev_pitch: f32,
    stuck: Option<([i32; 3], BlockState)>,
    shake: i32,
    glide: Option<Glide>,
    impact: Option<Point>,
    owner: Option<i32>,
    struck: Option<i32>,
    ticks_in_air: u32,
    in_ground: bool,
    client_motion: Point,
    random: JavaRandom,
    removed: bool,
}

fn motion_angles(m: Point) -> (f32, f32) {
    let horizontal = f64::from((m[0] * m[0] + m[2] * m[2]).sqrt() as f32);
    let pi = f64::from(std::f32::consts::PI);
    (
        (atan2(m[0], m[2]) * 180.0 / pi) as f32,
        (atan2(m[1], horizontal) * 180.0 / pi) as f32,
    )
}

fn liquid_top(state: BlockState, y: i32) -> f64 {
    let level = state.meta();
    let top = f64::from(y + 1);
    if level < 8 {
        top - f64::from(level) / 8.0
    } else {
        top
    }
}

fn in_water_slice(world: &World, bb: &Aabb) -> bool {
    let (x0, x1) = (floor_double(bb.min_x), floor_double(bb.max_x + 1.0));
    let (y0, y1) = (floor_double(bb.min_y), floor_double(bb.max_y + 1.0));
    let (z0, z1) = (floor_double(bb.min_z), floor_double(bb.max_z + 1.0));
    (x0..x1).any(|x| {
        (y0..y1).any(|y| {
            (z0..z1).any(|z| {
                let state = world.block(x, y, z);
                is_water(state.id()) && liquid_top(state, y) >= bb.min_y
            })
        })
    })
}

fn unwrap_towards(prev: f32, current: f32) -> f32 {
    let mut prev = prev;
    while current - prev < -180.0 {
        prev -= 360.0;
    }
    while current - prev >= 180.0 {
        prev += 360.0;
    }
    prev
}

fn wrap_degrees(angle: f64) -> f64 {
    let mut angle = angle % 360.0;
    if angle >= 180.0 {
        angle -= 360.0;
    }
    if angle < -180.0 {
        angle += 360.0;
    }
    angle
}

fn bounds_at(p: Point, half_width: f64, height: f64) -> Aabb {
    Aabb::new(
        p[0] - half_width,
        p[1],
        p[2] - half_width,
        p[0] + half_width,
        p[1] + height,
        p[2] + half_width,
    )
}

impl Projectile {
    pub fn spawn(
        object: u8,
        pos: Point,
        yaw: f32,
        pitch: f32,
        velocity: Option<[i16; 3]>,
    ) -> Option<Self> {
        let kind = ProjectileKind::of_object(object)?;
        let size = kind.size();
        let half_width = f64::from(size / 2.0);
        let height = f64::from(size);
        let mut projectile = Self {
            kind,
            half_width,
            height,
            pos,
            bounds: bounds_at(pos, half_width, height),
            prev: pos,
            motion: [0.0; 3],
            acceleration: [0.0; 3],
            yaw,
            pitch,
            prev_yaw: 0.0,
            prev_pitch: 0.0,
            stuck: None,
            shake: 0,
            glide: None,
            impact: None,
            owner: None,
            struck: None,
            ticks_in_air: 0,
            in_ground: false,
            client_motion: [0.0; 3],
            random: JavaRandom::new(0),
            removed: false,
        };
        if let Some(velocity) = velocity {
            match kind {
                ProjectileKind::Bobber => {}
                ProjectileKind::Fireball { .. } => projectile.set_acceleration(velocity),
                _ => projectile.set_velocity(velocity),
            }
        }
        if kind == ProjectileKind::Rocket && velocity.is_none() {
            projectile.motion = [0.0, ROCKET_LAUNCH_LIFT, 0.0];
        }
        Some(projectile)
    }

    fn place(&mut self, pos: Point) {
        self.pos = pos;
        self.bounds = bounds_at(pos, self.half_width, self.height);
    }

    fn in_water(&self, world: &World) -> bool {
        Self::water_in(world, &self.bounds)
    }

    fn water_in(world: &World, b: &Aabb) -> bool {
        let low = [b.min_x, b.min_y, b.min_z].map(|v| floor_double(v + WATER_CONTRACT));
        let high = [b.max_x, b.max_y, b.max_z].map(|v| floor_double(v - WATER_CONTRACT));
        (low[0]..=high[0]).any(|x| {
            (low[1]..=high[1])
                .any(|y| (low[2]..=high[2]).any(|z| is_water(world.block(x, y, z).id())))
        })
    }

    pub fn kind(&self) -> ProjectileKind {
        self.kind
    }

    pub fn position(&self) -> Point {
        self.pos
    }

    pub fn motion(&self) -> Point {
        self.motion
    }

    pub fn rotation(&self) -> (f32, f32) {
        (self.yaw, self.pitch)
    }

    pub fn take_impact(&mut self) -> Option<Point> {
        self.impact.take()
    }

    pub fn is_stuck(&self) -> bool {
        self.stuck.is_some()
    }

    pub fn is_in_ground(&self) -> bool {
        self.in_ground
    }

    pub fn is_removed(&self) -> bool {
        self.removed
    }

    pub fn struck(&self) -> Option<i32> {
        self.struck
    }

    pub fn set_owner(&mut self, owner: Option<i32>) {
        self.owner = owner;
    }

    pub fn seed_random(&mut self, seed: i64) {
        self.random = JavaRandom::new(seed);
    }

    pub fn set_random_state(&mut self, state: i64) {
        self.random = JavaRandom::from_state(state);
    }

    fn set_acceleration(&mut self, velocity: [i16; 3]) {
        let wanted = velocity.map(|v| f64::from(v) / VELOCITY_SCALE);
        let squared = wanted[0] * wanted[0] + wanted[1] * wanted[1] + wanted[2] * wanted[2];
        let length = f64::from(squared.sqrt() as f32);
        if length > 0.0 {
            self.acceleration = wanted.map(|w| w / length * FIREBALL_ACCELERATION);
        }
    }

    pub fn acceleration(&self) -> Point {
        self.acceleration
    }

    pub fn set_velocity(&mut self, velocity: [i16; 3]) {
        self.motion = velocity.map(|v| f64::from(v) / VELOCITY_SCALE);
        self.client_motion = self.motion;
        if self.kind.turns_with_motion() && self.prev_yaw == 0.0 && self.prev_pitch == 0.0 {
            (self.yaw, self.pitch) = motion_angles(self.motion);
            (self.prev_yaw, self.prev_pitch) = (self.yaw, self.pitch);
        }
    }

    pub fn set_position(&mut self, pos: Point, angles: Option<(f32, f32)>) {
        let (yaw, pitch) = angles.unwrap_or((self.yaw, self.pitch));
        if self.kind == ProjectileKind::Bobber {
            self.glide = Some(Glide {
                pos,
                yaw,
                pitch,
                steps: BOBBER_GLIDE_TICKS,
            });
            self.motion = self.client_motion;
        } else {
            self.place(pos);
            self.yaw = yaw;
            self.pitch = pitch;
        }
    }

    pub fn teleport(&mut self, pos: Point, yaw: f32, pitch: f32) {
        let near = (self.pos[0] - pos[0]).abs() < TELEPORT_IGNORE_XZ
            && (self.pos[1] - pos[1]).abs() < TELEPORT_IGNORE_Y
            && (self.pos[2] - pos[2]).abs() < TELEPORT_IGNORE_XZ;
        let target = if near { self.pos } else { pos };
        self.set_position(target, Some((yaw, pitch)));
    }

    pub fn tick(&mut self, world: &World, entities: &[HitBox], scratch: &mut Vec<Aabb>) {
        if self.removed {
            return;
        }
        self.prev = self.pos;
        self.prev_yaw = self.yaw;
        self.prev_pitch = self.pitch;
        match self.kind {
            ProjectileKind::Arrow => self.tick_arrow(world, entities, scratch),
            ProjectileKind::Thrown { gravity } => {
                let end = [0, 1, 2].map(|i| self.pos[i] + self.motion[i]);
                if trace_any_block_hit(world, self.pos, end, scratch) {
                    self.impact = Some(self.pos);
                }
                self.advance();
                self.follow_motion();
                let drag = if self.in_water(world) {
                    f64::from(THROWN_WATER_DRAG)
                } else {
                    f64::from(THROWN_DRAG)
                };
                self.motion = self.motion.map(|m| m * drag);
                self.motion[1] -= f64::from(gravity);
            }
            ProjectileKind::Bobber => self.tick_bobber(world, entities, scratch),
            ProjectileKind::Fireball { .. } => self.tick_fireball(world),
            ProjectileKind::Falling { slides } => self.tick_falling(world, slides, scratch),
            ProjectileKind::Rocket => self.tick_rocket(world, scratch),
        }
    }

    fn tick_fireball(&mut self, world: &World) {
        self.advance();
        let probe = Aabb {
            min_y: self.bounds.min_y + FIREBALL_WATER_PROBE,
            max_y: self.bounds.max_y - FIREBALL_WATER_PROBE,
            ..self.bounds
        };
        let drag = if Self::water_in(world, &probe) {
            f64::from(FIREBALL_WATER_DRAG)
        } else {
            f64::from(FIREBALL_DRAG)
        };
        for (m, a) in self.motion.iter_mut().zip(self.acceleration) {
            *m += a;
            *m *= drag;
        }
    }

    fn tick_falling(&mut self, world: &World, slides: bool, scratch: &mut Vec<Aabb>) {
        self.motion[1] -= FALLING_GRAVITY;
        let moved = collide(world, self.bounds, &mut self.motion, scratch);
        let b = moved.bounds;
        self.bounds = b;
        self.pos = [
            (b.min_x + b.max_x) / 2.0,
            b.min_y,
            (b.min_z + b.max_z) / 2.0,
        ];
        self.motion = self.motion.map(|m| m * FALLING_DRAG);
        if slides && moved.on_ground {
            self.motion[0] *= TNT_GROUND_SLIDE;
            self.motion[2] *= TNT_GROUND_SLIDE;
            self.motion[1] *= TNT_GROUND_BOUNCE;
        }
    }

    fn tick_rocket(&mut self, world: &World, scratch: &mut Vec<Aabb>) {
        self.motion[0] *= ROCKET_SPREAD;
        self.motion[2] *= ROCKET_SPREAD;
        self.motion[1] += ROCKET_LIFT;
        let moved = collide(world, self.bounds, &mut self.motion, scratch);
        let b = moved.bounds;
        self.bounds = b;
        self.pos = [
            (b.min_x + b.max_x) / 2.0,
            b.min_y,
            (b.min_z + b.max_z) / 2.0,
        ];
    }

    fn advance(&mut self) {
        for (p, m) in self.pos.iter_mut().zip(self.motion) {
            *p += m;
        }
        self.bounds = bounds_at(self.pos, self.half_width, self.height);
    }

    fn follow_motion(&mut self) {
        let (yaw, pitch) = motion_angles(self.motion);
        self.prev_yaw = unwrap_towards(self.prev_yaw, yaw);
        self.prev_pitch = unwrap_towards(self.prev_pitch, pitch);
        self.yaw = self.prev_yaw + (yaw - self.prev_yaw) * ROTATION_FOLLOW;
        self.pitch = self.prev_pitch + (pitch - self.prev_pitch) * ROTATION_FOLLOW;
    }

    fn scatter_motion(&mut self) {
        for m in &mut self.motion {
            *m *= f64::from(self.random.next_float() * GROUND_SCATTER);
        }
        self.ticks_in_air = 0;
    }

    fn entity_hit(&self, entities: &[HitBox], from: Point, to: Point) -> Option<(i32, EntityHit)> {
        let [mx, my, mz] = self.motion;
        let region = self
            .bounds
            .add_coord(mx, my, mz)
            .expand(HIT_SEARCH, HIT_SEARCH, HIT_SEARCH);
        let mut best = None;
        let mut nearest = 0.0;
        for entity in entities {
            if !entity.bb.intersects(&region)
                || (self.owner == Some(entity.id) && self.ticks_in_air < OWNER_GRACE_TICKS)
            {
                continue;
            }
            let margin = f64::from(HIT_MARGIN);
            let reach = entity.bb.expand(margin, margin, margin);
            let Some(at) = intercept(&reach, from, to) else {
                continue;
            };
            let d = [0, 1, 2].map(|i| at[i] - from[i]);
            let distance = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            if distance < nearest || nearest == 0.0 {
                best = Some((entity.id, entity.hit));
                nearest = distance;
            }
        }
        best
    }

    fn tick_arrow(&mut self, world: &World, entities: &[HitBox], scratch: &mut Vec<Aabb>) {
        if self.prev_yaw == 0.0 && self.prev_pitch == 0.0 {
            (self.yaw, self.pitch) = motion_angles(self.motion);
            (self.prev_yaw, self.prev_pitch) = (self.yaw, self.pitch);
        }
        if self.shake > 0 {
            self.shake -= 1;
        }
        if let Some(([x, y, z], state)) = self.stuck {
            if world.block(x, y, z) != state {
                self.stuck = None;
                self.scatter_motion();
            }
            return;
        }
        self.ticks_in_air += 1;
        let mut end = [0, 1, 2].map(|i| self.pos[i] + self.motion[i]);
        let block = trace_block_hit(world, self.pos, end, scratch);
        if let Some((point, _)) = block {
            end = point;
        }
        match self.entity_hit(entities, self.pos, end) {
            Some((id, EntityHit::Remove)) => {
                self.removed = true;
                self.struck = Some(id);
                return;
            }
            Some((_, EntityHit::Bounce)) => {
                self.motion = self.motion.map(|m| m * f64::from(ARROW_BOUNCE));
                self.yaw += 180.0;
                self.prev_yaw += 180.0;
                self.ticks_in_air = 0;
                self.advance();
            }
            Some((_, EntityHit::Pass)) => self.advance(),
            None => match block {
                Some((point, block)) => self.stick(world, point, block),
                None => self.advance(),
            },
        }
        self.follow_motion();
        let drag = if self.in_water(world) {
            f64::from(ARROW_WATER_DRAG)
        } else {
            f64::from(ARROW_DRAG)
        };
        self.motion = self.motion.map(|m| m * drag);
        self.motion[1] -= f64::from(ARROW_GRAVITY);
    }

    fn stick(&mut self, world: &World, point: Point, block: [i32; 3]) {
        let m = [0, 1, 2].map(|i| f64::from((point[i] - self.pos[i]) as f32));
        self.motion = m;
        let length = f64::from((m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt() as f32);
        self.advance();
        if length > 0.0 {
            for (p, m) in self.pos.iter_mut().zip(m) {
                *p -= m / length * f64::from(ARROW_BACK_OFF);
            }
        }
        self.stuck = Some((block, world.block(block[0], block[1], block[2])));
        self.shake = ARROW_SHAKE_TICKS;
    }

    fn water_fraction(&self, world: &World) -> f64 {
        let bb = self.bounds;
        let height = bb.max_y - bb.min_y;
        let slices = f64::from(BOBBER_SLICES);
        let mut water = 0.0;
        for k in 0..BOBBER_SLICES {
            let slice = Aabb {
                min_y: bb.min_y + height * f64::from(k) / slices,
                max_y: bb.min_y + height * f64::from(k + 1) / slices,
                ..bb
            };
            if in_water_slice(world, &slice) {
                water += 1.0 / slices;
            }
        }
        water
    }

    fn tick_bobber(&mut self, world: &World, entities: &[HitBox], scratch: &mut Vec<Aabb>) {
        if let Some(glide) = self.glide {
            let steps = f64::from(glide.steps);
            let pos = [0, 1, 2].map(|i| self.pos[i] + (glide.pos[i] - self.pos[i]) / steps);
            self.place(pos);
            let turn = wrap_degrees(f64::from(glide.yaw) - f64::from(self.yaw));
            self.yaw = (f64::from(self.yaw) + turn / steps) as f32;
            let tilt = f64::from(glide.pitch) - f64::from(self.pitch);
            self.pitch = (f64::from(self.pitch) + tilt / steps) as f32;
            self.glide = (glide.steps > 1).then_some(Glide {
                steps: glide.steps - 1,
                ..glide
            });
            return;
        }
        if self.in_ground {
            self.in_ground = false;
            self.scatter_motion();
        } else {
            self.ticks_in_air += 1;
        }
        let mut end = [0, 1, 2].map(|i| self.pos[i] + self.motion[i]);
        let block = trace_any_block_point(world, self.pos, end, scratch);
        if let Some(point) = block {
            end = point;
        }
        if self.entity_hit(entities, self.pos, end).is_none() && block.is_some() {
            self.in_ground = true;
            return;
        }
        let moved = collide(world, self.bounds, &mut self.motion, scratch);
        let b = moved.bounds;
        self.bounds = b;
        self.pos = [
            (b.min_x + b.max_x) / 2.0,
            b.min_y,
            (b.min_z + b.max_z) / 2.0,
        ];
        self.follow_motion();
        let mut drag = if moved.on_ground || moved.horizontal {
            BOBBER_GROUND_DRAG
        } else {
            BOBBER_DRAG
        };
        let water = self.water_fraction(world);
        self.motion[1] += f64::from(BOBBER_GRAVITY) * (water * 2.0 - 1.0);
        if water > 0.0 {
            drag = (f64::from(drag) * BOBBER_WATER_DRAG) as f32;
            self.motion[1] *= BOBBER_WATER_SINK;
        }
        self.motion = self.motion.map(|m| m * f64::from(drag));
        self.place(self.pos);
    }

    pub fn sample(&self, t: f32) -> ProjectileSample {
        let t64 = f64::from(t);
        ProjectileSample {
            position: [0, 1, 2].map(|i| self.prev[i] + (self.pos[i] - self.prev[i]) * t64),
            yaw: self.prev_yaw + (self.yaw - self.prev_yaw) * t,
            pitch: self.prev_pitch + (self.pitch - self.prev_pitch) * t,
            shake: (self.shake as f32 - t).max(0.0),
        }
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;

    fn flat_world() -> World {
        let mut world = World::new();
        world.insert_column(
            mako_world::ColumnPos { x: 0, z: 0 },
            mako_world::Column::empty(),
        );
        world
    }

    fn floor_world() -> World {
        let mut world = flat_world();
        for x in 0..4 {
            for z in 0..4 {
                world.set_block(x, 63, z, BlockState::new(1, 0));
            }
        }
        world
    }

    fn fireball(velocity: [i16; 3]) -> Projectile {
        Projectile::spawn(63, [0.5, 80.0, 0.5], 0.0, 0.0, Some(velocity)).unwrap()
    }

    #[test]
    fn fireball_acceleration_is_the_spawn_direction_scaled_to_a_tenth() {
        let p = fireball([8000, 0, 0]);
        assert_eq!(p.acceleration(), [0.1, 0.0, 0.0]);
        assert_eq!(p.motion(), [0.0; 3]);
    }

    #[test]
    fn fireball_without_spawn_velocity_does_not_accelerate() {
        let p = Projectile::spawn(63, [0.0; 3], 0.0, 0.0, None).unwrap();
        assert_eq!(p.acceleration(), [0.0; 3]);
    }

    #[test]
    fn fireball_tick_moves_then_accelerates_then_drags() {
        let world = flat_world();
        let mut scratch = Vec::new();
        let mut p = fireball([8000, 0, 0]);
        let drag = f64::from(0.95f32);
        p.tick(&world, &[], &mut scratch);
        let first = (0.0 + 0.1) * drag;
        assert_eq!(p.position()[0], 0.5);
        assert_eq!(p.motion()[0], first);
        p.tick(&world, &[], &mut scratch);
        assert_eq!(p.position()[0], 0.5 + first);
        assert_eq!(p.motion()[0], (first + 0.1) * drag);
    }

    #[test]
    fn fireball_velocity_packet_sets_motion_but_keeps_acceleration() {
        let world = flat_world();
        let mut scratch = Vec::new();
        let mut p = fireball([0, 0, 8000]);
        p.set_velocity([4000, 0, 0]);
        assert_eq!(p.acceleration(), [0.0, 0.0, 0.1]);
        p.tick(&world, &[], &mut scratch);
        let drag = f64::from(0.95f32);
        assert_eq!(p.position()[0], 1.0);
        assert_eq!(p.motion()[0], 0.5 * drag);
        assert_eq!(p.motion()[2], 0.1 * drag);
        p.tick(&world, &[], &mut scratch);
        assert_eq!(p.position()[0], 1.0 + 0.5 * drag);
    }

    #[test]
    fn fireball_passes_through_blocks() {
        let mut world = flat_world();
        world.set_block(1, 80, 0, BlockState::new(1, 0));
        let mut scratch = Vec::new();
        let mut p = fireball([8000, 0, 0]);
        p.set_velocity([8000, 0, 0]);
        p.tick(&world, &[], &mut scratch);
        assert_eq!(p.position()[0], 1.5);
        assert_eq!(p.take_impact(), None);
    }

    #[test]
    fn small_fireball_and_wither_skull_are_smaller_than_the_large_one() {
        let size = |object| match ProjectileKind::of_object(object) {
            Some(ProjectileKind::Fireball { size }) => size,
            _ => 0.0,
        };
        assert_eq!(size(63), 1.0);
        assert_eq!(size(64), 0.3125);
        assert_eq!(size(66), 0.3125);
    }

    #[test]
    fn fireball_drags_harder_in_water() {
        let mut world = flat_world();
        for x in 0..3 {
            for y in 78..83 {
                for z in 0..3 {
                    world.set_block(x, y, z, BlockState::new(9, 0));
                }
            }
        }
        let mut scratch = Vec::new();
        let mut p = fireball([8000, 0, 0]);
        p.tick(&world, &[], &mut scratch);
        assert_eq!(p.motion()[0], 0.1 * f64::from(0.8f32));
    }

    #[test]
    fn a_rocket_without_a_velocity_starts_slowly_upwards_and_speeds_up() {
        let world = flat_world();
        let mut scratch = Vec::new();
        let mut p = Projectile::spawn(76, [0.5, 100.0, 0.5], 0.0, 0.0, None).unwrap();
        assert_eq!(p.motion(), [0.0, 0.05, 0.0]);
        p.tick(&world, &[], &mut scratch);
        assert!((p.motion()[1] - 0.09).abs() < 1e-12);
        assert!((p.position()[1] - 100.09).abs() < 1e-12);
        p.tick(&world, &[], &mut scratch);
        assert!((p.motion()[1] - 0.13).abs() < 1e-12);
        assert!((p.position()[1] - 100.22).abs() < 1e-12);
    }

    #[test]
    fn a_rocket_widens_its_horizontal_motion_by_fifteen_percent_a_tick() {
        let world = flat_world();
        let mut scratch = Vec::new();
        let mut p =
            Projectile::spawn(76, [0.5, 100.0, 0.5], 0.0, 0.0, Some([800, 400, 0])).unwrap();
        p.tick(&world, &[], &mut scratch);
        assert!((p.motion()[0] - 0.115).abs() < 1e-12);
        p.tick(&world, &[], &mut scratch);
        assert!((p.motion()[0] - 0.115 * 1.15).abs() < 1e-12);
        assert!((p.position()[0] - (0.5 + 0.115 + 0.115 * 1.15)).abs() < 1e-12);
        assert_eq!(p.motion()[2], 0.0);
    }

    #[test]
    fn a_rocket_stops_at_a_ceiling() {
        let mut world = flat_world();
        world.set_block(0, 102, 0, BlockState::new(1, 0));
        let mut scratch = Vec::new();
        let mut p = Projectile::spawn(76, [0.5, 100.0, 0.5], 0.0, 0.0, None).unwrap();
        for _ in 0..40 {
            p.tick(&world, &[], &mut scratch);
        }
        assert!(p.position()[1] <= 102.0 - 0.25 + 1e-9);
    }

    #[test]
    fn falling_object_follows_gravity_and_drag_in_java_order() {
        let world = flat_world();
        let mut scratch = Vec::new();
        let mut p = Projectile::spawn(70, [0.5, 100.0, 0.5], 0.0, 0.0, None).unwrap();
        p.tick(&world, &[], &mut scratch);
        let first = (0.0 - 0.03999999910593033) * 0.9800000190734863;
        assert_eq!(p.motion()[1], first);
        assert_eq!(p.position()[1], 100.0 + (0.0 - 0.03999999910593033));
        p.tick(&world, &[], &mut scratch);
        assert_eq!(
            p.motion()[1],
            (first - 0.03999999910593033) * 0.9800000190734863
        );
    }

    #[test]
    fn primed_tnt_slides_and_stops_bouncing_on_the_ground() {
        let world = floor_world();
        let mut scratch = Vec::new();
        let mut p = Projectile::spawn(50, [1.5, 64.0, 1.5], 0.0, 0.0, None).unwrap();
        p.set_velocity([800, 0, 0]);
        p.tick(&world, &[], &mut scratch);
        assert_eq!(p.motion()[0], 0.1 * 0.9800000190734863 * 0.699999988079071);
        assert_eq!(p.motion()[1], 0.0);
    }

    #[test]
    fn falling_block_does_not_slide_on_the_client() {
        let world = floor_world();
        let mut scratch = Vec::new();
        let mut p = Projectile::spawn(70, [1.5, 64.0, 1.5], 0.0, 0.0, None).unwrap();
        p.set_velocity([800, 0, 0]);
        p.tick(&world, &[], &mut scratch);
        assert_eq!(p.motion()[0], 0.1 * 0.9800000190734863);
    }
}
