//! Client-side flight of 1.21.11 projectiles between server updates.
//!
//! The server sends a projectile's position only every few ticks, so the
//! client moves it on its own in between: gravity, drag, water drag and a
//! block trace, then blends in each server position over a few ticks. The
//! server stays the authority: it removes projectiles, says when an arrow or
//! trident is in the ground (entity metadata) and when a loyalty trident
//! flies back through blocks (the no-clip flag).
//!
//! Constants, all from the Minecraft Wiki (black-box documentation, no game
//! code):
//! - "Entity", motion table: arrows and tridents fall 0.05 blocks/tick² with
//!   drag 0.99 applied before gravity (terminal velocity 5.00 = 0.05 / 0.01);
//!   eggs, snowballs and ender pearls fall 0.03 with drag 0.99 and tick
//!   "acceleration, drag, position" since 1.21.2.
//! - "Arrow": velocity times 0.6 in water; a block hit moves the arrow back from
//!   the hit point and it sticks (`inGround`): 0.05 on each axis it moves along,
//!   against the sign of its motion (measured on 1.21.11, `projectiles_1211`).
//! - "Trident": a thrown trident does not slow down in water.
//! - "Java Edition protocol/Entity metadata": Abstract Arrow index 8 flags
//!   (0x01 critical, 0x02 no-clip, used by returning loyalty tridents),
//!   index 10 in ground; Thrown Trident index 11 loyalty level, 12 glint.
//! - Loyalty return (the brief's numbers, confirmed against the real client
//!   in `1.21.11-trident`): once a loyalty trident has hit something (it sat
//!   in the ground more than [`RETURN_GROUND_TICKS`] ticks, or the server set
//!   the no-clip flag) and its owner is in the world, each tick it goes
//!   no-clip, its position rises by `(owner eye y - y) * 0.015 * loyalty`
//!   and its velocity becomes `velocity * 0.95 + unit(to eye) * 0.05 *
//!   loyalty` (the direction taken before the lift); then the ordinary flight
//!   runs without a block trace and without gravity (no-clip), drag 0.99.

use crate::aabb::Aabb;
use crate::collision::{BlockKind, CollisionWorld};
use crate::math::floor_double;
use crate::player::{fluid_height_of, fluid_in, water_flow};
use crate::raycast::raycast_block_in;

const ARROW_GRAVITY: f64 = 0.05;
const THROWN_GRAVITY: f64 = 0.03;
/// Minecraft Wiki "Entity", motion table: thrown potions 0.05, bottle o' enchanting 0.07.
const POTION_GRAVITY: f64 = 0.05;
const EXPERIENCE_BOTTLE_GRAVITY: f64 = 0.07;
/// The drags are single precision numbers in the real client: 0.99 as an f32 differs from 0.99 by
/// 9.5e-9, which is 2.5e-8 blocks a tick at arrow speed and the whole drift the 1.21.11
/// recordings showed over a 40 tick flight (`projectiles_1211`: 4e-6 blocks with f64 0.99,
/// 1e-9 with the f32 value).
const DRAG: f64 = 0.99_f32 as f64;
const ARROW_WATER_DRAG: f64 = 0.6_f32 as f64;
/// Thrown items in water: 0.8 in the 1.8.9 recordings (`1.8.9-projectiles`, `snowball_water`) and
/// on 1.21.11 (`1.21.11-projectiles` `water_mix`: snowball and potion, 0.8000000119 every tick).
const THROWN_WATER_DRAG: f64 = 0.8_f32 as f64;
/// The push of water flowing under a projectile, per tick along the unit flow (measured on 1.21.11:
/// `-0.014` on z, exactly, on the tick a snowball, a potion and an arrow met flowing water,
/// `projectiles_1211`).
pub(crate) const FLOW_PUSH: f64 = 0.014;
const STICK_BACK_OFF: f64 = 0.05;
/// A loyalty trident starts back once it sat in the ground more than this many ticks.
pub const RETURN_GROUND_TICKS: u32 = 4;
/// Per-loyalty-level share of the height gap added to the position each return tick.
const RETURN_LIFT: f64 = 0.015;
/// Per-loyalty-level pull towards the owner's eyes each return tick, and the old velocity's share.
const RETURN_PULL: f64 = 0.05;
const RETURN_KEEP: f64 = 0.95;
/// Ticks an arrow quivers after it sticks (the 1.8.9 recordings).
pub const SHAKE_TICKS: u32 = 7;
/// Share of the turn towards the flight direction per tick (visual only).
const ROTATION_FOLLOW: f32 = 0.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectileKind {
    /// Arrows and spectral arrows.
    Arrow,
    Trident,
    /// Snowballs, eggs and ender pearls: drawn as their item.
    Thrown,
    /// Splash and lingering potions (gravity 0.05).
    Potion,
    /// Bottle o' enchanting (gravity 0.07).
    ExperienceBottle,
}

impl ProjectileKind {
    /// The kind of an entity type id such as `minecraft:arrow`.
    pub fn of_entity(name: &str) -> Option<Self> {
        Some(match name.strip_prefix("minecraft:").unwrap_or(name) {
            "arrow" | "spectral_arrow" => Self::Arrow,
            "trident" => Self::Trident,
            "snowball" | "egg" | "ender_pearl" => Self::Thrown,
            "splash_potion" | "lingering_potion" => Self::Potion,
            "experience_bottle" => Self::ExperienceBottle,
            _ => return None,
        })
    }

    /// Drawn as its item sprite rather than a model.
    pub fn is_item(self) -> bool {
        matches!(self, Self::Thrown | Self::Potion | Self::ExperienceBottle)
    }

    fn gravity(self) -> f64 {
        match self {
            Self::Arrow | Self::Trident => ARROW_GRAVITY,
            Self::Thrown => THROWN_GRAVITY,
            Self::Potion => POTION_GRAVITY,
            Self::ExperienceBottle => EXPERIENCE_BOTTLE_GRAVITY,
        }
    }

    fn water_drag(self) -> f64 {
        match self {
            Self::Arrow => ARROW_WATER_DRAG,
            Self::Trident => DRAG,
            Self::Thrown | Self::Potion | Self::ExperienceBottle => THROWN_WATER_DRAG,
        }
    }

    /// Side of the square hitbox: 0.5 for arrows and tridents, 0.25 for thrown items (the
    /// recorded `bb_width` and `bb_height`).
    fn size(self) -> f64 {
        match self {
            Self::Arrow | Self::Trident => 0.5,
            Self::Thrown | Self::Potion | Self::ExperienceBottle => 0.25,
        }
    }

    /// Arrows and tridents stick in blocks; thrown items break on the
    /// server, so the client only stops them at the wall.
    pub fn sticks(self) -> bool {
        matches!(self, Self::Arrow | Self::Trident)
    }
}

/// What the server last said about a projectile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ServerState {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    /// Entity metadata "in ground" (arrows and tridents).
    pub in_ground: bool,
    /// Entity metadata no-clip flag (a returning loyalty trident).
    pub no_clip: bool,
    /// Entity metadata no-gravity flag (index 5).
    pub no_gravity: bool,
    /// Thrown trident metadata index 11: the loyalty level (0 for none), fixed at spawn.
    pub loyalty: u8,
}

impl ServerState {
    fn is_finite(&self) -> bool {
        self.position
            .iter()
            .chain(&self.velocity)
            .all(|v| v.is_finite())
    }
}

/// One projectile's interpolated pose for a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectilePose {
    pub position: [f64; 3],
    /// Degrees, `atan2(dx, dz)`: 0 flies towards +Z, 90 towards +X.
    pub yaw: f32,
    /// Degrees, positive flies up.
    pub pitch: f32,
    /// Remaining quiver ticks after sticking (fractional).
    pub shake: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Projectile {
    kind: ProjectileKind,
    pos: [f64; 3],
    prev: [f64; 3],
    velocity: [f64; 3],
    yaw: f32,
    pitch: f32,
    prev_yaw: f32,
    prev_pitch: f32,
    /// Server position still to blend in, and the ticks left to do it.
    stuck: bool,
    /// A thrown item that reached a wall: it waits there for its removal.
    stopped: bool,
    no_clip: bool,
    no_gravity: bool,
    shake: u32,
    seen: ServerState,
    /// Loyalty level of a trident, 0 for none.
    loyalty: u8,
    /// Ticks the projectile has sat in the ground (counts while stuck).
    ground_ticks: u32,
    /// A loyalty trident has started back.
    returning: bool,
    /// The return sound has not been taken yet.
    return_sound: bool,
    /// Whether the box touched water at the end of the last step (set after each move, so
    /// the drag of the next tick follows it); `None` until the first step decides it.
    wet: Option<bool>,
}

/// The flight direction of a velocity as yaw and pitch in degrees.
pub fn motion_angles(v: [f64; 3]) -> (f32, f32) {
    let horizontal = (v[0] * v[0] + v[2] * v[2]).sqrt();
    (
        v[0].atan2(v[2]).to_degrees() as f32,
        v[1].atan2(horizontal).to_degrees() as f32,
    )
}

/// `prev` moved by whole turns to within 180 degrees of `current`, so a
/// blend between them takes the short way round.
fn unwrap_towards(mut prev: f32, current: f32) -> f32 {
    while current - prev < -180.0 {
        prev -= 360.0;
    }
    while current - prev >= 180.0 {
        prev += 360.0;
    }
    prev
}

fn length_sq(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

fn in_water(world: &impl CollisionWorld, pos: [f64; 3]) -> bool {
    let physics = world.block_physics(
        floor_double(pos[0]),
        floor_double(pos[1]),
        floor_double(pos[2]),
    );
    matches!(
        physics.kind,
        BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
    )
}

/// Whether `bounds` touches water, and the unit vector flowing water pushes it along (zero
/// when there is none): the flow of each water block the box overlaps (surface reaching the
/// feet), summed and normalised. Not a player: the real entity's push on each of 8 recorded
/// projectile ticks and on mounts in a channel was that vector times 0.014, exactly
/// (`projectiles_1211`, `riding_mobs_1211`).
pub(crate) fn water_touch(world: &impl CollisionWorld, bounds: &Aabb) -> (bool, [f64; 3]) {
    let (min_x, max_x) = (
        floor_double(bounds.min_x + 0.001),
        (bounds.max_x - 0.001).ceil() as i32,
    );
    let (min_y, max_y) = (
        floor_double(bounds.min_y + 0.001),
        (bounds.max_y - 0.001).ceil() as i32,
    );
    let (min_z, max_z) = (
        floor_double(bounds.min_z + 0.001),
        (bounds.max_z - 0.001).ceil() as i32,
    );
    let feet = bounds.min_y + 0.001;
    let mut touched = false;
    let mut push = [0.0f64; 3];
    for x in min_x..max_x {
        for y in min_y..max_y {
            for z in min_z..max_z {
                if fluid_in(world, false, x, y, z).is_empty() {
                    continue;
                }
                let top = f64::from(y as f32 + fluid_height_of(world, false, x, y, z));
                if top < feet {
                    continue;
                }
                touched = true;
                let flow = water_flow(world, false, x, y, z);
                for (sum, f) in push.iter_mut().zip(flow) {
                    *sum += f;
                }
            }
        }
    }
    let length = length_sq(push).sqrt();
    if length > 1e-5 {
        (touched, push.map(|p| p / length))
    } else {
        (touched, [0.0; 3])
    }
}

impl Projectile {
    /// A projectile as the spawn packet places it. `yaw` and `pitch` are the
    /// spawn angles, used while it does not move (a stuck arrow coming into
    /// view).
    pub fn new(kind: ProjectileKind, server: ServerState, yaw: f32, pitch: f32) -> Self {
        let (yaw, pitch) = if length_sq(server.velocity) > 1e-12 {
            motion_angles(server.velocity)
        } else {
            (yaw, pitch)
        };
        Self {
            kind,
            pos: server.position,
            prev: server.position,
            velocity: server.velocity,
            yaw,
            pitch,
            prev_yaw: yaw,
            prev_pitch: pitch,
            stuck: server.in_ground,
            stopped: false,
            no_clip: server.no_clip,
            no_gravity: server.no_gravity,
            shake: 0,
            seen: server,
            loyalty: if kind == ProjectileKind::Trident {
                server.loyalty.min(127)
            } else {
                0
            },
            ground_ticks: 0,
            returning: false,
            return_sound: false,
            wet: None,
        }
    }

    pub fn kind(&self) -> ProjectileKind {
        self.kind
    }

    pub fn position(&self) -> [f64; 3] {
        self.pos
    }

    pub fn velocity(&self) -> [f64; 3] {
        self.velocity
    }

    pub fn is_stuck(&self) -> bool {
        self.stuck
    }

    /// The trident's loyalty level, 0 for none.
    pub fn loyalty(&self) -> u8 {
        self.loyalty
    }

    /// Whether the projectile ignores blocks (the no-clip flag, or a loyalty return).
    pub fn is_no_clip(&self) -> bool {
        self.no_clip
    }

    /// True once, on the first tick of a loyalty return: the client plays the return sound.
    pub fn take_return_sound(&mut self) -> bool {
        std::mem::take(&mut self.return_sound)
    }

    /// Takes in what the server says now; only changes since the last call
    /// act. Call once per tick before [`Self::tick`].
    pub fn sync(&mut self, server: ServerState) {
        if !server.is_finite() {
            return;
        }
        let seen = self.seen;
        self.seen = server;
        if server.velocity != seen.velocity {
            self.velocity = server.velocity;
            if !server.in_ground && length_sq(server.velocity) > 1e-12 {
                self.stuck = false;
                self.stopped = false;
            }
        }
        if server.position != seen.position {
            // The server's position replaces ours at once: the real client's entity takes every
            // position sync exactly (the recorded flights of `projectiles_1211` match to 1e-9 on
            // the ticks after one, and miss by 0.5e-3 to 0.2 blocks when it is blended instead).
            self.pos = server.position;
            self.prev = server.position;
        }
        if server.in_ground != seen.in_ground {
            if server.in_ground {
                if !self.stuck && length_sq(self.velocity) > 1e-12 {
                    self.shake = SHAKE_TICKS;
                }
                self.stuck = true;
                self.velocity = [0.0; 3];
            } else {
                self.stuck = false;
            }
        }
        if server.no_clip != seen.no_clip {
            // The client starts the return on its own too, so only a change counts.
            self.no_clip = server.no_clip;
        }
        if self.kind == ProjectileKind::Trident && server.loyalty != seen.loyalty {
            self.loyalty = server.loyalty.min(127);
        }
        self.no_gravity = server.no_gravity;
    }

    /// One client tick of flight. `owner_eye` (the thrower's eye position,
    /// when the thrower is in the client world) lets a loyalty trident that
    /// hit something curve back to it; the server's updates still decide
    /// where it really is.
    pub fn tick(
        &mut self,
        world: &impl CollisionWorld,
        owner_eye: Option<[f64; 3]>,
        scratch: &mut Vec<Aabb>,
    ) {
        self.prev = self.pos;
        self.prev_yaw = self.yaw;
        self.prev_pitch = self.pitch;
        self.shake = self.shake.saturating_sub(1);
        // The count runs after the check: a trident the server put in the ground on
        // tick F starts back on tick F + 5 (`loyalty_1_wall`).
        let sat_long = self.ground_ticks > RETURN_GROUND_TICKS;
        if self.stuck {
            self.ground_ticks += 1;
        } else {
            self.ground_ticks = 0;
        }
        if self.loyalty > 0 && owner_eye.is_some() && (self.no_clip || sat_long) {
            self.no_clip = true;
            self.stuck = false;
            self.stopped = false;
            if let Some(eye) = owner_eye {
                self.steer_back(eye);
            }
        }
        if self.stuck || self.stopped {
            return;
        }
        match self.kind {
            ProjectileKind::Arrow | ProjectileKind::Trident => self.tick_arrow(world, scratch),
            ProjectileKind::Thrown | ProjectileKind::Potion | ProjectileKind::ExperienceBottle => {
                self.tick_thrown(world, scratch)
            }
        }
    }

    /// One return tick's pull towards the owner's eyes (non-finite input is ignored).
    fn steer_back(&mut self, eye: [f64; 3]) {
        if !eye.iter().all(|v| v.is_finite()) {
            return;
        }
        let level = f64::from(self.loyalty);
        if !self.returning {
            self.returning = true;
            self.return_sound = true;
        }
        // The pull points from where the trident was before this tick's lift
        // (`loyalty_3_wall`: 5e-8 blocks over 5 ticks; after the lift it is off by 4e-4).
        let to = [0, 1, 2].map(|i| eye[i] - self.pos[i]);
        self.pos[1] += (eye[1] - self.pos[1]) * RETURN_LIFT * level;
        let distance = length_sq(to).sqrt();
        if distance > 1e-7 {
            for (v, t) in self.velocity.iter_mut().zip(to) {
                *v = *v * RETURN_KEEP + t / distance * RETURN_PULL * level;
            }
        }
    }

    fn drag(&self, world: &impl CollisionWorld) -> f64 {
        if self.wet.unwrap_or_else(|| in_water(world, self.pos)) {
            self.kind.water_drag()
        } else {
            DRAG
        }
    }

    fn advance(&mut self) {
        for i in 0..3 {
            self.pos[i] += self.velocity[i];
        }
    }

    /// After a move: whether the box touches water (the next tick's drag) and the push of flowing
    /// water, which lands on the velocity after the tick's drag (see [`water_touch`]).
    fn touch_water(&mut self, world: &impl CollisionWorld) {
        let half = self.kind.size() / 2.0;
        let bounds = Aabb::new(
            self.pos[0] - half,
            self.pos[1],
            self.pos[2] - half,
            self.pos[0] + half,
            self.pos[1] + self.kind.size(),
            self.pos[2] + half,
        );
        let (touched, push) = water_touch(world, &bounds);
        self.wet = Some(touched);
        for (v, p) in self.velocity.iter_mut().zip(push) {
            *v += p * FLOW_PUSH;
        }
    }

    fn follow_motion(&mut self) {
        // A projectile in the air with no motion eases to angle zero, the
        // direction its motion gives (measured on the real client: an arrow
        // summoned with Rotation [90, 0] or [0, -30] and no motion shows
        // yaw 0 and pitch 0 30 ticks later).
        let (yaw, pitch) = if length_sq(self.velocity) < 1e-12 {
            (0.0, 0.0)
        } else {
            motion_angles(self.velocity)
        };
        self.prev_yaw = unwrap_towards(self.prev_yaw, yaw);
        self.prev_pitch = unwrap_towards(self.prev_pitch, pitch);
        self.yaw = self.prev_yaw + (yaw - self.prev_yaw) * ROTATION_FOLLOW;
        self.pitch = self.prev_pitch + (pitch - self.prev_pitch) * ROTATION_FOLLOW;
    }

    fn trace(&self, world: &impl CollisionWorld, scratch: &mut Vec<Aabb>) -> Option<[f64; 3]> {
        if length_sq(self.velocity) < 1e-12 {
            return None;
        }
        raycast_block_in(world, self.pos, self.velocity, 1.0, scratch).map(|hit| hit.hit)
    }

    fn tick_arrow(&mut self, world: &impl CollisionWorld, scratch: &mut Vec<Aabb>) {
        if self.no_clip {
            self.advance();
            self.follow_motion();
            // A no-clip trident has no gravity: the recorded return curves with 1e-9
            // error only without it (`loyalty_3_wall`).
            let drag = self.drag(world);
            self.velocity = self.velocity.map(|v| v * drag);
            return;
        }
        if let Some(hit) = self.trace(world, scratch) {
            // 0.05 back on each axis the arrow moves along, in the sign of its motion, not 0.05
            // along the motion (`projectiles_1211`: measured on 1.21.11 arrows and tridents in
            // walls and floors; an axis with no motion stays).
            let back = self.velocity.map(|v| {
                if v > 0.0 {
                    STICK_BACK_OFF
                } else if v < 0.0 {
                    -STICK_BACK_OFF
                } else {
                    0.0
                }
            });
            self.follow_motion();
            self.pos = [0, 1, 2].map(|i| hit[i] - back[i]);
            self.velocity = [0.0; 3];
            self.stuck = true;
            self.shake = SHAKE_TICKS;
            return;
        }
        self.advance();
        self.follow_motion();
        let drag = self.drag(world);
        self.velocity = self.velocity.map(|v| v * drag);
        if !self.no_gravity {
            self.velocity[1] -= self.kind.gravity();
        }
        self.touch_water(world);
    }

    fn tick_thrown(&mut self, world: &impl CollisionWorld, scratch: &mut Vec<Aabb>) {
        if !self.no_gravity {
            self.velocity[1] -= self.kind.gravity();
        }
        let drag = self.drag(world);
        self.velocity = self.velocity.map(|v| v * drag);
        if let Some(hit) = self.trace(world, scratch) {
            self.pos = hit;
            self.stopped = true;
            return;
        }
        self.advance();
        self.follow_motion();
        self.touch_water(world);
    }

    /// The pose `t` (0 to 1) of the way from the last tick to the next.
    pub fn sample(&self, t: f32) -> ProjectilePose {
        let t64 = f64::from(t);
        ProjectilePose {
            position: [0, 1, 2].map(|i| self.prev[i] + (self.pos[i] - self.prev[i]) * t64),
            yaw: self.prev_yaw + (self.yaw - self.prev_yaw) * t,
            pitch: self.prev_pitch + (self.pitch - self.prev_pitch) * t,
            shake: (self.shake as f32 - t).max(0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{BlockPhysics, push_block_boxes};

    /// Air everywhere, a stone wall at `x == wall`, water below `water_top`.
    struct TestWorld {
        wall: Option<i32>,
        water_top: i32,
    }

    impl CollisionWorld for TestWorld {
        fn block_physics(&self, x: i32, y: i32, _z: i32) -> BlockPhysics {
            if Some(x) == self.wall {
                BlockPhysics::SOLID
            } else if y < self.water_top {
                BlockPhysics {
                    kind: BlockKind::Water,
                    ..BlockPhysics::AIR
                }
            } else {
                BlockPhysics::AIR
            }
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
        }

        fn is_loaded(&self, _: i32, _: i32) -> bool {
            true
        }
    }

    const OPEN: TestWorld = TestWorld {
        wall: None,
        water_top: -1000,
    };

    fn server(position: [f64; 3], velocity: [f64; 3]) -> ServerState {
        ServerState {
            position,
            velocity,
            in_ground: false,
            no_clip: false,
            no_gravity: false,
            loyalty: 0,
        }
    }

    #[test]
    fn kinds_come_from_entity_names() {
        assert_eq!(
            ProjectileKind::of_entity("minecraft:arrow"),
            Some(ProjectileKind::Arrow)
        );
        assert_eq!(
            ProjectileKind::of_entity("minecraft:spectral_arrow"),
            Some(ProjectileKind::Arrow)
        );
        assert_eq!(
            ProjectileKind::of_entity("trident"),
            Some(ProjectileKind::Trident)
        );
        for name in ["snowball", "egg", "ender_pearl"] {
            assert_eq!(
                ProjectileKind::of_entity(name),
                Some(ProjectileKind::Thrown)
            );
        }
        assert_eq!(ProjectileKind::of_entity("minecraft:zombie"), None);
    }

    #[test]
    fn an_arrow_moves_then_drags_then_falls() {
        let mut p = Projectile::new(
            ProjectileKind::Arrow,
            server([0.5, 100.0, 0.5], [0.0, 0.0, 3.0]),
            0.0,
            0.0,
        );
        let mut scratch = Vec::new();
        p.tick(&OPEN, None, &mut scratch);
        assert_eq!(p.position(), [0.5, 100.0, 3.5]);
        let v = p.velocity();
        assert!((v[2] - 3.0 * DRAG).abs() < 1e-12);
        assert!((v[1] + ARROW_GRAVITY).abs() < 1e-12);
    }

    #[test]
    fn an_arrow_falls_towards_the_wiki_terminal_velocity() {
        let mut p = Projectile::new(
            ProjectileKind::Arrow,
            server([0.5, 100_000.0, 0.5], [0.0; 3]),
            0.0,
            0.0,
        );
        let mut scratch = Vec::new();
        for _ in 0..3000 {
            p.tick(&OPEN, None, &mut scratch);
        }
        assert!((p.velocity()[1] + 5.0).abs() < 1e-3, "{:?}", p.velocity());
    }

    #[test]
    fn a_snowball_falls_towards_the_wiki_terminal_velocity() {
        let mut p = Projectile::new(
            ProjectileKind::Thrown,
            server([0.5, 10_000.0, 0.5], [0.0; 3]),
            0.0,
            0.0,
        );
        let mut scratch = Vec::new();
        for _ in 0..3000 {
            p.tick(&OPEN, None, &mut scratch);
        }
        // Gravity before drag: 0.03 * 0.99 / 0.01 = 2.97.
        assert!((p.velocity()[1] + 2.97).abs() < 1e-3, "{:?}", p.velocity());
    }

    #[test]
    fn potions_and_bottles_fall_towards_their_wiki_terminal_velocities() {
        for (kind, terminal) in [
            (ProjectileKind::Potion, 4.95),
            (ProjectileKind::ExperienceBottle, 6.93),
        ] {
            let mut p = Projectile::new(kind, server([0.5, 100_000.0, 0.5], [0.0; 3]), 0.0, 0.0);
            let mut scratch = Vec::new();
            for _ in 0..3000 {
                p.tick(&OPEN, None, &mut scratch);
            }
            assert!(
                (p.velocity()[1] + terminal).abs() < 1e-3,
                "{kind:?} {:?}",
                p.velocity()
            );
        }
    }

    #[test]
    fn non_finite_server_state_is_ignored() {
        let mut p = Projectile::new(
            ProjectileKind::Arrow,
            server([0.5, 100.0, 0.5], [0.0, 0.0, 1.0]),
            0.0,
            0.0,
        );
        p.sync(server([f64::NAN, 100.0, 0.5], [f64::INFINITY, 1.0, 1.0]));
        assert_eq!(p.position(), [0.5, 100.0, 0.5]);
        let mut scratch = Vec::new();
        p.tick(&OPEN, None, &mut scratch);
        assert!(p.position().iter().all(|v| v.is_finite()));
    }

    #[test]
    fn water_slows_arrows_and_snowballs_but_not_tridents() {
        let water = TestWorld {
            wall: None,
            water_top: 200,
        };
        let speed_after = |kind| {
            let mut p = Projectile::new(kind, server([0.5, 100.0, 0.5], [1.0, 0.0, 0.0]), 0.0, 0.0);
            let mut scratch = Vec::new();
            p.tick(&water, None, &mut scratch);
            p.velocity()[0]
        };
        assert!((speed_after(ProjectileKind::Arrow) - 0.6).abs() < 1e-6);
        assert!((speed_after(ProjectileKind::Trident) - 0.99).abs() < 1e-6);
        assert!((speed_after(ProjectileKind::Thrown) - 0.8).abs() < 1e-6);
    }

    #[test]
    fn a_stuck_arrow_steps_back_a_twentieth_on_each_axis_of_its_motion() {
        // Measured on 1.21.11 (`projectiles_1211`): the stuck position is the hit point minus
        // 0.05 times the sign of the motion on each axis, not 0.05 along the motion.
        let wall = TestWorld {
            wall: Some(3),
            water_top: -1000,
        };
        let mut p = Projectile::new(
            ProjectileKind::Arrow,
            server([2.5, 10.5, 0.5], [1.0, -0.2, 1.0]),
            0.0,
            0.0,
        );
        let mut scratch = Vec::new();
        p.tick(&wall, None, &mut scratch);
        assert!(p.is_stuck());
        let at = p.position();
        // The hit is at x 3, 0.5 of the way: z 1.0, y 10.4.
        assert!((at[0] - 2.95).abs() < 1e-9, "{at:?}");
        assert!((at[1] - 10.45).abs() < 1e-9, "{at:?}");
        assert!((at[2] - 0.95).abs() < 1e-9, "{at:?}");
    }

    #[test]
    fn an_arrow_sticks_a_twentieth_back_from_the_wall_and_quivers() {
        let wall = TestWorld {
            wall: Some(5),
            water_top: -1000,
        };
        let mut p = Projectile::new(
            ProjectileKind::Arrow,
            server([4.0, 100.5, 0.5], [2.0, 0.0, 0.0]),
            0.0,
            0.0,
        );
        let mut scratch = Vec::new();
        p.tick(&wall, None, &mut scratch);
        assert!(p.is_stuck());
        assert!((p.position()[0] - (5.0 - STICK_BACK_OFF)).abs() < 1e-9);
        assert_eq!(p.velocity(), [0.0; 3]);
        assert_eq!(p.sample(0.0).shake, SHAKE_TICKS as f32);
        let at = p.position();
        for _ in 0..20 {
            p.tick(&wall, None, &mut scratch);
        }
        assert_eq!(p.position(), at, "a stuck arrow stays put");
        assert_eq!(p.sample(0.0).shake, 0.0);
        assert!(
            (p.sample(0.0).yaw - 90.0).abs() < 1e-3,
            "it points along +X"
        );
    }

    #[test]
    fn a_motionless_arrow_in_the_air_eases_to_angle_zero_unless_stuck() {
        let mut still = server([0.5, 100.5, 0.5], [0.0; 3]);
        still.no_gravity = true;
        let mut p = Projectile::new(ProjectileKind::Arrow, still, 90.0, -30.0);
        assert_eq!(p.sample(0.0).yaw, 90.0, "the spawn angle shows at first");
        let mut scratch = Vec::new();
        for _ in 0..30 {
            p.tick(&OPEN, None, &mut scratch);
        }
        let pose = p.sample(0.0);
        assert!(pose.yaw.abs() < 0.5 && pose.pitch.abs() < 0.5, "{pose:?}");
        assert_eq!(pose.position, [0.5, 100.5, 0.5], "no gravity, no motion");
        let mut stuck = still;
        stuck.in_ground = true;
        let mut q = Projectile::new(ProjectileKind::Arrow, stuck, 90.0, -30.0);
        for _ in 0..30 {
            q.tick(&OPEN, None, &mut scratch);
        }
        assert_eq!(q.sample(0.0).yaw, 90.0, "a stuck arrow keeps its angle");
    }

    #[test]
    fn no_gravity_keeps_a_projectile_level() {
        let mut flat = server([0.5, 100.5, 0.5], [1.0, 0.0, 0.0]);
        flat.no_gravity = true;
        let mut p = Projectile::new(ProjectileKind::Arrow, flat, 0.0, 0.0);
        let mut scratch = Vec::new();
        for _ in 0..5 {
            p.tick(&OPEN, None, &mut scratch);
        }
        assert_eq!(p.position()[1], 100.5);
        let mut falling = Projectile::new(
            ProjectileKind::Arrow,
            server([0.5, 100.5, 0.5], [1.0, 0.0, 0.0]),
            0.0,
            0.0,
        );
        for _ in 0..5 {
            falling.tick(&OPEN, None, &mut scratch);
        }
        assert!(falling.position()[1] < 100.5);
    }

    #[test]
    fn a_snowball_stops_at_the_wall_and_waits_for_the_server() {
        let wall = TestWorld {
            wall: Some(5),
            water_top: -1000,
        };
        let mut p = Projectile::new(
            ProjectileKind::Thrown,
            server([4.0, 100.5, 0.5], [2.0, 0.0, 0.0]),
            0.0,
            0.0,
        );
        let mut scratch = Vec::new();
        p.tick(&wall, None, &mut scratch);
        assert!((p.position()[0] - 5.0).abs() < 1e-9);
        p.tick(&wall, None, &mut scratch);
        assert!((p.position()[0] - 5.0).abs() < 1e-9);
    }

    #[test]
    fn a_server_position_is_taken_at_once() {
        let start = server([0.0, 100.0, 0.0], [0.0; 3]);
        let mut p = Projectile::new(ProjectileKind::Arrow, start, 0.0, 0.0);
        let mut scratch = Vec::new();
        p.sync(ServerState {
            position: [0.0003, 100.0, 0.0],
            ..start
        });
        assert_eq!(p.position(), [0.0003, 100.0, 0.0]);
        p.sync(ServerState {
            position: [0.3, 100.0, 0.0],
            in_ground: true,
            ..start
        });
        p.tick(&OPEN, None, &mut scratch);
        assert_eq!(p.position()[0], 0.3);
    }

    #[test]
    fn a_far_server_position_is_taken_at_once() {
        let start = server([0.0, 100.0, 0.0], [0.0; 3]);
        let mut p = Projectile::new(ProjectileKind::Thrown, start, 0.0, 0.0);
        p.sync(server([10.0, 100.0, 0.0], [0.0; 3]));
        assert_eq!(p.position(), [10.0, 100.0, 0.0]);
    }

    #[test]
    fn in_ground_from_the_server_stops_and_shakes_and_its_end_frees_the_arrow() {
        let start = server([0.0, 100.0, 0.0], [1.0, 0.0, 0.0]);
        let mut p = Projectile::new(ProjectileKind::Arrow, start, 0.0, 0.0);
        p.sync(ServerState {
            in_ground: true,
            ..start
        });
        assert!(p.is_stuck());
        assert_eq!(p.velocity(), [0.0; 3]);
        assert_eq!(p.sample(0.0).shake, SHAKE_TICKS as f32);
        p.sync(start);
        assert!(!p.is_stuck());
        let mut scratch = Vec::new();
        let y = p.position()[1];
        p.tick(&OPEN, None, &mut scratch);
        p.tick(&OPEN, None, &mut scratch);
        assert!(p.position()[1] < y, "a freed arrow falls");
    }

    #[test]
    fn a_returning_trident_flies_through_walls_towards_its_owner() {
        let wall = TestWorld {
            wall: Some(5),
            water_top: -1000,
        };
        let state = ServerState {
            position: [8.0, 100.0, 0.0],
            velocity: [-0.5, 0.0, 0.0],
            in_ground: false,
            no_clip: true,
            no_gravity: false,
            loyalty: 1,
        };
        let mut p = Projectile::new(ProjectileKind::Trident, state, 0.0, 0.0);
        let mut scratch = Vec::new();
        let owner = Some([0.0, 101.0, 0.0]);
        for _ in 0..40 {
            p.tick(&wall, owner, &mut scratch);
        }
        assert!(!p.is_stuck());
        let [x, _, _] = p.position();
        assert!(x < 5.0, "it passed the wall at x 5: {x}");
    }

    #[test]
    fn a_loyalty_return_step_follows_the_brief_numbers() {
        let state = ServerState {
            position: [10.0, 100.0, 0.0],
            velocity: [0.0; 3],
            in_ground: true,
            no_clip: false,
            loyalty: 3,
            no_gravity: false,
        };
        let mut p = Projectile::new(ProjectileKind::Trident, state, 0.0, 0.0);
        let mut scratch = Vec::new();
        let eye = Some([0.0, 102.0, 0.0]);
        for _ in 0..=RETURN_GROUND_TICKS {
            p.tick(&OPEN, eye, &mut scratch);
            assert!(p.is_stuck() && !p.is_no_clip() && !p.take_return_sound());
        }
        // The sixth tick in the ground starts the return.
        p.tick(&OPEN, eye, &mut scratch);
        assert!(p.is_no_clip() && !p.is_stuck());
        assert!(p.take_return_sound(), "the sound plays once");
        // Lift: 2 * 0.015 * 3 = 0.09. Pull: unit vector from where it was before the
        // lift, (-10, 2, 0) / |..|, times 0.15; then the drag 0.99, no gravity.
        let to = [-10.0_f64, 2.0, 0.0];
        let d = (to[0] * to[0] + to[1] * to[1]).sqrt();
        let vx = to[0] / d * 0.15;
        let vy = to[1] / d * 0.15;
        let pos = p.position();
        assert!((pos[0] - (10.0 + vx)).abs() < 1e-12, "{pos:?}");
        assert!((pos[1] - (100.09 + vy)).abs() < 1e-12, "{pos:?}");
        let v = p.velocity();
        assert!((v[0] - vx * DRAG).abs() < 1e-12, "{v:?}");
        assert!((v[1] - vy * DRAG).abs() < 1e-12, "{v:?}");
        p.tick(&OPEN, eye, &mut scratch);
        assert!(!p.take_return_sound());
    }

    #[test]
    fn a_return_curves_and_ends_near_loyalty_speed() {
        for level in 1..=3u8 {
            let state = ServerState {
                position: [1000.0, 100.0, 0.0],
                velocity: [0.0; 3],
                in_ground: false,
                no_clip: true,
                loyalty: level,
                no_gravity: false,
            };
            let mut p = Projectile::new(ProjectileKind::Trident, state, 0.0, 0.0);
            let mut scratch = Vec::new();
            for _ in 0..400 {
                p.tick(&OPEN, Some([0.0, 101.6, 0.0]), &mut scratch);
            }
            let v = p.velocity();
            let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            assert!(
                speed > 0.5 * f64::from(level) && speed < 1.5 * f64::from(level),
                "level {level}: {speed}"
            );
        }
    }

    #[test]
    fn a_plain_trident_and_one_without_an_owner_do_not_return() {
        let stuck = ServerState {
            position: [10.0, 100.0, 0.0],
            velocity: [0.0; 3],
            in_ground: true,
            no_clip: false,
            loyalty: 0,
            no_gravity: false,
        };
        let mut plain = Projectile::new(ProjectileKind::Trident, stuck, 0.0, 0.0);
        let mut loyal = Projectile::new(
            ProjectileKind::Trident,
            ServerState {
                loyalty: 3,
                ..stuck
            },
            0.0,
            0.0,
        );
        let mut scratch = Vec::new();
        for _ in 0..20 {
            plain.tick(&OPEN, Some([0.0, 101.0, 0.0]), &mut scratch);
            loyal.tick(&OPEN, None, &mut scratch);
        }
        assert!(plain.is_stuck() && loyal.is_stuck());
    }

    #[test]
    fn a_non_finite_eye_does_not_poison_a_return() {
        let state = ServerState {
            position: [10.0, 100.0, 0.0],
            velocity: [0.0; 3],
            in_ground: false,
            no_clip: true,
            loyalty: 2,
            no_gravity: false,
        };
        let mut p = Projectile::new(ProjectileKind::Trident, state, 0.0, 0.0);
        let mut scratch = Vec::new();
        p.tick(&OPEN, Some([f64::NAN, 1.0, 1.0]), &mut scratch);
        assert!(p.position().iter().all(|v| v.is_finite()));
    }

    #[test]
    fn yaw_and_pitch_follow_the_flight_direction() {
        assert_eq!(motion_angles([0.0, 0.0, 1.0]), (0.0, 0.0));
        let (yaw, pitch) = motion_angles([1.0, 0.0, 0.0]);
        assert!((yaw - 90.0).abs() < 1e-4 && pitch.abs() < 1e-4);
        let (_, pitch) = motion_angles([0.0, 1.0, 1.0]);
        assert!((pitch - 45.0).abs() < 1e-4);
        assert_eq!(unwrap_towards(170.0, -170.0), -190.0);
    }
}
