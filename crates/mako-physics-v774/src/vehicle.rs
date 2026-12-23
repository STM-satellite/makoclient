//! Vehicles the local player rides in 1.21.11.
//!
//! The rider steers a boat on the client: the boat moves here and its position goes to the
//! server in Move Vehicle every tick. Minecarts and mobs the player cannot steer follow the
//! server, and the rider only sits on them. Every constant below is pinned by the recordings
//! in `crates/mako-difftest/traces/1.21.11-ride`.

use mako_protocol::v774::play::serverbound::{MoveVehicle, SteerBoat};

use crate::aabb::{Aabb, COLLISION_EPSILON};
use crate::collision::{BlockKind, CollisionResult, CollisionWorld, collide_swept};
use crate::math::{ceil_double, cos, floor_double, sin, wrap_degrees_f32};
use crate::player::Input;
use crate::projectile::{FLOW_PUSH, water_touch};

const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0;

pub const BOAT_WIDTH: f32 = 1.375;
pub const BOAT_HEIGHT: f32 = 0.5625;

/// Where a player's feet sit below the seat a vehicle offers (the player's vehicle attachment).
pub const PLAYER_RIDING_OFFSET: f64 = 0.6;

/// How far the rider may look away from the boat's heading, either way.
const BOAT_LOOK_LIMIT: f32 = 105.0;

const GRAVITY: f64 = 0.04;
const SMALLEST_PUSH: f64 = 0.0045000000000000005;
const BUOYANCY: f64 = 0.04 / 0.65;
const BUOYANCY_DAMPING: f64 = 0.75;
/// What a slime block gives back of a fall to anything that is not alive.
const SLIME_BOUNCE: f64 = 0.8;
const WATER_FRICTION: f32 = 0.9;
const AIR_FRICTION: f32 = 0.9;
const UNDER_WATER_FRICTION: f32 = 0.45;
/// The lift under water is a float constant widened to double (pinned by `ride_boat_submerged`).
const UNDER_WATER_LIFT: f64 = 0.01f32 as f64;
const UNDER_FLOWING_SINK: f64 = -7.0e-4;
const PADDLE_FORWARD: f32 = 0.04;
const PADDLE_BACK: f32 = 0.005;
const PADDLE_TURN_PUSH: f32 = 0.005;
const SPLASH_LIFT: f64 = 0.101;
/// A move shorter than this (squared) after collision is dropped when something blocked it.
const MIN_MOVE_SQ: f64 = 1.0e-7;
const WATER_TOP: f32 = 8.0 / 9.0;
/// How many cells up a boat that splashes into a water column looks for the surface.
const WATER_SEARCH_LIMIT: i32 = 256;

/// The seat height above a vehicle's feet, for vehicles with one seat in the middle.
pub fn passenger_attachment(entity_type: &str) -> Option<f64> {
    let name = entity_type
        .strip_prefix("minecraft:")
        .unwrap_or(entity_type);
    if name.ends_with("_boat") || name.ends_with("_raft") || name.contains("minecart") {
        return Some(f64::from(BOAT_HEIGHT / 3.0));
    }
    None
}

/// The seat of the passenger at `index` of `count` in a boat or raft: height over its feet and
/// distance along its heading (`1.21.11-ride-finish` `raft`, `chest_boat`, `boat_second`).
pub fn boat_seat(entity_type: &str, index: usize, count: usize) -> (f32, f64) {
    let name = entity_type
        .strip_prefix("minecraft:")
        .unwrap_or(entity_type);
    let up = if name.ends_with("_raft") {
        BOAT_HEIGHT * 0.888_888_9
    } else {
        BOAT_HEIGHT / 3.0
    };
    let forward: f32 = if count > 1 {
        if index == 0 { 0.2 } else { -0.6 }
    } else if name.contains("_chest_") {
        0.15
    } else {
        0.0
    };
    (up, f64::from(forward))
}

/// How far along x and z a seat `forward` of and `side`ways from a mount turned to `yaw` is.
pub fn seat_offset(yaw: f32, forward: f64, side: f64) -> (f64, f64) {
    let rad = -yaw * DEG_TO_RAD;
    let (sin, cos) = (f64::from(sin(rad)), f64::from(cos(rad)));
    (side * cos + forward * sin, forward * cos - side * sin)
}

/// Where a rider's feet are on a boat at `position` turned to `yaw`.
pub fn boat_seat_position(position: [f64; 3], yaw: f32, (up, forward): (f32, f64)) -> [f64; 3] {
    let [x, y, z] = position;
    let (dx, dz) = seat_offset(yaw, forward, 0.0);
    [x + dx, y + f64::from(up) - PLAYER_RIDING_OFFSET, z + dz]
}

/// Whether the rider steers this vehicle on the client (and sends Move Vehicle).
pub fn is_boat(entity_type: &str) -> bool {
    let name = entity_type
        .strip_prefix("minecraft:")
        .unwrap_or(entity_type);
    name.ends_with("_boat") || name.ends_with("_raft")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoatStatus {
    InWater,
    UnderWater,
    UnderFlowingWater,
    OnLand,
    InAir,
}

/// The steps a vehicle still has to walk toward the place the server last gave it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    target: [f64; 3],
    yaw: Option<f32>,
    steps: u32,
    stepped: Option<[f64; 3]>,
    stepped_yaw: f32,
}

impl Glide {
    pub const NONE: Self = Self {
        target: [0.0; 3],
        yaw: None,
        steps: 0,
        stepped: None,
        stepped_yaw: 0.0,
    };

    pub fn new(target: [f64; 3], steps: u32) -> Self {
        Self {
            target,
            yaw: None,
            steps,
            stepped: None,
            stepped_yaw: 0.0,
        }
    }

    /// The same walk turning toward `yaw` on the way.
    pub fn turning(mut self, yaw: f32) -> Self {
        self.yaw = Some(yaw);
        self
    }

    /// One step toward the target. What the vehicle moved on its own since the last step
    /// moves the target first.
    pub fn step(&mut self, position: &mut [f64; 3], yaw: &mut f32) {
        if self.steps == 0 {
            return;
        }
        if let Some(stepped) = self.stepped {
            for (target, (now, was)) in self.target.iter_mut().zip(position.iter().zip(stepped)) {
                *target += now - was;
            }
            if let Some(to) = &mut self.yaw {
                *to += wrap_degrees_f32(*yaw - self.stepped_yaw);
            }
        }
        let delta = 1.0 / f64::from(self.steps);
        for (p, t) in position.iter_mut().zip(self.target) {
            *p += delta * (t - *p);
        }
        if let Some(to) = self.yaw {
            *yaw += wrap_degrees_f32(to - *yaw) / self.steps as f32;
        }
        self.steps -= 1;
        self.stepped = Some(*position);
        self.stepped_yaw = *yaw;
    }

    pub fn active(&self) -> bool {
        self.steps > 0
    }

    /// The place reported to the server: the target while the walk is unfinished.
    pub fn reported(&self, position: [f64; 3]) -> [f64; 3] {
        if self.active() { self.target } else { position }
    }

    pub fn reported_yaw(&self, yaw: f32) -> f32 {
        match self.yaw {
            Some(to) if self.active() => to,
            _ => yaw,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Boat {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    /// Turn speed in degrees per tick; the rider turns with it.
    pub delta_rotation: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    /// `None` until the first tick: a boat that just appeared never splashes down.
    pub status: Option<BoatStatus>,
    /// The walk the boat still has to finish toward the place the server gave it before the
    /// rider sat down.
    pub glide: Glide,
    /// The rider's seat: height over the boat's feet and distance along its heading.
    seat: (f32, f64),
    /// What a block the boat is stuck in leaves of the next move.
    stuck: Option<[f64; 3]>,
    water_level: f64,
    land_friction: f32,
    /// The rider's keys from the previous tick; the boat ticks before its rider.
    keys: Input,
    boxes: Vec<Aabb>,
}

impl Boat {
    pub fn new(position: [f64; 3], yaw: f32) -> Self {
        Self {
            position,
            velocity: [0.0; 3],
            yaw,
            pitch: 0.0,
            delta_rotation: 0.0,
            on_ground: false,
            horizontal_collision: false,
            status: None,
            glide: Glide::NONE,
            seat: (BOAT_HEIGHT / 3.0, 0.0),
            stuck: None,
            water_level: 0.0,
            land_friction: 0.0,
            keys: Input::default(),
            boxes: Vec::new(),
        }
    }

    /// Sets the status from the current surroundings without moving, for a boat that was
    /// already there (a recording that starts mid-ride).
    pub fn settle(&mut self, world: &impl CollisionWorld) {
        self.status = Some(self.read_status(world));
    }

    pub fn aabb(&self) -> Aabb {
        let [x, y, z] = self.position;
        Aabb::from_feet(x, y, z, BOAT_WIDTH, BOAT_HEIGHT)
    }

    /// The rider's keys, read when the boat ticks next.
    pub fn set_keys(&mut self, input: Input) {
        self.keys = input;
    }

    pub fn set_seat(&mut self, seat: (f32, f64)) {
        self.seat = seat;
    }

    /// Where the rider's feet go.
    pub fn rider_position(&self) -> [f64; 3] {
        boat_seat_position(self.position, self.yaw, self.seat)
    }

    /// A floating boat keeps its rider out of the water; a sunken one does not.
    pub fn keeps_rider_dry(&self) -> bool {
        !matches!(
            self.status,
            Some(BoatStatus::UnderWater | BoatStatus::UnderFlowingWater)
        )
    }

    pub fn report(&self) -> String {
        format!(
            "boat pos {:?} vel {:?} yaw {} on_ground {} status {:?} water_level {} turn {}",
            self.position,
            self.velocity,
            self.yaw,
            self.on_ground,
            self.status,
            self.water_level,
            self.delta_rotation
        )
    }

    pub fn move_packet(&self) -> MoveVehicle {
        MoveVehicle {
            position: self.glide.reported(self.position),
            yaw: self.glide.reported_yaw(self.yaw),
            pitch: self.pitch,
            on_ground: self.on_ground,
        }
    }

    /// One tick of a boat its rider steers; returns the paddle packet sent every tick.
    pub fn tick(&mut self, world: &impl CollisionWorld) -> SteerBoat {
        let previous = self.status;
        let status = self.read_status(world);
        self.status = Some(status);
        // Not on the tick it splashes down (`boat_flow`).
        let splashes = previous == Some(BoatStatus::InAir)
            && !matches!(status, BoatStatus::InAir | BoatStatus::OnLand);
        if !splashes {
            self.push_by_fluid(world);
        }
        self.glide.step(&mut self.position, &mut self.yaw);
        self.float(previous, status, world);
        let paddles = self.steer();
        self.travel(world);
        for _ in 0..2 {
            self.touch_blocks(world);
        }
        paddles
    }

    /// A current pushes the boat like any other entity that is not a player.
    fn push_by_fluid(&mut self, world: &impl CollisionWorld) {
        let (_, flow) = water_touch(world, &self.aabb());
        if flow == [0.0; 3] {
            return;
        }
        let mut push = flow.map(|part| part * FLOW_PUSH);
        let still = self.velocity[0].abs() < 0.003 && self.velocity[2].abs() < 0.003;
        let length = (push[0] * push[0] + push[1] * push[1] + push[2] * push[2]).sqrt();
        if still && length < SMALLEST_PUSH {
            push = push.map(|part| part / length * SMALLEST_PUSH);
        }
        for (v, p) in self.velocity.iter_mut().zip(push) {
            *v += p;
        }
    }

    /// What the blocks the boat overlaps do to it: cobwebs hold it, bubble columns lift and
    /// sink it.
    fn touch_blocks(&mut self, world: &impl CollisionWorld) {
        let b = self.aabb();
        let cells = |low: f64, high: f64| floor_double(low + 1.0e-5)..=floor_double(high - 1.0e-5);
        for x in cells(b.min_x, b.max_x) {
            for y in cells(b.min_y, b.max_y) {
                for z in cells(b.min_z, b.max_z) {
                    let kind = world.block_physics(x, y, z).kind;
                    match kind {
                        BlockKind::Cobweb => {
                            self.stuck = Some([0.25, f64::from(0.05f32), 0.25]);
                        }
                        BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown => {
                            let above = world.block_physics(x, y + 1, z).kind;
                            if matches!(above, BlockKind::Air | BlockKind::Passable) {
                                continue;
                            }
                            self.velocity[1] = if kind == BlockKind::BubbleColumnUp {
                                (self.velocity[1] + 0.06).min(0.7)
                            } else {
                                (self.velocity[1] - 0.03).max(-0.3)
                            };
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// The column of the block that carries the boat: of those under its bottom, the one
    /// whose middle is nearest. A boat half over an edge keeps standing on the higher block,
    /// so what that block does counts and not the one under its middle; on the tick it
    /// leaves an edge, what was under it where it came from still counts (`boat_soul`,
    /// `boat_honey`).
    fn support(&mut self, world: &impl CollisionWorld, (dx, dz): (f64, f64)) -> (i32, i32) {
        let [px, _, pz] = self.position;
        let here = (floor_double(px), floor_double(pz));
        if !self.on_ground {
            return here;
        }
        let b = self.aabb();
        let slice = Aabb::new(
            b.min_x,
            b.min_y - 1.0e-6,
            b.min_z,
            b.max_x,
            b.min_y,
            b.max_z,
        );
        let before = Aabb::new(
            slice.min_x - dx,
            slice.min_y,
            slice.min_z - dz,
            slice.max_x - dx,
            slice.max_y,
            slice.max_z - dz,
        );
        self.nearest_block(world, &slice)
            .or_else(|| self.nearest_block(world, &before))
            .unwrap_or(here)
    }

    fn nearest_block(&mut self, world: &impl CollisionWorld, slice: &Aabb) -> Option<(i32, i32)> {
        let [px, py, pz] = self.position;
        let mut best = None;
        let mut nearest = f64::MAX;
        for x in floor_double(slice.min_x)..=floor_double(slice.max_x) {
            for y in floor_double(slice.min_y) - 1..=floor_double(slice.max_y) {
                for z in floor_double(slice.min_z)..=floor_double(slice.max_z) {
                    self.boxes.clear();
                    world.block_boxes(x, y, z, &mut self.boxes);
                    if !self.boxes.iter().any(|block| block.intersects(slice)) {
                        continue;
                    }
                    let [dx, dy, dz] = [
                        f64::from(x) + 0.5 - px,
                        f64::from(y) + 0.5 - py,
                        f64::from(z) + 0.5 - pz,
                    ];
                    let far = dx * dx + dy * dy + dz * dz;
                    if far < nearest {
                        nearest = far;
                        best = Some((x, z));
                    }
                }
            }
        }
        best
    }

    fn on_slime(&self, world: &impl CollisionWorld, (x, z): (i32, i32)) -> bool {
        let y = floor_double(self.position[1] - f64::from(0.2f32));
        world.block_physics(x, y, z).kind == BlockKind::Slime
    }

    /// The speed factor of the block at the boat's feet, or of the one that carries it.
    fn speed_factor(&self, world: &impl CollisionWorld, (sx, sz): (i32, i32)) -> f32 {
        let [x, y, z] = self.position;
        let here = world.block_physics(floor_double(x), floor_double(y), floor_double(z));
        if here.speed_factor != 1.0 || here.is_liquid() {
            here.speed_factor
        } else {
            world
                .block_physics(sx, floor_double(y - 0.500001), sz)
                .speed_factor
        }
    }

    fn read_status(&mut self, world: &impl CollisionWorld) -> BoatStatus {
        if let Some(status) = self.under_water(world) {
            self.water_level = self.aabb().max_y;
            return status;
        }
        if self.in_water(world) {
            return BoatStatus::InWater;
        }
        let friction = self.ground_friction(world);
        if friction > 0.0 {
            self.land_friction = friction;
            BoatStatus::OnLand
        } else {
            BoatStatus::InAir
        }
    }

    fn float(
        &mut self,
        previous: Option<BoatStatus>,
        status: BoatStatus,
        world: &impl CollisionWorld,
    ) {
        let mut lift = -GRAVITY;
        let mut buoyancy = 0.0;
        if previous == Some(BoatStatus::InAir)
            && status != BoatStatus::InAir
            && status != BoatStatus::OnLand
        {
            self.position[1] = self.water_level_above(world) - f64::from(BOAT_HEIGHT) + SPLASH_LIFT;
            self.velocity[1] = 0.0;
            self.status = Some(BoatStatus::InWater);
            return;
        }
        let friction = match status {
            BoatStatus::InWater => {
                buoyancy = (self.water_level - self.position[1]) / f64::from(BOAT_HEIGHT);
                WATER_FRICTION
            }
            BoatStatus::UnderFlowingWater => {
                lift = UNDER_FLOWING_SINK;
                WATER_FRICTION
            }
            BoatStatus::UnderWater => {
                buoyancy = UNDER_WATER_LIFT;
                UNDER_WATER_FRICTION
            }
            BoatStatus::InAir => AIR_FRICTION,
            BoatStatus::OnLand => self.land_friction,
        };
        let f = f64::from(friction);
        self.velocity = [
            self.velocity[0] * f,
            self.velocity[1] + lift,
            self.velocity[2] * f,
        ];
        self.delta_rotation *= friction;
        if buoyancy > 0.0 {
            self.velocity[1] = (self.velocity[1] + buoyancy * BUOYANCY) * BUOYANCY_DAMPING;
        }
    }

    fn steer(&mut self) -> SteerBoat {
        let keys = self.keys;
        let mut push = 0.0f32;
        if keys.left {
            self.delta_rotation -= 1.0;
        }
        if keys.right {
            self.delta_rotation += 1.0;
        }
        if keys.right != keys.left && !keys.forward && !keys.backward {
            push += PADDLE_TURN_PUSH;
        }
        self.yaw += self.delta_rotation;
        if keys.forward {
            push += PADDLE_FORWARD;
        }
        if keys.backward {
            push -= PADDLE_BACK;
        }
        let rad = self.yaw * DEG_TO_RAD;
        self.velocity[0] += f64::from(sin(-rad) * push);
        self.velocity[2] += f64::from(cos(rad) * push);
        SteerBoat {
            // Turning left rows with the right paddle and the other way round.
            left_paddle: keys.right && !keys.left || keys.forward,
            right_paddle: keys.left && !keys.right || keys.forward,
        }
    }

    fn travel(&mut self, world: &impl CollisionWorld) {
        let [mut dx, mut dy, mut dz] = self.velocity;
        if let Some([sx, sy, sz]) = self.stuck.take() {
            (dx, dy, dz) = (dx * sx, dy * sy, dz * sz);
            self.velocity = [0.0; 3];
        }
        let start = self.aabb();
        // With nothing in the way the move goes through whole, even a move shorter than the
        // collision epsilon (which a nearby box would round to zero).
        let res = if self.anything_in(&start.expand_towards(dx, dy, dz), world) {
            collide_swept(&start, dx, dy, dz, 0.0, false, world)
        } else {
            CollisionResult {
                dx,
                dy,
                dz,
                collided_x: false,
                collided_y: false,
                collided_z: false,
                horizontal_collision: false,
            }
        };
        let moved = res.dx * res.dx + res.dy * res.dy + res.dz * res.dz;
        let wanted = dx * dx + dy * dy + dz * dz;
        if moved > MIN_MOVE_SQ || wanted - moved < MIN_MOVE_SQ {
            self.position[0] += res.dx;
            self.position[1] += res.dy;
            self.position[2] += res.dz;
        }
        // Any change counts as blocked, even a move shorter than the collision epsilon that a
        // nearby box rounded to zero (pinned at the wall in `ride_boat_turn`).
        let (blocked_x, blocked_y, blocked_z) = (res.dx != dx, res.dy != dy, res.dz != dz);
        self.horizontal_collision = blocked_x || blocked_z;
        self.on_ground = blocked_y && dy < 0.0;
        let support = self.support(world, (res.dx, res.dz));
        // A blocked axis is multiplied by zero, so a falling boat keeps a negative zero.
        if blocked_x {
            self.velocity[0] *= 0.0;
        }
        if blocked_y {
            let fall = self.velocity[1];
            self.velocity[1] *= 0.0;
            if fall < 0.0 && self.on_slime(world, support) {
                self.velocity[1] = -fall * SLIME_BOUNCE;
            }
        }
        if blocked_z {
            self.velocity[2] *= 0.0;
        }
        // Walking on slime drags, the harder the less it bounces (`boat_slime`).
        let rise = self.velocity[1].abs();
        if self.on_ground && rise < 0.1 && self.on_slime(world, support) {
            let drag = 0.4 + rise * 0.2;
            self.velocity[0] *= drag;
            self.velocity[2] *= drag;
        }
        let factor = f64::from(self.speed_factor(world, support));
        self.velocity[0] *= factor;
        self.velocity[2] *= factor;
    }

    fn anything_in(&mut self, area: &Aabb, world: &impl CollisionWorld) -> bool {
        self.boxes.clear();
        for x in floor_double(area.min_x - COLLISION_EPSILON) - 1
            ..=floor_double(area.max_x + COLLISION_EPSILON) + 1
        {
            for y in floor_double(area.min_y - COLLISION_EPSILON) - 1
                ..=floor_double(area.max_y + COLLISION_EPSILON) + 1
            {
                for z in floor_double(area.min_z - COLLISION_EPSILON) - 1
                    ..=floor_double(area.max_z + COLLISION_EPSILON) + 1
                {
                    world.block_boxes(x, y, z, &mut self.boxes);
                }
            }
        }
        self.boxes.iter().any(|b| b.intersects(area))
    }

    /// The water surface the boat floats on, from the cells under its bottom.
    fn in_water(&mut self, world: &impl CollisionWorld) -> bool {
        let b = self.aabb();
        let mut found = false;
        self.water_level = f64::MIN;
        for x in floor_double(b.min_x)..ceil_double(b.max_x) {
            for y in floor_double(b.min_y)..ceil_double(b.min_y + 0.001) {
                for z in floor_double(b.min_z)..ceil_double(b.max_z) {
                    if let Some(height) = water_height(world, x, y, z) {
                        let top = f64::from(y as f32 + height);
                        self.water_level = self.water_level.max(top);
                        found |= b.min_y < top;
                    }
                }
            }
        }
        found
    }

    fn under_water(&self, world: &impl CollisionWorld) -> Option<BoatStatus> {
        let b = self.aabb();
        let top = b.max_y + 0.001;
        let mut covered = false;
        for x in floor_double(b.min_x)..ceil_double(b.max_x) {
            for y in floor_double(b.max_y)..ceil_double(top) {
                for z in floor_double(b.min_z)..ceil_double(b.max_z) {
                    if let Some(height) = water_height(world, x, y, z)
                        && top < f64::from(y as f32 + height)
                    {
                        covered = true;
                    }
                }
            }
        }
        covered.then_some(BoatStatus::UnderWater)
    }

    /// The first water surface at or above the boat's top, searched up the column of cells
    /// it covers.
    fn water_level_above(&self, world: &impl CollisionWorld) -> f64 {
        let b = self.aabb();
        let start = floor_double(b.max_y);
        for y in start..start.saturating_add(WATER_SEARCH_LIMIT) {
            let mut height = 0.0f32;
            for x in floor_double(b.min_x)..ceil_double(b.max_x) {
                for z in floor_double(b.min_z)..ceil_double(b.max_z) {
                    if let Some(h) = water_height(world, x, y, z) {
                        height = height.max(h);
                    }
                    if height >= 1.0 {
                        break;
                    }
                }
            }
            if height < 1.0 {
                return f64::from(y as f32 + height);
            }
        }
        f64::from(start.saturating_add(WATER_SEARCH_LIMIT))
    }

    /// The mean friction of the blocks under the boat, 0 when it touches none.
    fn ground_friction(&mut self, world: &impl CollisionWorld) -> f32 {
        let b = self.aabb();
        let slice = Aabb::new(b.min_x, b.min_y - 0.001, b.min_z, b.max_x, b.min_y, b.max_z);
        let x0 = floor_double(slice.min_x) - 1;
        let x1 = ceil_double(slice.max_x) + 1;
        let y0 = floor_double(slice.min_y) - 1;
        let y1 = ceil_double(slice.max_y) + 1;
        let z0 = floor_double(slice.min_z) - 1;
        let z1 = ceil_double(slice.max_z) + 1;
        let mut total = 0.0f32;
        let mut count = 0u32;
        for x in x0..x1 {
            for z in z0..z1 {
                let edges = u8::from(x == x0 || x == x1 - 1) + u8::from(z == z0 || z == z1 - 1);
                if edges == 2 {
                    continue;
                }
                for y in y0..y1 {
                    if edges > 0 && (y == y0 || y == y1 - 1) {
                        continue;
                    }
                    self.boxes.clear();
                    world.block_boxes(x, y, z, &mut self.boxes);
                    let touches = self.boxes.iter().any(|b| {
                        b.max_x - COLLISION_EPSILON > slice.min_x
                            && b.min_x + COLLISION_EPSILON < slice.max_x
                            && b.max_y > slice.min_y
                            && b.min_y < slice.max_y
                            && b.max_z - COLLISION_EPSILON > slice.min_z
                            && b.min_z + COLLISION_EPSILON < slice.max_z
                    });
                    if touches {
                        total += world.block_physics(x, y, z).friction;
                        count += 1;
                    }
                }
            }
        }
        if count == 0 {
            0.0
        } else {
            total / count as f32
        }
    }
}

/// The water surface height in a cell (1 when the cell above holds water too), or `None`.
fn water_height(world: &impl CollisionWorld, x: i32, y: i32, z: i32) -> Option<f32> {
    let kind = world.block_physics(x, y, z).kind;
    if !matches!(
        kind,
        BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
    ) {
        return None;
    }
    let above = world.block_physics(x, y + 1, z).kind;
    let covered = matches!(
        above,
        BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
    );
    Some(if covered { 1.0 } else { WATER_TOP })
}

/// Turns the rider with the boat and keeps the look within 105 degrees of its heading.
pub fn turn_with_boat(rider_yaw: f32, boat: &Boat) -> f32 {
    clamp_to_boat(rider_yaw + boat.delta_rotation, boat.yaw)
}

/// Keeps the look within 105 degrees of the boat's heading.
pub fn clamp_to_boat(yaw: f32, boat_yaw: f32) -> f32 {
    let off = wrap_degrees_f32(yaw - boat_yaw);
    let limited = off.clamp(-BOAT_LOOK_LIMIT, BOAT_LOOK_LIMIT);
    // Added then taken away in this order, which rounds even when nothing was clamped.
    yaw + limited - off
}
