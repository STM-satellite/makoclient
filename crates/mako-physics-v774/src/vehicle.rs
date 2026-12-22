//! Vehicles the local player rides in 1.21.11.
//!
//! The rider steers a boat on the client: the boat moves here and its position goes to the
//! server in Move Vehicle every tick. Minecarts and mobs the player cannot steer follow the
//! server, and the rider only sits on them. Every constant below is pinned by the recordings
//! in `crates/mako-difftest/traces/1.21.11-ride`.

use mako_protocol::v774::play::serverbound::{MoveVehicle, SteerBoat};

use crate::aabb::{Aabb, COLLISION_EPSILON};
use crate::collision::{CollisionResult, CollisionWorld, collide_swept};
use crate::math::{ceil_double, cos, floor_double, sin, wrap_degrees_f32};
use crate::player::Input;

const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0;

pub const BOAT_WIDTH: f32 = 1.375;
pub const BOAT_HEIGHT: f32 = 0.5625;

/// Where a player's feet sit below the seat a vehicle offers (the player's vehicle attachment).
pub const PLAYER_RIDING_OFFSET: f64 = 0.6;

/// How far the rider may look away from the boat's heading, either way.
const BOAT_LOOK_LIMIT: f32 = 105.0;

const GRAVITY: f64 = 0.04;
const BUOYANCY: f64 = 0.04 / 0.65;
const BUOYANCY_DAMPING: f64 = 0.75;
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

    /// Where the rider's feet go: the seat in the middle of the boat.
    pub fn rider_position(&self) -> [f64; 3] {
        let [x, y, z] = self.position;
        [
            x,
            y + f64::from(BOAT_HEIGHT / 3.0) - PLAYER_RIDING_OFFSET,
            z,
        ]
    }

    /// A floating boat keeps its rider out of the water; a sunken one does not.
    pub fn keeps_rider_dry(&self) -> bool {
        !matches!(
            self.status,
            Some(BoatStatus::UnderWater | BoatStatus::UnderFlowingWater)
        )
    }

    pub fn move_packet(&self) -> MoveVehicle {
        MoveVehicle {
            position: self.position,
            yaw: self.yaw,
            pitch: self.pitch,
            on_ground: self.on_ground,
        }
    }

    /// One tick of a boat its rider steers; returns the paddle packet sent every tick.
    pub fn tick(&mut self, world: &impl CollisionWorld) -> SteerBoat {
        let previous = self.status;
        let status = self.read_status(world);
        self.status = Some(status);
        self.float(previous, status, world);
        let paddles = self.steer();
        self.travel(world);
        paddles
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
        let [dx, dy, dz] = self.velocity;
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
        // A blocked axis is multiplied by zero, so a falling boat keeps a negative zero.
        if blocked_x {
            self.velocity[0] *= 0.0;
        }
        if blocked_y {
            self.velocity[1] *= 0.0;
        }
        if blocked_z {
            self.velocity[2] *= 0.0;
        }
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
    if !world.has_water(x, y, z) {
        return None;
    }
    let covered = world.has_water(x, y + 1, z);
    Some(if covered { 1.0 } else { WATER_TOP })
}

/// Turns the rider with the boat and keeps the look within 105 degrees of its heading.
pub fn turn_with_boat(rider_yaw: f32, boat: &Boat) -> f32 {
    let yaw = rider_yaw + boat.delta_rotation;
    let off = wrap_degrees_f32(yaw - boat.yaw);
    let limited = off.clamp(-BOAT_LOOK_LIMIT, BOAT_LOOK_LIMIT);
    // Added then taken away in this order, which rounds even when nothing was clamped.
    yaw + limited - off
}
