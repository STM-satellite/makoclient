use mako_protocol::v774::play::clientbound::SyncPosition;
use mako_protocol::v774::play::serverbound::{
    ClientTickEnd, INPUT_BACKWARD, INPUT_FORWARD, INPUT_JUMP, INPUT_LEFT, INPUT_RIGHT, INPUT_SHIFT,
    INPUT_SPRINT, MOVEMENT_HORIZONTAL_COLLISION, MOVEMENT_ON_GROUND, MovePlayerPos,
    MovePlayerPosRot, MovePlayerRot, MovePlayerStatusOnly, PlayerInput,
};

use crate::aabb::Aabb;
use crate::attributes::{Abilities, PlayerAttributes, PlayerEffects};
use crate::collision::{BlockKind, CollisionWorld, collide_swept, has_collision};
use crate::item_use::UseEffects;
use crate::math::{
    cos, cos_wide, floor_double, sin, sin_wide, sqrt_float, view_vector, wrap_degrees_f32,
};
use crate::pose::Pose;

const DEG_TO_RAD: f32 = std::f32::consts::PI / 180.0;
const VELOCITY_CUTOFF: f64 = 0.003;
const MAX_POS_HEARTBEAT: i32 = 20;
const MIN_POS_DELTA_SQ: f64 = 4.0e-8;
pub const SPRINT_SPEED_MODIFIER: f64 = 0.30000001192092896;
const SNEAK_EDGE_STEP: f64 = 0.05;
pub const SPIN_ATTACK_TICKS: u8 = 20;
/// How hard water pushes along its flow.
const WATER_PUSH: f64 = 0.014;
/// Ticks of freezing that fill the body.
const FREEZE_TICKS: i32 = 140;
/// How hard flowing lava pushes in a dimension that is not ultra warm (the Minecraft Wiki).
const LAVA_PUSH: f64 = 0.0023333333333333335;
/// How hard flowing lava pushes in an ultra warm dimension, the Nether (the Minecraft Wiki;
/// `1.21.11-dimension-lava` traces).
const LAVA_PUSH_ULTRAWARM: f64 = 0.007;
/// The weakest push a nearly still player gets from water that flows at all (one step above
/// 0.0045, as the real client computes it).
const MIN_WATER_PUSH: f64 = 0.0045000000000000005;
/// Ticks after a jump press in which another press toggles the flight.
const FLY_TOGGLE_TICKS: u8 = 7;
const RIPTIDE_HOP: f64 = 1.1999999f32 as f64;
// A float 0.15 widened to double, as the ladder recording pins.
const CLIMB_SPEED: f64 = 0.15f32 as f64;
/// While gliding, a fall slower than this keeps the fall distance at 1 or less.
const GLIDE_FALL_CLAMP_SPEED: f64 = -0.5;
const GLIDE_DRAG_XZ: f64 = 0.99f32 as f64;
const GLIDE_DRAG_Y: f64 = 0.98f32 as f64;

const REL_X: u32 = 1 << 0;
const REL_Y: u32 = 1 << 1;
const REL_Z: u32 = 1 << 2;
const REL_Y_ROT: u32 = 1 << 3;
const REL_X_ROT: u32 = 1 << 4;
const REL_DELTA_X: u32 = 1 << 5;
const REL_DELTA_Y: u32 = 1 << 6;
const REL_DELTA_Z: u32 = 1 << 7;
const REL_ROTATE_DELTA: u32 = 1 << 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Input {
    pub forward: bool,
    pub backward: bool,
    pub left: bool,
    pub right: bool,
    pub jump: bool,
    pub shift: bool,
    pub sprint: bool,
    pub using_item: bool,
}

impl Input {
    pub fn to_wire_bits(self) -> u8 {
        let mut bits = 0u8;
        if self.forward {
            bits |= INPUT_FORWARD;
        }
        if self.backward {
            bits |= INPUT_BACKWARD;
        }
        if self.left {
            bits |= INPUT_LEFT;
        }
        if self.right {
            bits |= INPUT_RIGHT;
        }
        if self.jump {
            bits |= INPUT_JUMP;
        }
        if self.shift {
            bits |= INPUT_SHIFT;
        }
        if self.sprint {
            bits |= INPUT_SPRINT;
        }
        bits
    }

    pub fn to_packet(self) -> PlayerInput {
        PlayerInput {
            inputs: self.to_wire_bits(),
        }
    }

    fn has_forward_impulse(self) -> bool {
        self.forward && !self.backward
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MovePacket {
    Pos(MovePlayerPos),
    PosRot(MovePlayerPosRot),
    Rot(MovePlayerRot),
    StatusOnly(MovePlayerStatusOnly),
}

/// An entity that pushes the player: its feet centre and its box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pusher {
    pub x: f64,
    pub z: f64,
    pub bounds: Aabb,
}

// A float 0.05 widened to double: the recordings match it to the last bit.
const PUSH_STRENGTH: f64 = 0.05f32 as f64;
const PUSH_MIN_OFFSET: f64 = 0.01;

pub fn movement_flags(on_ground: bool, horizontal_collision: bool) -> u8 {
    let mut flags = 0u8;
    if on_ground {
        flags |= MOVEMENT_ON_GROUND;
    }
    if horizontal_collision {
        flags |= MOVEMENT_HORIZONTAL_COLLISION;
    }
    flags
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickOutput {
    pub input_packet: Option<PlayerInput>,
    pub move_packet: Option<MovePacket>,
    pub client_tick_end: ClientTickEnd,
    pub pose_changed: bool,
    pub fall_damage: f32,
    /// The glide started this tick: send Player Command "start flying with elytra" first.
    pub start_gliding: bool,
    /// The index in the spin targets of the entity a Riptide spin hit this tick.
    pub spin_hit: Option<usize>,
}

/// An entity a spin attack can touch: its box, and whether it is a living entity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpinTarget {
    pub bounds: Aabb,
    pub living: bool,
}

/// What a rider sends in a tick: the keys when they change, then its look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RideOutput {
    pub input_packet: Option<PlayerInput>,
    pub look: MovePlayerRot,
    pub client_tick_end: ClientTickEnd,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SentState {
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub ticks_since_position: i32,
    pub inputs: Option<u8>,
}

impl SentState {
    fn at(x: f64, y: f64, z: f64, yaw: f32, pitch: f32) -> Self {
        Self {
            position: [x, y, z],
            yaw,
            pitch,
            on_ground: false,
            horizontal_collision: false,
            ticks_since_position: 0,
            // A fresh client has sent no keys yet: the first packet follows the first key press
            // (no Player Input in the 1.21.11 join and respawn captures).
            inputs: Some(0),
        }
    }
}

/// How high above the bed's block a sleeper is put.
const SLEEPING_HEIGHT: f64 = 0.6875;
/// How much of the fall a bed gives back (the float 0.66).
const BED_BOUNCE: f64 = 0.66f32 as f64;

#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub horizontal_collision: bool,
    pub prev_horizontal_collision: bool,
    /// The last horizontal collision still let the player move the way the keys point
    /// (within about 8 degrees), so it does not stop a sprint.
    pub minor_horizontal_collision: bool,
    /// The keys held in the last move as (strafe, forward), for telling a minor collision.
    move_input: (f32, f32),
    pub vertical_collision: bool,
    pub pose: Pose,
    pub sprinting: bool,
    pub crouching: bool,
    /// Spectator mode: always flying, through every block and fluid.
    pub spectator: bool,
    pub swimming: bool,
    pub fall_flying: bool,
    /// A worn glider (elytra) that still has durability, from the equipment.
    pub has_glider: bool,
    /// Leather boots on the feet: powder snow holds the player up and lets them climb out.
    pub wears_leather_boots: bool,
    /// Any piece of leather armour on the body: it keeps the freeze counter at 0.
    pub wears_leather_armour: bool,
    /// The sneak key was down at the start of this tick (powder snow lets go of a sneaking walker).
    descending: bool,
    /// The creative flight toggle fired this tick and used up the jump press.
    pub flight_toggled: bool,
    /// Touching the ground ended a flight this tick: send the abilities packet.
    pub flight_landed: bool,
    /// Ticks left in which a second jump press toggles the flight, and whether jump was
    /// down at the last tick.
    fly_timer: u8,
    fly_jump_down: bool,
    /// The server's spin attack flag (living flags bit 4), which picks the pose.
    pub spin_attack: bool,
    /// The local spin attack counter, 20 at a Riptide release.
    pub spin_ticks: u8,
    pub in_water: bool,
    /// The velocity the last move used (after this tick's acceleration, before friction and
    /// gravity): what the splash and swim sounds measure.
    pub move_velocity: [f64; 3],
    /// The velocity after this tick's fluid pushes and before its input: what the view bob reads
    /// (the order that fits the recorded traces, `view_bob_1211`).
    pub start_motion: [f64; 3],
    /// The eyes were under water at the last refresh; the swim start reads it one tick late.
    pub eyes_in_water: bool,
    eyes_seen: bool,
    pub in_lava: bool,
    /// The dimension's `ultrawarm` property from the server's dimension type registry: lava
    /// flows faster there, as in the Nether. Set when the player joins or respawns.
    pub ultrawarm: bool,
    /// How far the lava reaches above the feet, from the scan at the start of the tick.
    pub lava_height: f64,
    /// How far the water reaches above the feet (the highest block of the water the box touches).
    pub water_height: f64,
    /// The block the player stands on while on the ground, the one closest to the feet among
    /// those the box rests on. Friction and block speed read it, not the block under the centre.
    pub main_support: Option<[i32; 3]>,
    pub in_cobweb: bool,
    pub in_powder_snow: bool,
    /// Whether the last tick began in powder snow: the climb out of it lags the stuck test by
    /// one tick (`powder_walk_boots`).
    powder_last_tick: bool,
    /// The client's freeze counter (`ticks_frozen`, entity data 7): it counts up in powder snow
    /// and the server's value replaces it. Only the server drains it: every decrease in the
    /// recordings came with a packet.
    pub ticks_frozen: i32,
    /// Whether the body touched powder snow where the last tick ended.
    powder_touched: bool,
    pub on_climbable: bool,
    pub fall_distance: f64,
    pub jump_cooldown: u8,
    pub food_level: i32,
    pub attributes: PlayerAttributes,
    pub effects: PlayerEffects,
    pub abilities: Abilities,
    /// The `use_effects` of the item in use; read while `Input::using_item`.
    pub use_effects: UseEffects,
    pub sent: SentState,
    jump_was_down: bool,
    sneak_was_down: bool,
    /// How far the last move went up or down, after collisions.
    move_dy: f64,
    /// The camera's eye height, which eases toward the pose's eye height instead of jumping,
    /// and its value one tick earlier (for blending by the frame's partial tick).
    camera_eye: f32,
    camera_eye_old: f32,
    /// The scale attribute the camera saw: it ticks before the packets of the same tick, so a
    /// new scale reaches the eye height one tick later than the box (`scale_2_walk`).
    camera_scale: f64,
}

const STANDING_EYE_HEIGHT: f32 = 1.62;

impl Player {
    pub fn new(x: f64, y: f64, z: f64, yaw: f32, pitch: f32) -> Self {
        Self {
            position: [x, y, z],
            velocity: [0.0; 3],
            yaw,
            pitch,
            on_ground: false,
            horizontal_collision: false,
            prev_horizontal_collision: false,
            minor_horizontal_collision: false,
            move_input: (0.0, 0.0),
            vertical_collision: false,
            pose: Pose::Standing,
            sprinting: false,
            crouching: false,
            swimming: false,
            fall_flying: false,
            has_glider: false,
            wears_leather_boots: false,
            wears_leather_armour: false,
            descending: false,
            flight_toggled: false,
            flight_landed: false,
            spectator: false,
            fly_timer: 0,
            fly_jump_down: false,
            spin_attack: false,
            spin_ticks: 0,
            in_water: false,
            move_velocity: [0.0; 3],
            start_motion: [0.0; 3],
            eyes_in_water: false,
            eyes_seen: false,
            in_lava: false,
            ultrawarm: false,
            lava_height: 0.0,
            water_height: 0.0,
            main_support: None,
            in_cobweb: false,
            in_powder_snow: false,
            powder_last_tick: false,
            ticks_frozen: 0,
            powder_touched: false,
            on_climbable: false,
            fall_distance: 0.0,
            jump_cooldown: 0,
            food_level: 20,
            attributes: PlayerAttributes::default(),
            effects: PlayerEffects::default(),
            abilities: Abilities::default(),
            use_effects: UseEffects::DEFAULT,
            sent: SentState::at(x, y, z, yaw, pitch),
            jump_was_down: false,
            sneak_was_down: false,
            move_dy: 0.0,
            camera_eye: STANDING_EYE_HEIGHT,
            camera_eye_old: STANDING_EYE_HEIGHT,
            camera_scale: 1.0,
        }
    }

    /// After a hit that knocks the target back: horizontal motion times 0.6 and the sprint
    /// ends. The next tick starts sprinting again if the sprint key is still held, so no
    /// sprint packets go out (pinned by the `sprint_hit` trace).
    pub fn slow_after_hit(&mut self) {
        self.velocity[0] *= 0.6;
        self.velocity[2] *= 0.6;
        self.sprinting = false;
    }

    /// Entity pushing, fitted to the 1.21.11 recordings in
    /// `crates/mako-difftest/traces/1.21.11-push`: after the move, every
    /// overlapping entity adds `0.05 * offset / sqrt(d)` to the velocity, where
    /// `d` is the larger of the x and z offsets and the factor is capped at
    /// `1 / sqrt(d)` once `d` is above one block. Offsets under 0.01 push
    /// nothing; the height plays no part beyond the boxes overlapping.
    pub fn push_apart(&mut self, pushers: &[Pusher]) {
        if pushers.is_empty() {
            return;
        }
        let bounds = self.aabb();
        for pusher in pushers {
            if !bounds.intersects(&pusher.bounds) {
                continue;
            }
            let mut dx = self.position[0] - pusher.x;
            let mut dz = self.position[2] - pusher.z;
            let largest = dx.abs().max(dz.abs());
            if largest < PUSH_MIN_OFFSET {
                continue;
            }
            let root = largest.sqrt();
            dx /= root;
            dz /= root;
            let scale = (1.0 / root).min(1.0);
            self.velocity[0] += dx * scale * PUSH_STRENGTH;
            self.velocity[2] += dz * scale * PUSH_STRENGTH;
        }
    }

    pub fn aabb(&self) -> Aabb {
        self.pose_aabb(self.pose)
    }

    /// The box the player would have in `pose` where they stand: the pose table times the
    /// scale attribute.
    fn pose_aabb(&self, pose: Pose) -> Aabb {
        let dims = pose.scaled_dimensions(self.attributes.scale as f32);
        Aabb::from_feet(
            self.position[0],
            self.position[1],
            self.position[2],
            dims.width,
            dims.height,
        )
    }

    pub fn eye_height(&self) -> f32 {
        self.pose
            .scaled_dimensions(self.attributes.scale as f32)
            .eye_height
    }

    /// The camera's eye height after the last tick: it moves half of the gap to the pose's eye
    /// height every tick (`ease_camera_eye`).
    pub fn camera_eye_height(&self) -> f32 {
        self.camera_eye
    }

    /// The camera's eye height one tick before `camera_eye_height`.
    pub fn camera_eye_height_old(&self) -> f32 {
        self.camera_eye_old
    }

    /// The camera's eye height blended by the frame's partial tick (0 = last tick, 1 = now).
    pub fn camera_eye_height_at(&self, partial: f32) -> f32 {
        self.camera_eye_old + (self.camera_eye - self.camera_eye_old) * partial
    }

    /// One camera tick: the eye height moves half of the remaining gap toward the pose's.
    pub fn ease_camera_eye(&mut self) {
        self.camera_eye_old = self.camera_eye;
        let target = self
            .pose
            .scaled_dimensions(self.camera_scale as f32)
            .eye_height;
        self.camera_eye += (target - self.camera_eye) * 0.5;
        self.camera_scale = self.attributes.scale;
    }

    /// Sets the camera's eye height and its value a tick earlier (a replay starts from the
    /// recorded camera, which may still be easing from an earlier pose).
    pub fn set_camera_eye(&mut self, now: f32, old: f32) {
        self.camera_eye = now;
        self.camera_eye_old = old;
    }

    /// Puts the camera straight on the pose's eye height (a new player or a teleport).
    pub fn snap_camera_eye(&mut self) {
        self.camera_scale = self.attributes.scale;
        self.camera_eye = self.eye_height();
        self.camera_eye_old = self.camera_eye;
    }

    pub fn can_fit_pose(&self, pose: Pose, world: &impl CollisionWorld) -> bool {
        let candidate = self.pose_aabb(pose);
        !has_collision(&candidate, world)
    }

    pub fn apply_sync_position(&mut self, sync: &SyncPosition) {
        let rel = sync.relative;
        let new_x = if rel & REL_X != 0 {
            self.position[0] + sync.position[0]
        } else {
            sync.position[0]
        };
        let new_y = if rel & REL_Y != 0 {
            self.position[1] + sync.position[1]
        } else {
            sync.position[1]
        };
        let new_z = if rel & REL_Z != 0 {
            self.position[2] + sync.position[2]
        } else {
            sync.position[2]
        };
        let new_yaw = if rel & REL_Y_ROT != 0 {
            self.yaw + sync.yaw
        } else {
            sync.yaw
        };
        let new_pitch = if rel & REL_X_ROT != 0 {
            self.pitch + sync.pitch
        } else {
            sync.pitch
        };

        let mut base_vel = self.velocity;
        if rel & REL_ROTATE_DELTA != 0 {
            let dyaw = new_yaw - self.yaw;
            let dpitch = new_pitch - self.pitch;
            base_vel = rotate_vector(base_vel, -dpitch, -dyaw);
        }

        self.velocity = [
            if rel & REL_DELTA_X != 0 {
                base_vel[0] + sync.motion[0]
            } else {
                sync.motion[0]
            },
            if rel & REL_DELTA_Y != 0 {
                base_vel[1] + sync.motion[1]
            } else {
                sync.motion[1]
            },
            if rel & REL_DELTA_Z != 0 {
                base_vel[2] + sync.motion[2]
            } else {
                sync.motion[2]
            },
        ];
        self.position = [new_x, new_y, new_z];
        self.yaw = new_yaw;
        self.pitch = new_pitch;
        self.fall_distance = 0.0;
        // The last sent position stays: the next move compares against it, so the tick after
        // a teleport sends a position even when the player stood still (`server_boat_dismount`
        // in the 1.21.11-ride traces, where the server pulls the player back every few ticks).
    }

    /// A tick on a vehicle that already moved this tick. The rider sends its keys when they
    /// change, still walks from zero motion as if on foot from where it sat (that sets its
    /// motion and its ground and wall flags), sends its look with those flags, and then sits
    /// at `seat`. A floating boat keeps its rider out of the water (`kept_dry`). The position
    /// heartbeat waits until it gets off.
    pub fn ride(
        &mut self,
        input: Input,
        seat: [f64; 3],
        kept_dry: bool,
        world: &impl CollisionWorld,
    ) -> RideOutput {
        let wire_bits = input.to_wire_bits();
        let input_packet = if self.sent.inputs != Some(wire_bits) {
            self.sent.inputs = Some(wire_bits);
            Some(PlayerInput { inputs: wire_bits })
        } else {
            None
        };

        self.velocity = [0.0; 3];
        self.sprinting = false;
        self.swimming = false;
        self.fall_flying = false;
        self.crouching = false;
        self.pose = Pose::Standing;
        self.scan_mediums(world);
        if kept_dry {
            self.in_water = false;
        }
        let (mut forward, mut strafe) = impulses(input);
        if forward != 0.0 || strafe != 0.0 {
            let length = sqrt_float(strafe * strafe + forward * forward);
            forward = forward / length * 0.98;
            strafe = strafe / length * 0.98;
            if input.using_item {
                forward *= self.use_effects.speed_multiplier;
                strafe *= self.use_effects.speed_multiplier;
            }
            (forward, strafe) = square_movement(forward, strafe);
        }
        self.step_travel(input, forward, strafe, world);
        self.position = seat;
        self.fall_distance = 0.0;

        let look = MovePlayerRot {
            yaw: self.yaw,
            pitch: self.pitch,
            flags: movement_flags(self.on_ground, self.horizontal_collision),
        };
        // The rider's turns do not count as sent: the first walking tick after getting off
        // reports them again (`1.21.11-ride-finish` `donkey_bare`).
        self.sent.on_ground = self.on_ground;
        self.sent.horizontal_collision = self.horizontal_collision;
        RideOutput {
            input_packet,
            look,
            client_tick_end: ClientTickEnd,
        }
    }

    /// Two jump presses within seven ticks toggle the flight of a player who may fly (the
    /// game's double jump). Runs at the start of a walking tick, before the move.
    fn update_flight_toggle(&mut self, input: Input) {
        self.flight_toggled = false;
        self.fly_timer = self.fly_timer.saturating_sub(1);
        let pressed = input.jump && !self.fly_jump_down;
        self.fly_jump_down = input.jump;
        if self.abilities.may_fly && pressed && !self.swimming {
            if self.fly_timer == 0 {
                self.fly_timer = FLY_TOGGLE_TICKS;
            } else {
                self.abilities.flying = !self.abilities.flying;
                self.fly_timer = 0;
                self.flight_toggled = true;
            }
        }
    }

    pub fn tick(&mut self, input: Input, world: &impl CollisionWorld) -> TickOutput {
        self.tick_pushed(input, world, &[], &[])
    }

    /// One tick with `pushers`, the entities that push the player apart when
    /// their boxes overlap after the move (players, mobs, boats, minecarts), and
    /// `spin_targets`, the entities a running spin attack can touch.
    pub fn tick_pushed(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        pushers: &[Pusher],
        spin_targets: &[SpinTarget],
    ) -> TickOutput {
        if self.spectator {
            self.abilities.flying = true;
            self.tick_in(input, &Void(world), pushers, spin_targets)
        } else {
            self.tick_in(input, world, pushers, spin_targets)
        }
    }

    fn tick_in(
        &mut self,
        input: Input,
        world: &impl CollisionWorld,
        pushers: &[Pusher],
        spin_targets: &[SpinTarget],
    ) -> TickOutput {
        // The game ticks the camera before the player: it eases toward the pose of the last tick.
        self.ease_camera_eye();
        self.descending = input.shift;
        if !self.spectator {
            self.update_flight_toggle(input);
        }
        let chunk_x = floor_double(self.position[0]) >> 4;
        let chunk_z = floor_double(self.position[2]) >> 4;
        let wire_bits = input.to_wire_bits();
        let input_packet = if self.sent.inputs != Some(wire_bits) {
            self.sent.inputs = Some(wire_bits);
            Some(PlayerInput { inputs: wire_bits })
        } else {
            None
        };

        if !world.is_loaded(chunk_x, chunk_z) {
            self.velocity = [0.0; 3];
            return TickOutput {
                input_packet,
                move_packet: None,
                client_tick_end: ClientTickEnd,
                pose_changed: false,
                fall_damage: 0.0,
                start_gliding: false,
                spin_hit: None,
            };
        }

        let prev_pose = self.pose;
        self.powder_last_tick = self.in_powder_snow;
        self.scan_mediums(world);
        self.push_by_water(world);
        let lava_push = if self.ultrawarm {
            LAVA_PUSH_ULTRAWARM
        } else {
            LAVA_PUSH
        };
        self.push_by_fluid(world, true, lava_push);
        self.start_motion = self.velocity;
        // Lava halves the fall distance each tick the player starts in it (`lava_swim_up`).
        if self.in_lava {
            self.fall_distance *= 0.5;
        }

        let eyes_before = self.eyes_in_water;
        let first_tick = !self.eyes_seen;
        self.refresh_eyes_in_water(world);
        self.eyes_seen = true;
        let under_water = self.in_water
            && if first_tick {
                self.eyes_in_water
            } else {
                eyes_before
            };
        self.swimming = if self.abilities.flying {
            false
        } else if self.swimming {
            self.sprinting && self.in_water
        } else {
            self.sprinting && under_water && self.feet_in_water(world)
        };

        self.crouching = !self.abilities.flying
            && !self.swimming
            && !self.fall_flying
            && self.can_fit_pose(Pose::Crouching, world)
            && (self.sneak_was_down || !self.can_fit_pose(Pose::Standing, world));
        self.sneak_was_down = input.shift;

        self.update_sprinting(input, under_water);

        let jump_pressed = input.jump && !self.jump_was_down;
        self.jump_was_down = input.jump;
        let start_gliding = jump_pressed && !self.flight_toggled && self.can_start_gliding();
        if start_gliding {
            self.fall_flying = true;
        }

        let (mut forward, mut strafe) = impulses(input);
        if forward != 0.0 || strafe != 0.0 {
            let length = sqrt_float(strafe * strafe + forward * forward);
            forward /= length;
            strafe /= length;
            forward *= 0.98;
            strafe *= 0.98;
            if input.using_item {
                forward *= self.use_effects.speed_multiplier;
                strafe *= self.use_effects.speed_multiplier;
            }
            if self.crouching || (self.pose == Pose::Swimming && !self.in_water) {
                let factor = self.attributes.sneaking_speed as f32;
                forward *= factor;
                strafe *= factor;
            }
            (forward, strafe) = square_movement(forward, strafe);
        }

        if self.jump_cooldown > 0 {
            self.jump_cooldown -= 1;
        }

        if self.velocity[0] * self.velocity[0] + self.velocity[2] * self.velocity[2]
            < VELOCITY_CUTOFF * VELOCITY_CUTOFF
        {
            self.velocity[0] = 0.0;
            self.velocity[2] = 0.0;
        }
        if self.velocity[1].abs() < VELOCITY_CUTOFF {
            self.velocity[1] = 0.0;
        }

        if self.in_water && input.shift && !self.abilities.flying {
            self.velocity[1] -= 0.03999999910593033;
        }
        self.handle_jump(input, world);

        // Slow falling while moving down resets the fall distance each tick
        // (`slow_falling_drop`), so only this tick's drop counts on landing.
        if self.effects.slow_falling > 0 && self.velocity[1] <= 0.0 {
            self.fall_distance = 0.0;
        }
        let mut fall_damage = 0.0f32;
        let start_box = self.aabb();
        let collided_block = self.step_travel(input, forward, strafe, world);
        // Bubble columns act once the player has moved and the water has slowed it.
        self.apply_bubble_columns(world, &start_box);
        let spin_hit = self.spin_attack_check(&start_box, spin_targets);
        self.push_apart(pushers);
        self.update_frozen(world, &start_box);

        // A cobweb or powder snow the move ended in ends the fall on that tick (`cobweb_landing`,
        // `powder_boots_wall`).
        let in_web = self.in_cobweb
            || self.in_powder_snow
            || self.feet_in_powder_snow(world)
            || self.touching_cobweb(world);
        // Vanilla `checkFallDamage`: on the ground the distance always resets.
        if self.on_ground {
            if self.fall_distance > 0.0
                && collided_block != BlockKind::Slime
                && !self.in_water
                && !in_web
            {
                fall_damage = self.compute_fall_damage(collided_block);
            }
            self.fall_distance = 0.0;
        } else if self.in_water || in_web {
            self.fall_distance = 0.0;
        } else if self.move_dy < 0.0 {
            if self.touching_water(world) {
                self.fall_distance = 0.0;
            } else {
                self.fall_distance -= f64::from(self.move_dy as f32);
            }
        }

        // Touching the ground ends a flight once the player has moved, before the pose is set.
        self.flight_landed = self.on_ground && self.abilities.flying;
        if self.flight_landed {
            self.abilities.flying = false;
        }

        if self.pose != Pose::Sleeping && self.can_fit_pose(Pose::Swimming, world) {
            let wanted = if self.swimming {
                Pose::Swimming
            } else if self.fall_flying {
                Pose::FallFlying
            } else if self.spin_attack {
                Pose::SpinAttack
            } else if input.shift && !self.abilities.flying {
                Pose::Crouching
            } else {
                Pose::Standing
            };
            self.pose = if self.can_fit_pose(wanted, world) {
                wanted
            } else if self.can_fit_pose(Pose::Crouching, world) {
                Pose::Crouching
            } else {
                Pose::Swimming
            };
        }

        let move_packet = self.build_move_packet();
        TickOutput {
            input_packet,
            move_packet,
            client_tick_end: ClientTickEnd,
            pose_changed: self.pose != prev_pose,
            fall_damage,
            start_gliding,
            spin_hit,
        }
    }

    /// Using an item keeps a sprint from starting (unless its `use_effects`
    /// allow sprinting), but a running sprint goes on: the 1.21.11 traces
    /// `eat_sprint` and `shield_sprint` keep sprinting through the use.
    fn blocks_sprint_start(&self, input: Input, under_water: bool) -> bool {
        (input.using_item && !self.use_effects.can_sprint)
            || ((self.crouching || (self.pose == Pose::Swimming && !self.in_water)) && !under_water)
    }

    fn update_sprinting(&mut self, input: Input, under_water: bool) {
        let has_food = self.food_level > 6 || self.abilities.may_fly;
        let shallow = self.in_water && !under_water && !self.abilities.flying;
        let wall = self.horizontal_collision && !self.minor_horizontal_collision && !self.swimming;
        if input.sprint
            && input.has_forward_impulse()
            && !self.blocks_sprint_start(input, under_water)
            && has_food
            && !wall
            && !shallow
            && self.effects.blindness == 0
        {
            self.sprinting = true;
        }
        if !self.sprinting {
            return;
        }
        let stop = if self.swimming {
            !has_food
                || self.effects.blindness > 0
                || !self.in_water
                || (!input.has_forward_impulse() && !self.on_ground && !input.shift)
        } else {
            !input.has_forward_impulse()
                || !has_food
                || wall
                || self.effects.blindness > 0
                || shallow
        };
        if stop {
            self.sprinting = false;
        }
    }

    fn refresh_eyes_in_water(&mut self, world: &impl CollisionWorld) {
        let eye_y = self.position[1] + f64::from(self.eye_height());
        let (x, y, z) = (
            floor_double(self.position[0]),
            floor_double(eye_y),
            floor_double(self.position[2]),
        );
        self.eyes_in_water = f64::from(y as f32 + fluid_height(world, x, y, z)) > eye_y
            && !world.fluid_state(x, y, z).is_empty();
    }

    fn feet_climbable(&self, world: &impl CollisionWorld) -> bool {
        world
            .block_physics(
                floor_double(self.position[0]),
                floor_double(self.position[1]),
                floor_double(self.position[2]),
            )
            .kind
            .is_climbable()
    }

    /// The server's freeze counter (entity data 7) replaces the client's.
    pub fn set_ticks_frozen(&mut self, ticks: i32) {
        self.ticks_frozen = ticks;
    }

    /// Notes whether the body already touches powder snow (a player placed into the world or
    /// a replay that starts mid-scenario), so the first tick counts it like the later ones.
    pub fn prime_powder_contact(&mut self, world: &impl CollisionWorld) {
        let now = self.aabb();
        self.powder_touched = powder_contact(world, &now, &now).0;
    }

    /// How far the body has frozen, 0 to 1 (140 ticks is all the way).
    pub fn percent_frozen(&self) -> f32 {
        self.ticks_frozen.clamp(0, FREEZE_TICKS) as f32 / FREEZE_TICKS as f32
    }

    /// One tick of the freeze counter after the move (`freeze_stand`, `freeze_walk_out`,
    /// `powder_route_bare` against the real client): it counts 1 when the body touched powder
    /// snow where the last tick ended and 1 more when the move took the body into a powder snow
    /// block it was not in before. Leather armour stops both. It tops out at 140.
    fn update_frozen(&mut self, world: &impl CollisionWorld, start: &Aabb) {
        let touched_before = self.powder_touched;
        let (touched, entered) = powder_contact(world, start, &self.aabb());
        self.powder_touched = touched;
        let mut ticks = self.ticks_frozen;
        if !self.wears_leather_armour {
            ticks += i32::from(touched_before) + i32::from(entered);
            ticks = ticks.min(FREEZE_TICKS.max(self.ticks_frozen));
        }
        self.ticks_frozen = ticks;
    }

    fn feet_in_powder_snow(&self, world: &impl CollisionWorld) -> bool {
        world
            .block_physics(
                floor_double(self.position[0]),
                floor_double(self.position[1]),
                floor_double(self.position[2]),
            )
            .kind
            == BlockKind::PowderSnow
    }

    fn feet_in_water(&self, world: &impl CollisionWorld) -> bool {
        matches!(
            world
                .block_physics(
                    floor_double(self.position[0]),
                    floor_double(self.position[1]),
                    floor_double(self.position[2]),
                )
                .kind,
            BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
        )
    }

    fn scan_mediums(&mut self, world: &impl CollisionWorld) {
        let box_now = self.aabb();
        let min_x = floor_double(box_now.min_x);
        let max_x = floor_double(box_now.max_x);
        let min_y = floor_double(box_now.min_y);
        let max_y = floor_double(box_now.max_y);
        let min_z = floor_double(box_now.min_z);
        let max_z = floor_double(box_now.max_z);

        self.in_water = false;
        self.in_lava = false;
        self.lava_height = 0.0;
        self.in_cobweb = false;
        self.in_powder_snow = false;
        // Only the block the feet are in lets the player climb, not every block the box touches.
        self.on_climbable = self.feet_climbable(world);
        // Powder snow holds a living entity only where its feet are (`powder_walk`).
        self.in_powder_snow = self.feet_in_powder_snow(world);

        for y in min_y..=max_y {
            for z in min_z..=max_z {
                for x in min_x..=max_x {
                    let phys = world.block_physics(x, y, z);
                    match phys.kind {
                        BlockKind::Water
                        | BlockKind::BubbleColumnUp
                        | BlockKind::BubbleColumnDown => {
                            if water_reaches(world, x, y, z, box_now.min_y) {
                                self.in_water = true;
                            }
                        }
                        BlockKind::Lava => {
                            let top = f64::from(y)
                                + if world.block_physics(x, y + 1, z).kind == BlockKind::Lava {
                                    1.0
                                } else {
                                    f64::from(f32::from(world.lava_state(x, y, z).amount) / 9.0f32)
                                };
                            let feet = box_now.min_y + 0.001;
                            if top >= feet {
                                self.in_lava = true;
                                self.lava_height = self.lava_height.max(top - feet);
                            }
                        }
                        BlockKind::Cobweb => self.in_cobweb = true,
                        _ => {}
                    }
                }
            }
        }
    }

    /// Whether a cobweb touches the player's box where it is now.
    fn touching_cobweb(&self, world: &impl CollisionWorld) -> bool {
        let bounds = self.aabb();
        for y in floor_double(bounds.min_y + 0.001)..=floor_double(bounds.max_y - 0.001) {
            for z in floor_double(bounds.min_z + 0.001)..=floor_double(bounds.max_z - 0.001) {
                for x in floor_double(bounds.min_x + 0.001)..=floor_double(bounds.max_x - 0.001) {
                    if world.block_physics(x, y, z).kind == BlockKind::Cobweb {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Whether water touches the player's box where it is now.
    fn touching_water(&self, world: &impl CollisionWorld) -> bool {
        let bounds = self.aabb();
        for y in floor_double(bounds.min_y)..=floor_double(bounds.max_y) {
            for z in floor_double(bounds.min_z)..=floor_double(bounds.max_z) {
                for x in floor_double(bounds.min_x)..=floor_double(bounds.max_x) {
                    let kind = world.block_physics(x, y, z).kind;
                    if matches!(
                        kind,
                        BlockKind::Water | BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
                    ) && water_reaches(world, x, y, z, bounds.min_y)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Water carries the player along (a current moves a swimmer, not a flier): the flow of
    /// each water block the box touches, weaker in shallow water, averaged. It acts at the
    /// start of each tick and, for a player who came into the water during the move, once more
    /// where the move ended.
    fn push_by_water(&mut self, world: &impl CollisionWorld) {
        self.water_height = self.push_by_fluid(world, false, WATER_PUSH);
    }

    /// The flow push of whichever fluid `world` calls its fluid; returns how deep the fluid
    /// stands over the feet.
    fn push_by_fluid(&mut self, world: &impl CollisionWorld, lava: bool, strength: f64) -> f64 {
        let bounds = self.aabb();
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
        let mut height = 0.0f64;
        let mut push = [0.0f64; 3];
        let mut count = 0u32;
        for x in min_x..max_x {
            for y in min_y..max_y {
                for z in min_z..max_z {
                    if fluid_in(world, lava, x, y, z).is_empty() {
                        continue;
                    }
                    let top = f64::from(y as f32 + fluid_height_of(world, lava, x, y, z));
                    if top < feet {
                        continue;
                    }
                    height = height.max(top - feet);
                    if self.abilities.flying {
                        continue;
                    }
                    let mut flow = water_flow(world, lava, x, y, z);
                    if height < 0.4 {
                        for axis in &mut flow {
                            *axis *= height;
                        }
                    }
                    for axis in 0..3 {
                        push[axis] += flow[axis];
                    }
                    count += 1;
                }
            }
        }
        let length = (push[0] * push[0] + push[1] * push[1] + push[2] * push[2]).sqrt();
        if length <= 0.0 {
            return height;
        }
        let share = 1.0 / f64::from(count);
        let mut push = push.map(|axis| axis * share * strength);
        let push_length = (push[0] * push[0] + push[1] * push[1] + push[2] * push[2]).sqrt();
        if self.velocity[0].abs() < 0.003
            && self.velocity[2].abs() < 0.003
            && push_length < MIN_WATER_PUSH
        {
            push = push.map(|axis| axis / push_length * MIN_WATER_PUSH);
        }
        for (velocity, delta) in self.velocity.iter_mut().zip(push) {
            *velocity += delta;
        }
        height
    }

    fn handle_jump(&mut self, input: Input, world: &impl CollisionWorld) {
        if !input.jump || self.abilities.flying {
            return;
        }
        // Standing on the bottom of shallow liquid still jumps; deeper liquid (or no ground)
        // swims up.
        let threshold = if self.eye_height() < 0.4 { 0.0 } else { 0.4 };
        let in_water = self.in_water && self.water_height > 0.0;
        let height = if self.in_lava {
            self.lava_height
        } else {
            self.water_height
        };
        if (in_water || self.in_lava) && (!self.on_ground || height > threshold) {
            self.velocity[1] += 0.03999999910593033;
            return;
        }
        if (self.on_ground || in_water) && self.jump_cooldown == 0 {
            let boost = if self.effects.jump_boost > 0 {
                0.1f32 * f32::from(self.effects.jump_boost)
            } else {
                0.0
            };
            let factor = self.movement_factor(world, |p| p.jump_factor);
            let power = self.attributes.jump_strength as f32 * factor + boost;
            // No jump power, no jump: the player stays on the ground (`jump_strength_zero`).
            if power <= 1.0e-5 {
                return;
            }
            self.velocity[1] = f64::from(power);
            if self.sprinting {
                let rad = self.yaw * DEG_TO_RAD;
                self.velocity[0] -= f64::from(sin(rad)) * 0.2;
                self.velocity[2] += f64::from(cos(rad)) * 0.2;
            }
            self.jump_cooldown = 10;
        }
    }

    fn step_travel(
        &mut self,
        input: Input,
        forward: f32,
        strafe: f32,
        world: &impl CollisionWorld,
    ) -> BlockKind {
        self.move_input = (strafe, forward);
        let support = self.supporting_block(world);

        if self.abilities.flying {
            // Flying doubles the speed while sprinting. The vertical keys add to the
            // velocity first; the vertical velocity then keeps 60 % of that sum whatever
            // the move hit (a ceiling does not stop it). The fall distance restarts each
            // tick, so only this tick's drop is counted.
            let speed = if self.sprinting {
                self.abilities.flying_speed * 2.0
            } else {
                self.abilities.flying_speed
            };
            self.fall_distance = 0.0;
            if input.jump {
                self.velocity[1] += f64::from(self.abilities.flying_speed * 3.0);
            }
            if input.shift {
                self.velocity[1] -= f64::from(self.abilities.flying_speed * 3.0);
            }
            let kept_y = self.velocity[1] * 0.6;
            self.move_relative(speed, strafe, forward);
            let res = self.move_and_collide(world, false);
            let friction = f64::from(0.91f32);
            self.velocity[0] *= friction;
            self.velocity[1] = kept_y;
            self.velocity[2] *= friction;
            return if res.collided_y {
                support.kind
            } else {
                BlockKind::Air
            };
        }

        if self.in_water {
            let mut drag = if self.sprinting { 0.9f32 } else { 0.8f32 };
            let eff = self.attributes.water_movement_efficiency.clamp(0.0, 1.0);
            let mut speed = 0.02f32;
            if eff > 0.0 {
                let speed_base = self.effective_ground_speed();
                let mut f2 = if self.on_ground {
                    eff as f32
                } else {
                    (eff * 0.5) as f32
                };
                drag += (0.54600006 - drag) * f2;
                f2 = speed_base - speed;
                speed += f2 * eff as f32;
            }
            if self.effects.dolphins_grace > 0 {
                drag = 0.96;
            }
            self.move_relative(speed, strafe, forward);
            if self.swimming {
                let look_y = -f64::from(sin(self.pitch * DEG_TO_RAD));
                let step = if look_y < -0.2 { 0.085 } else { 0.06 };
                let head = world.block_physics(
                    floor_double(self.position[0]),
                    floor_double(self.position[1] + 0.9),
                    floor_double(self.position[2]),
                );
                if look_y <= 0.0 || input.jump || head.is_liquid() {
                    self.velocity[1] += (look_y - self.velocity[1]) * step;
                }
            }
            let falling = self.velocity[1] <= 0.0;
            let res = self.move_and_collide(world, false);
            if res.horizontal_collision && self.feet_climbable(world) {
                self.velocity[1] = 0.2;
            }
            self.velocity[0] *= f64::from(drag);
            self.velocity[1] *= f64::from(0.8f32);
            self.velocity[2] *= f64::from(drag);
            if self.attributes.gravity != 0.0 && !self.sprinting {
                let sink = self.attributes.gravity / 16.0;
                self.velocity[1] = if falling
                    && (self.velocity[1] - 0.005).abs() >= 0.003
                    && (self.velocity[1] - sink).abs() < 0.003
                {
                    -0.003
                } else {
                    self.velocity[1] - sink
                };
            }
            if res.horizontal_collision && self.can_hop_out_of_fluid(world) {
                self.velocity[1] = 0.30000001192092896;
            }
            return support.kind;
        }

        if self.in_lava {
            let falling = self.velocity[1] <= 0.0;
            self.move_relative(0.02, strafe, forward);
            let res = self.move_and_collide(world, false);
            let threshold = if self.eye_height() < 0.4 { 0.0 } else { 0.4 };
            if self.lava_height <= threshold {
                self.velocity[0] *= 0.5;
                self.velocity[1] *= f64::from(0.8f32);
                self.velocity[2] *= 0.5;
                if self.attributes.gravity != 0.0 && !self.sprinting {
                    let sink = self.attributes.gravity / 16.0;
                    self.velocity[1] = if falling
                        && (self.velocity[1] - 0.005).abs() >= 0.003
                        && (self.velocity[1] - sink).abs() < 0.003
                    {
                        -0.003
                    } else {
                        self.velocity[1] - sink
                    };
                }
            } else {
                self.velocity[0] *= 0.5;
                self.velocity[1] *= 0.5;
                self.velocity[2] *= 0.5;
            }
            self.velocity[1] -= self.attributes.gravity / 4.0;
            if res.horizontal_collision && self.can_hop_out_of_fluid(world) {
                self.velocity[1] = 0.30000001192092896;
            }
            return BlockKind::Lava;
        }

        if self.fall_flying {
            if self.velocity[1] > GLIDE_FALL_CLAMP_SPEED && self.fall_distance > 1.0 {
                self.fall_distance = 1.0;
            }
            self.apply_elytra_travel();
            let _ = self.move_and_collide(world, false);
            return support.kind;
        }

        let friction = if self.on_ground {
            self.block_below(world).friction
        } else {
            1.0
        };
        let drag_xz = f64::from(friction * 0.91f32);
        let accel = self.effective_ground_speed();
        let move_speed = if self.on_ground {
            let f_cube = friction * friction * friction;
            accel * (0.21600002 / f_cube)
        } else if self.sprinting {
            0.025999999
        } else {
            0.02
        };

        self.move_relative(move_speed, strafe, forward);

        if self.on_climbable {
            self.fall_distance = 0.0;
            self.velocity[0] = self.velocity[0].clamp(-CLIMB_SPEED, CLIMB_SPEED);
            self.velocity[2] = self.velocity[2].clamp(-CLIMB_SPEED, CLIMB_SPEED);
            self.velocity[1] = self.velocity[1].max(-CLIMB_SPEED);
            if input.shift && self.velocity[1] < 0.0 {
                self.velocity[1] = 0.0;
            }
        }

        if self.in_cobweb {
            self.velocity[0] *= 0.25;
            // The vertical factor is a single-precision 0.05 (`cobweb_landing`).
            self.velocity[1] *= f64::from(0.05f32);
            self.velocity[2] *= 0.25;
        }
        if self.in_powder_snow {
            // Single precision 0.9, as the real client has it (`powder_walk`).
            self.velocity[0] *= f64::from(0.9f32);
            self.velocity[1] *= 1.5;
            self.velocity[2] *= f64::from(0.9f32);
        }

        let pre_vy = self.velocity[1];
        let check_edge = self.on_ground && input.shift && self.velocity[1] <= 0.0;
        let res = self.move_and_collide(world, check_edge);

        // A move through powder snow, like one through a web, leaves no motion behind
        // (`powder_fall`: the motion stays at one tick of gravity).
        if self.in_powder_snow {
            self.velocity = [0.0; 3];
            self.fall_distance = 0.0;
        }

        // Leather boots climb out of powder snow like a ladder (`powder_walk_boots`).
        if (res.horizontal_collision || input.jump)
            && (self.feet_climbable(world)
                || (self.wears_leather_boots && (self.powder_last_tick || self.in_powder_snow)))
        {
            self.velocity[1] = 0.2;
        }

        if self.in_cobweb {
            self.velocity = [0.0; 3];
            // Stuck in a cobweb a fall starts over (`cobweb_landing`).
            self.fall_distance = 0.0;
        }

        let speed_factor = f64::from(self.movement_factor(world, |p| p.speed_factor));
        self.velocity[0] *= speed_factor;
        self.velocity[2] *= speed_factor;

        // The bounce is decided by the block landed on, after the move: from above, `support`
        // still names the air the player fell through (`slime_landing`).
        if res.collided_y && pre_vy < 0.0 && !input.shift {
            match self.block_below(world).kind {
                BlockKind::Slime => self.velocity[1] = -pre_vy,
                BlockKind::Bed => self.velocity[1] = -pre_vy * BED_BOUNCE,
                _ => {}
            }
        }

        let slide_scale = self.slide_down_honey(world);

        if self.effects.levitation > 0 {
            self.velocity[1] +=
                (0.05 * f64::from(self.effects.levitation) - self.velocity[1]) * 0.2;
        } else {
            let mut gravity = self.attributes.gravity;
            if self.effects.slow_falling > 0 && self.velocity[1] <= 0.0 {
                gravity = gravity.min(0.01);
            }
            self.velocity[1] -= gravity;
        }

        self.velocity[0] *= drag_xz;
        self.velocity[1] *= 0.9800000190734863;
        self.velocity[2] *= drag_xz;
        // The sideways part of a honey slide lands on the motion after the drag, which is the
        // order of operations that gives the real client's last bit (`honey_wall`).
        if let Some(scale) = slide_scale {
            self.velocity[0] *= scale;
            self.velocity[2] *= scale;
        }

        // Walking on slime slows the player by how little they move vertically, from the
        // motion that is left at the end of the tick (`slime_walk`).
        if self.on_ground && !input.shift && self.velocity[1].abs() < 0.1 {
            let [bx, by, bz] = self.block_below_pos(world);
            if world.block_physics(bx, by, bz).kind == BlockKind::Slime {
                let f = 0.4 + self.velocity[1].abs() * 0.2;
                self.velocity[0] *= f;
                self.velocity[2] *= f;
            }
        }

        support.kind
    }

    fn effective_ground_speed(&self) -> f32 {
        let mut base = self.attributes.movement_speed;
        if self.sprinting {
            base *= 1.0 + SPRINT_SPEED_MODIFIER;
        }
        // Speed and slowness arrive as `movement_speed` modifiers in Update
        // Attributes (`effect.speed`, `effect.slowness`), already in `base`.
        base as f32
    }

    fn apply_elytra_travel(&mut self) {
        let look = view_vector(self.yaw, self.pitch);
        let pitch_rad = self.pitch * DEG_TO_RAD;
        let cos_pitch = f64::from(pitch_rad).cos();
        let cos_sq = cos_pitch * cos_pitch;
        let horiz_look = (look[0] * look[0] + look[2] * look[2]).sqrt();
        let horiz_vel =
            (self.velocity[0] * self.velocity[0] + self.velocity[2] * self.velocity[2]).sqrt();
        let mut gravity = self.attributes.gravity;
        if self.effects.slow_falling > 0 && self.velocity[1] <= 0.0 {
            gravity = gravity.min(0.01);
        }
        self.velocity[1] += gravity * (-1.0 + cos_sq * 0.75);
        if self.velocity[1] < 0.0 && horiz_look > 0.0 {
            let dive = self.velocity[1] * -0.1 * cos_sq;
            self.velocity[0] += look[0] * dive / horiz_look;
            self.velocity[1] += dive;
            self.velocity[2] += look[2] * dive / horiz_look;
        }
        if pitch_rad < 0.0 && horiz_look > 0.0 {
            let climb = horiz_vel * -f64::from(sin(pitch_rad)) * 0.04;
            self.velocity[0] -= look[0] * climb / horiz_look;
            self.velocity[1] += climb * 3.2;
            self.velocity[2] -= look[2] * climb / horiz_look;
        }
        if horiz_look > 0.0 {
            self.velocity[0] += (look[0] / horiz_look * horiz_vel - self.velocity[0]) * 0.1;
            self.velocity[2] += (look[2] / horiz_look * horiz_vel - self.velocity[2]) * 0.1;
        }
        self.velocity[0] *= GLIDE_DRAG_XZ;
        self.velocity[1] *= GLIDE_DRAG_Y;
        self.velocity[2] *= GLIDE_DRAG_XZ;
    }

    /// A Riptide release: adds the launch to the velocity, starts the 20 tick spin and, from
    /// the ground, hops up first.
    pub fn start_riptide(&mut self, level: u8, world: &impl CollisionWorld) {
        let strength = 1.5f32 + 0.75f32 * f32::from(level.saturating_sub(1));
        let yaw = self.yaw * DEG_TO_RAD;
        let pitch = self.pitch * DEG_TO_RAD;
        let x = -sin_wide(yaw) * cos_wide(pitch);
        let y = -sin_wide(pitch);
        let z = cos_wide(yaw) * cos_wide(pitch);
        let scale = strength / sqrt_float(x * x + y * y + z * z);
        self.velocity[0] += f64::from(x * scale);
        self.velocity[1] += f64::from(y * scale);
        self.velocity[2] += f64::from(z * scale);
        self.spin_ticks = SPIN_ATTACK_TICKS;
        if self.on_ground {
            let velocity = self.velocity;
            let (previous, collision) = (self.prev_horizontal_collision, self.horizontal_collision);
            self.velocity = [0.0, RIPTIDE_HOP, 0.0];
            let hop = self.move_and_collide(world, false);
            self.velocity = velocity;
            if hop.collided_y {
                self.velocity[1] = 0.0;
            }
            self.prev_horizontal_collision = previous;
            self.horizontal_collision = collision;
        }
    }

    /// The spin attack's part of a tick, after the move: the box swept from `start` to now
    /// touches a living entity (it bounces the player back and ends the spin) or nothing but a
    /// wall (it ends the spin). Returns the index of the entity hit.
    fn spin_attack_check(&mut self, start: &Aabb, targets: &[SpinTarget]) -> Option<usize> {
        if self.spin_ticks == 0 {
            return None;
        }
        self.spin_ticks -= 1;
        let swept = start.union(&self.aabb());
        let mut touched = false;
        for (index, target) in targets.iter().enumerate() {
            if !swept.intersects(&target.bounds) {
                continue;
            }
            touched = true;
            if target.living {
                self.spin_ticks = 0;
                for axis in &mut self.velocity {
                    *axis *= -0.2;
                }
                return Some(index);
            }
        }
        if !touched && self.horizontal_collision {
            self.spin_ticks = 0;
        }
        None
    }

    fn can_start_gliding(&self) -> bool {
        !self.fall_flying
            && !self.on_climbable
            && !self.in_water
            && !self.on_ground
            && !self.abilities.flying
            && self.effects.levitation == 0
            && self.has_glider
    }

    /// A firework rocket flying with the player pushes it along its look direction.
    pub fn apply_rocket_boost(&mut self) {
        if !self.fall_flying {
            return;
        }
        let look = view_vector(self.yaw, self.pitch);
        for (velocity, look_axis) in self.velocity.iter_mut().zip(look) {
            *velocity += look_axis * 0.1 + (look_axis * 1.5 - *velocity) * 0.5;
        }
    }

    /// After the tick's move, every bubble column block the box overlaps where it ended
    /// pushes the player: up or down, harder where air is above the block.
    fn apply_bubble_columns(&mut self, world: &impl CollisionWorld, start: &Aabb) {
        let now = self.aabb();
        let (min_x, max_x) = (
            floor_double(now.min_x.min(start.min_x) + 1.0e-5),
            floor_double(now.max_x.max(start.max_x) - 1.0e-5),
        );
        let (min_y, max_y) = (
            floor_double(now.min_y + 1.0e-5),
            floor_double(now.max_y - 1.0e-5),
        );
        let (min_z, max_z) = (
            floor_double(now.min_z.min(start.min_z) + 1.0e-5),
            floor_double(now.max_z.max(start.max_z) - 1.0e-5),
        );
        // The cells are taken in the direction the player moved.
        let down = self.move_dy < 0.0;
        for z in min_z..=max_z {
            for step in 0..=(max_y - min_y) {
                let y = if down { max_y - step } else { min_y + step };
                for x in min_x..=max_x {
                    let kind = world.block_physics(x, y, z).kind;
                    if !matches!(
                        kind,
                        BlockKind::BubbleColumnUp | BlockKind::BubbleColumnDown
                    ) {
                        continue;
                    }
                    let above = world.block_physics(x, y + 1, z);
                    let air_above = matches!(above.kind, BlockKind::Air | BlockKind::Passable)
                        && world.fluid_state(x, y + 1, z).is_empty();
                    let vy = self.velocity[1];
                    self.velocity[1] = match (kind, air_above) {
                        (BlockKind::BubbleColumnUp, true) => (vy + 0.1).min(1.8),
                        (BlockKind::BubbleColumnUp, false) => (vy + 0.06).min(0.7),
                        (_, true) => (vy - 0.03).max(-0.9),
                        (_, false) => (vy - 0.03).max(-0.3),
                    };
                }
            }
        }
    }

    /// Whether the box moved on by the leftover velocity and 0.6 above where this tick's move
    /// ended is free of blocks and of any liquid, the ledge hop out of the water.
    fn can_hop_out_of_fluid(&self, world: &impl CollisionWorld) -> bool {
        let shifted = self.aabb().offset(
            self.velocity[0],
            self.velocity[1] + 0.6000000238418579 - self.move_dy,
            self.velocity[2],
        );
        if has_collision(&shifted, world) {
            return false;
        }
        for y in floor_double(shifted.min_y)..=floor_double(shifted.max_y) {
            for z in floor_double(shifted.min_z)..=floor_double(shifted.max_z) {
                for x in floor_double(shifted.min_x)..=floor_double(shifted.max_x) {
                    if world.block_physics(x, y, z).is_liquid() {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// A falling player pressed against the side of a honey block slides at 0.05 a tick: the
    /// move's end sets the fall to that, and a faster fall takes its sideways motion with it
    /// (`honey_wall`).
    fn slide_down_honey(&mut self, world: &impl CollisionWorld) -> Option<f64> {
        if self.on_ground || self.velocity[1] >= -0.08 {
            return None;
        }
        let bounds = self.aabb();
        let eps = f64::from(1.0e-5f32);
        let reach = 0.4375
            + f64::from(
                self.pose
                    .scaled_dimensions(self.attributes.scale as f32)
                    .width,
            ) / 2.0;
        for y in floor_double(bounds.min_y + eps)..=floor_double(bounds.max_y - eps) {
            for z in floor_double(bounds.min_z + eps)..=floor_double(bounds.max_z - eps) {
                for x in floor_double(bounds.min_x + eps)..=floor_double(bounds.max_x - eps) {
                    if world.block_physics(x, y, z).kind != BlockKind::Honey {
                        continue;
                    }
                    if self.position[1] > f64::from(y) + 0.9375 - 1.0e-7 {
                        continue;
                    }
                    let dx = (f64::from(x) + 0.5 - self.position[0]).abs();
                    let dz = (f64::from(z) + 0.5 - self.position[2]).abs();
                    if dx + 1.0e-7 <= reach && dz + 1.0e-7 <= reach {
                        continue;
                    }
                    let scale = (self.velocity[1] < -0.13).then(|| -0.05 / self.velocity[1]);
                    self.velocity[1] = -0.05;
                    self.fall_distance = 0.0;
                    return scale;
                }
            }
        }
        None
    }

    fn movement_factor(
        &self,
        world: &impl CollisionWorld,
        pick: impl Fn(crate::collision::BlockPhysics) -> f32,
    ) -> f32 {
        let x = floor_double(self.position[0]);
        let z = floor_double(self.position[2]);
        let here = world.block_physics(x, floor_double(self.position[1]), z);
        let factor = pick(here);
        if factor != 1.0 || here.is_liquid() {
            return factor;
        }
        let [bx, by, bz] = self.block_below_pos(world);
        pick(world.block_physics(bx, by, bz))
    }

    /// The block whose friction and speed factor move the player: the one under the block
    /// the player rests on, or under the feet in the air.
    fn block_below(&self, world: &impl CollisionWorld) -> crate::collision::BlockPhysics {
        let [x, y, z] = self.block_below_pos(world);
        world.block_physics(x, y, z)
    }

    fn block_below_pos(&self, world: &impl CollisionWorld) -> [i32; 3] {
        const OFFSET: f64 = 0.500001;
        let y = floor_double(self.position[1] - OFFSET);
        if let Some([x, sy, z]) = self.main_support {
            let kind = world.block_physics(x, sy, z).kind;
            return if kind.is_fence_or_wall() {
                [x, sy, z]
            } else {
                [x, y, z]
            };
        }
        let (x, z) = (
            floor_double(self.position[0]),
            floor_double(self.position[2]),
        );
        if world.block_physics(x, y, z).kind == BlockKind::Air
            && world.block_physics(x, y - 1, z).kind.is_fence_or_wall()
        {
            return [x, y - 1, z];
        }
        [x, y, z]
    }

    /// Vanilla's `checkSupportingBlock`, run after each move.
    fn update_main_support(&mut self, world: &impl CollisionWorld, dx: f64, dz: f64) {
        if !self.on_ground {
            self.main_support = None;
            return;
        }
        let found = self.find_support(world, 0.0, 0.0);
        if found.is_some() {
            self.main_support = found;
        } else if self.horizontal_collision {
            self.main_support = self.find_support(world, -dx, -dz);
        }
    }

    /// The block under the feet whose collision touches a sliver just below the box, the
    /// closest to the feet by centre, the lowest position on a tie.
    fn find_support(&self, world: &impl CollisionWorld, ox: f64, oz: f64) -> Option<[i32; 3]> {
        let b = self.aabb();
        let probe = Aabb::new(
            b.min_x + ox,
            b.min_y - 1.0e-6,
            b.min_z + oz,
            b.max_x + ox,
            b.min_y,
            b.max_z + oz,
        );
        let mut boxes = Vec::new();
        let mut best: Option<([i32; 3], f64)> = None;
        for y in floor_double(probe.min_y)..=floor_double(probe.max_y) {
            for z in floor_double(probe.min_z)..=floor_double(probe.max_z) {
                for x in floor_double(probe.min_x)..=floor_double(probe.max_x) {
                    boxes.clear();
                    world.block_boxes(x, y, z, &mut boxes);
                    if !boxes.iter().any(|b| b.intersects(&probe)) {
                        continue;
                    }
                    let d = (f64::from(x) + 0.5 - self.position[0]).powi(2)
                        + (f64::from(y) + 0.5 - self.position[1]).powi(2)
                        + (f64::from(z) + 0.5 - self.position[2]).powi(2);
                    let better = match best {
                        None => true,
                        Some((at, bd)) => d < bd || (d == bd && (y, z, x) < (at[1], at[2], at[0])),
                    };
                    if better {
                        best = Some(([x, y, z], d));
                    }
                }
            }
        }
        best.map(|(pos, _)| pos)
    }

    fn supporting_block(&self, world: &impl CollisionWorld) -> crate::collision::BlockPhysics {
        let x = floor_double(self.position[0]);
        let y = floor_double(self.position[1] - 0.2);
        let z = floor_double(self.position[2]);
        let phys = world.block_physics(x, y, z);
        if phys.is_solid_support() {
            return phys;
        }
        let below = world.block_physics(x, y - 1, z);
        if below.kind.is_fence_or_wall() {
            below
        } else {
            phys
        }
    }

    fn move_relative(&mut self, speed: f32, strafe: f32, forward: f32) {
        let (mut vx, mut vz) = (f64::from(strafe), f64::from(forward));
        let sq = vx * vx + vz * vz;
        if sq < 1.0e-7 {
            return;
        }
        if sq > 1.0 {
            let len = sq.sqrt();
            vx /= len;
            vz /= len;
        }
        let scale = f64::from(speed);
        vx *= scale;
        vz *= scale;
        let rad = self.yaw * DEG_TO_RAD;
        let s = f64::from(sin(rad));
        let c = f64::from(cos(rad));
        self.velocity[0] += vx * c - vz * s;
        self.velocity[2] += vz * c + vx * s;
    }

    fn move_and_collide(
        &mut self,
        world: &impl CollisionWorld,
        check_sneak_edge: bool,
    ) -> crate::collision::CollisionResult {
        let (mut dx, dy, mut dz) = (self.velocity[0], self.velocity[1], self.velocity[2]);
        self.move_velocity = self.velocity;
        let start = self.aabb();
        let view = PowderView {
            inner: world,
            feet_y: self.position[1],
            falling: self.fall_distance > 2.5,
            walker: self.wears_leather_boots && !self.descending,
        };
        let world = &view;
        if check_sneak_edge {
            (dx, dz) = self.back_off_from_edge(dx, dz, world);
        }
        let res = collide_swept(
            &start,
            dx,
            dy,
            dz,
            self.attributes.step_height,
            self.on_ground,
            world,
        );
        self.position[0] += res.dx;
        self.position[1] += res.dy;
        self.position[2] += res.dz;
        self.move_dy = res.dy;
        self.prev_horizontal_collision = self.horizontal_collision;
        self.horizontal_collision = res.horizontal_collision;
        self.minor_horizontal_collision =
            res.horizontal_collision && self.collision_is_minor(res.dx, res.dz);
        self.vertical_collision = res.collided_y;
        self.on_ground = res.collided_y && dy < 0.0;
        self.update_main_support(world, res.dx, res.dz);
        if res.collided_x {
            self.velocity[0] = 0.0;
        }
        if res.collided_y {
            self.velocity[1] = 0.0;
        }
        if res.collided_z {
            self.velocity[2] = 0.0;
        }
        // A player who was out of the water and ends the move in it is pushed there too,
        // before the travel's friction (`flow_jump`, `flow_shallow_jump`).
        if !self.in_water {
            self.push_by_water(world);
        }
        res
    }

    /// A collision is minor when the player still moved, and moved within about 8 degrees
    /// of where the held keys point: brushing a wall or climbing a step, not pushing into it.
    fn collision_is_minor(&self, dx: f64, dz: f64) -> bool {
        // Single precision limits, as the real client compares them.
        const MIN_LENGTH_SQ: f64 = 1.0e-5f32 as f64;
        const MAX_ANGLE: f64 = 0.139_626_34f32 as f64;
        let moved_sq = dx * dx + dz * dz;
        if moved_sq < MIN_LENGTH_SQ {
            return false;
        }
        let rad = self.yaw * DEG_TO_RAD;
        let (s, c) = (f64::from(sin(rad)), f64::from(cos(rad)));
        let (strafe, forward) = (f64::from(self.move_input.0), f64::from(self.move_input.1));
        let g = strafe * c - forward * s;
        let h = forward * c + strafe * s;
        let wanted_sq = g * g + h * h;
        if wanted_sq < MIN_LENGTH_SQ {
            return false;
        }
        ((g * dx + h * dz) / (wanted_sq * moved_sq).sqrt()).acos() < MAX_ANGLE
    }

    fn back_off_from_edge(
        &self,
        mut dx: f64,
        mut dz: f64,
        world: &impl CollisionWorld,
    ) -> (f64, f64) {
        // Only what is under the feet holds the player: a wall beside the body at foot level
        // does not (`1.21.11-sneak-edge`).
        let mut base = self.aabb();
        base.max_y = base.min_y;
        base.min_y -= self.attributes.step_height + 0.01;
        while dx != 0.0 && !has_collision(&base.offset(dx, 0.0, 0.0), world) {
            if dx.abs() <= SNEAK_EDGE_STEP {
                dx = 0.0;
            } else if dx > 0.0 {
                dx -= SNEAK_EDGE_STEP;
            } else {
                dx += SNEAK_EDGE_STEP;
            }
        }
        while dz != 0.0 && !has_collision(&base.offset(0.0, 0.0, dz), world) {
            if dz.abs() <= SNEAK_EDGE_STEP {
                dz = 0.0;
            } else if dz > 0.0 {
                dz -= SNEAK_EDGE_STEP;
            } else {
                dz += SNEAK_EDGE_STEP;
            }
        }
        while dx != 0.0 && dz != 0.0 && !has_collision(&base.offset(dx, 0.0, dz), world) {
            dx = if dx.abs() <= SNEAK_EDGE_STEP {
                0.0
            } else if dx > 0.0 {
                dx - SNEAK_EDGE_STEP
            } else {
                dx + SNEAK_EDGE_STEP
            };
            dz = if dz.abs() <= SNEAK_EDGE_STEP {
                0.0
            } else if dz > 0.0 {
                dz - SNEAK_EDGE_STEP
            } else {
                dz + SNEAK_EDGE_STEP
            };
        }
        (dx, dz)
    }

    fn compute_fall_damage(&self, landed_on: BlockKind) -> f32 {
        let excess = self.fall_distance - self.attributes.safe_fall_distance;
        if excess <= 0.0 {
            return 0.0;
        }
        let mut dmg = excess * self.attributes.fall_damage_multiplier;
        if self.effects.jump_boost > 0 {
            dmg -= f64::from(self.effects.jump_boost);
        }
        if landed_on == BlockKind::Honey {
            dmg *= 0.2;
        }
        (dmg.max(0.0) as f32).ceil()
    }

    /// The server put the player into the bed at `bed`: the real client moves there, looks
    /// level to the south whichever way the bed faces and keeps falling until the mattress
    /// holds it (`1.21.11-survival-loop`, `21_bed_sleep` and `40` to `42`).
    pub fn lie_down(&mut self, bed: [i32; 3]) {
        self.position = [
            f64::from(bed[0]) + 0.5,
            f64::from(bed[1]) + SLEEPING_HEIGHT,
            f64::from(bed[2]) + 0.5,
        ];
        self.velocity[0] = 0.0;
        self.velocity[2] = 0.0;
        self.yaw = 0.0;
        self.pitch = 0.0;
        self.pose = Pose::Sleeping;
    }

    pub fn get_up(&mut self) {
        if self.pose == Pose::Sleeping {
            self.pose = Pose::Standing;
        }
    }

    fn build_move_packet(&mut self) -> Option<MovePacket> {
        self.sent.ticks_since_position += 1;
        let dx = self.position[0] - self.sent.position[0];
        let dy = self.position[1] - self.sent.position[1];
        let dz = self.position[2] - self.sent.position[2];
        let pos_changed = dx * dx + dy * dy + dz * dz > MIN_POS_DELTA_SQ
            || self.sent.ticks_since_position >= MAX_POS_HEARTBEAT;
        let rot_changed = wrap_degrees_f32(self.yaw - self.sent.yaw) != 0.0
            || wrap_degrees_f32(self.pitch - self.sent.pitch) != 0.0;
        let flags = movement_flags(self.on_ground, self.horizontal_collision);
        let status_changed = self.on_ground != self.sent.on_ground
            || self.horizontal_collision != self.sent.horizontal_collision;

        let pkt = match (pos_changed, rot_changed) {
            (true, true) => {
                self.sent.position = self.position;
                self.sent.yaw = self.yaw;
                self.sent.pitch = self.pitch;
                self.sent.ticks_since_position = 0;
                Some(MovePacket::PosRot(MovePlayerPosRot {
                    x: self.position[0],
                    y: self.position[1],
                    z: self.position[2],
                    yaw: self.yaw,
                    pitch: self.pitch,
                    flags,
                }))
            }
            (true, false) => {
                self.sent.position = self.position;
                self.sent.ticks_since_position = 0;
                Some(MovePacket::Pos(MovePlayerPos {
                    x: self.position[0],
                    y: self.position[1],
                    z: self.position[2],
                    flags,
                }))
            }
            (false, true) => {
                self.sent.yaw = self.yaw;
                self.sent.pitch = self.pitch;
                Some(MovePacket::Rot(MovePlayerRot {
                    yaw: self.yaw,
                    pitch: self.pitch,
                    flags,
                }))
            }
            (false, false) if status_changed => {
                Some(MovePacket::StatusOnly(MovePlayerStatusOnly { flags }))
            }
            (false, false) => None,
        };
        self.sent.on_ground = self.on_ground;
        self.sent.horizontal_collision = self.horizontal_collision;
        pkt
    }
}

/// Whether `now` touches powder snow, and whether it touches a powder snow block that `before`
/// did not (boxes shrunk by 1e-5 like the real client's inside-block check).
fn powder_contact(world: &impl CollisionWorld, before: &Aabb, now: &Aabb) -> (bool, bool) {
    const EPS: f64 = 1.0e-5;
    let range = |lo: f64, hi: f64| (floor_double(lo + EPS), floor_double(hi - EPS));
    let (bx0, bx1) = range(before.min_x, before.max_x);
    let (by0, by1) = range(before.min_y, before.max_y);
    let (bz0, bz1) = range(before.min_z, before.max_z);
    let (x0, x1) = range(now.min_x, now.max_x);
    let (y0, y1) = range(now.min_y, now.max_y);
    let (z0, z1) = range(now.min_z, now.max_z);
    let (mut touched, mut entered) = (false, false);
    for y in y0..=y1 {
        for z in z0..=z1 {
            for x in x0..=x1 {
                if world.block_physics(x, y, z).kind != BlockKind::PowderSnow {
                    continue;
                }
                touched = true;
                let was_in = (bx0..=bx1).contains(&x)
                    && (by0..=by1).contains(&y)
                    && (bz0..=bz1).contains(&z);
                entered |= !was_in;
            }
        }
    }
    (touched, entered)
}

/// Whether the water in block `(x, y, z)` reaches up to a box whose bottom is at `min_y`.
/// The height of the water in a block: a full block when water sits above it, else the
/// block's own level.
/// How far the water reaches over the feet of `bounds` (0 when the box touches none): the
/// highest water surface among the blocks the box overlaps, less the feet plus a thousandth.
pub(crate) fn water_depth(world: &impl CollisionWorld, bounds: &Aabb) -> f64 {
    let feet = bounds.min_y + 0.001;
    let (min_x, max_x) = (
        floor_double(bounds.min_x + 0.001),
        (bounds.max_x - 0.001).ceil() as i32,
    );
    let (min_y, max_y) = (floor_double(feet), (bounds.max_y - 0.001).ceil() as i32);
    let (min_z, max_z) = (
        floor_double(bounds.min_z + 0.001),
        (bounds.max_z - 0.001).ceil() as i32,
    );
    let mut depth = 0.0f64;
    for x in min_x..max_x {
        for y in min_y..max_y {
            for z in min_z..max_z {
                if world.fluid_state(x, y, z).is_empty() {
                    continue;
                }
                let top = f64::from(y as f32 + fluid_height(world, x, y, z));
                if top >= feet {
                    depth = depth.max(top - feet);
                }
            }
        }
    }
    depth
}

fn fluid_height(world: &impl CollisionWorld, x: i32, y: i32, z: i32) -> f32 {
    fluid_height_of(world, false, x, y, z)
}

/// The fluid in a block: the water, or the lava when `lava` is set.
pub(crate) fn fluid_in(
    world: &impl CollisionWorld,
    lava: bool,
    x: i32,
    y: i32,
    z: i32,
) -> crate::collision::FluidState {
    if lava {
        world.lava_state(x, y, z)
    } else {
        world.fluid_state(x, y, z)
    }
}

pub(crate) fn fluid_height_of(
    world: &impl CollisionWorld,
    lava: bool,
    x: i32,
    y: i32,
    z: i32,
) -> f32 {
    let fluid = fluid_in(world, lava, x, y, z);
    if fluid.is_empty() {
        0.0
    } else if fluid_in(world, lava, x, y + 1, z).is_empty() {
        fluid.own_height()
    } else {
        1.0
    }
}

/// Whether the water in the block reaches up to `min_y` (a hair above the feet).
fn water_reaches(world: &impl CollisionWorld, x: i32, y: i32, z: i32, min_y: f64) -> bool {
    f64::from(y as f32 + fluid_height(world, x, y, z)) >= min_y + 0.001
}

/// Whether the block stops a mover (a wall of the water's channel).
fn blocks_motion(world: &impl CollisionWorld, x: i32, y: i32, z: i32) -> bool {
    world.block_physics(x, y, z).is_solid_support()
}

/// Whether the block shows a full, sturdy face to water beside it.
fn solid_face(world: &impl CollisionWorld, lava: bool, x: i32, y: i32, z: i32) -> bool {
    fluid_in(world, lava, x, y, z).is_empty()
        && matches!(
            world.block_physics(x, y, z).kind,
            BlockKind::Solid
                | BlockKind::PackedIce
                | BlockKind::BlueIce
                | BlockKind::Slime
                | BlockKind::SoulSoil
        )
}

const HORIZONTAL: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];

/// The unit vector water in the block flows along: towards lower neighbours, down a drop and,
/// for falling water against a wall, straight down.
pub(crate) fn water_flow(
    world: &impl CollisionWorld,
    lava: bool,
    x: i32,
    y: i32,
    z: i32,
) -> [f64; 3] {
    let own = fluid_in(world, lava, x, y, z);
    let (mut fx, mut fz) = (0.0f64, 0.0f64);
    for (dx, dz) in HORIZONTAL {
        let beside = fluid_in(world, lava, x + dx, y, z + dz);
        let mut height = beside.own_height();
        let mut diff = 0.0f32;
        if height == 0.0 {
            if !blocks_motion(world, x + dx, y, z + dz) {
                let below = fluid_in(world, lava, x + dx, y - 1, z + dz);
                height = below.own_height();
                if height > 0.0 {
                    diff = own.own_height() - (height - 0.8888889f32);
                }
            }
        } else {
            diff = own.own_height() - height;
        }
        if diff != 0.0 {
            fx += f64::from(dx) * f64::from(diff);
            fz += f64::from(dz) * f64::from(diff);
        }
    }
    let mut flow = [fx, 0.0, fz];
    if own.falling
        && HORIZONTAL.iter().any(|&(dx, dz)| {
            solid_face(world, lava, x + dx, y, z + dz)
                || solid_face(world, lava, x + dx, y + 1, z + dz)
        })
    {
        let length = (fx * fx + fz * fz).sqrt();
        if length > 0.0 {
            flow = [fx / length, 0.0, fz / length];
        }
        flow[1] -= 6.0;
    }
    let length = (flow[0] * flow[0] + flow[1] * flow[1] + flow[2] * flow[2]).sqrt();
    if length < 1.0e-5 {
        [0.0; 3]
    } else {
        [flow[0] / length, flow[1] / length, flow[2] / length]
    }
}

fn impulses(input: Input) -> (f32, f32) {
    let forward = match (input.forward, input.backward) {
        (true, false) => 1.0,
        (false, true) => -1.0,
        _ => 0.0,
    };
    let strafe = match (input.left, input.right) {
        (true, false) => 1.0,
        (false, true) => -1.0,
        _ => 0.0,
    };
    (forward, strafe)
}

/// The forward and strafe impulses a mount reads from the rider's keys: scaled to 0.98 and kept
/// inside the unit square when two keys are held (the same numbers the rider walks with).
pub fn move_impulses(input: Input) -> (f32, f32) {
    let (mut forward, mut strafe) = impulses(input);
    if forward != 0.0 || strafe != 0.0 {
        let length = sqrt_float(strafe * strafe + forward * forward);
        forward = forward / length * 0.98;
        strafe = strafe / length * 0.98;
        (forward, strafe) = square_movement(forward, strafe);
    }
    (forward, strafe)
}

fn square_movement(forward: f32, strafe: f32) -> (f32, f32) {
    let length = sqrt_float(strafe * strafe + forward * forward);
    if length <= 0.0 {
        return (forward, strafe);
    }
    let inv = 1.0 / length;
    let (ux, uy) = (strafe * inv, forward * inv);
    let (ax, ay) = (ux.abs(), uy.abs());
    let ratio = if ay > ax { ax / ay } else { ay / ax };
    let distance = sqrt_float(1.0 + ratio * ratio);
    let scale = (length * distance).min(1.0);
    (uy * scale, ux * scale)
}

fn rotate_vector(v: [f64; 3], pitch_deg: f32, yaw_deg: f32) -> [f64; 3] {
    let pr = pitch_deg * DEG_TO_RAD;
    let yr = yaw_deg * DEG_TO_RAD;
    let cp = f64::from(cos(pr));
    let sp = f64::from(sin(pr));
    let cy = f64::from(cos(yr));
    let sy = f64::from(sin(yr));

    let y1 = v[1] * cp + v[2] * sp;
    let z1 = v[2] * cp - v[1] * sp;
    let x2 = v[0] * cy - z1 * sy;
    let z2 = v[0] * sy + z1 * cy;
    [x2, y1, z2]
}

/// The world as seen by one walker for powder snow: the block has no collision, except that a
/// falling body (fall distance above 2.5) lands on its top 0.9 and a walker in leather boots
/// stands on a full block when its feet are above that block and it is not sneaking
/// (`powder_fall_far`, `powder_walk_boots`).
/// The world a spectator moves in: loaded where the real one is, and empty.
struct Void<'a, W: CollisionWorld>(&'a W);

impl<W: CollisionWorld> CollisionWorld for Void<'_, W> {
    fn block_physics(&self, _: i32, _: i32, _: i32) -> crate::collision::BlockPhysics {
        crate::collision::BlockPhysics::AIR
    }

    fn block_boxes(&self, _: i32, _: i32, _: i32, _: &mut Vec<Aabb>) {}

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.0.is_loaded(chunk_x, chunk_z)
    }
}

struct PowderView<'a, W: CollisionWorld> {
    inner: &'a W,
    feet_y: f64,
    falling: bool,
    walker: bool,
}

impl<W: CollisionWorld> CollisionWorld for PowderView<'_, W> {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> crate::collision::BlockPhysics {
        self.inner.block_physics(x, y, z)
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        if self.inner.block_physics(x, y, z).kind != BlockKind::PowderSnow {
            self.inner.block_boxes(x, y, z, out);
            return;
        }
        let (bx, by, bz) = (f64::from(x), f64::from(y), f64::from(z));
        if self.falling {
            out.push(Aabb::new(
                bx,
                by,
                bz,
                bx + 1.0,
                by + f64::from(0.9f32),
                bz + 1.0,
            ));
        } else if self.walker && self.feet_y > by + 1.0 - f64::from(1.0e-5f32) {
            out.push(Aabb::new(bx, by, bz, bx + 1.0, by + 1.0, bz + 1.0));
        }
    }

    fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
        self.inner.pick_boxes(x, y, z, out);
    }

    fn is_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.inner.is_loaded(chunk_x, chunk_z)
    }

    fn fluid_state(&self, x: i32, y: i32, z: i32) -> crate::collision::FluidState {
        self.inner.fluid_state(x, y, z)
    }

    fn lava_state(&self, x: i32, y: i32, z: i32) -> crate::collision::FluidState {
        self.inner.lava_state(x, y, z)
    }

    fn dig_world(&self) -> Option<crate::collision::WorldCollider<'_>> {
        self.inner.dig_world()
    }
}

#[cfg(test)]
mod tests {
    use rustc_hash::FxHashMap;

    use super::*;
    use crate::collision::{BlockPhysics, push_block_boxes};

    #[derive(Default)]
    struct TestWorld {
        blocks: FxHashMap<(i32, i32, i32), BlockPhysics>,
    }

    impl TestWorld {
        fn flat(y: i32, radius: i32) -> Self {
            let mut w = Self::default();
            for x in -radius..=radius {
                for z in -radius..=radius {
                    w.blocks.insert((x, y, z), BlockPhysics::SOLID);
                }
            }
            w
        }
    }

    impl CollisionWorld for TestWorld {
        fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
            self.blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(BlockPhysics::AIR)
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    #[test]
    fn walk_sprint_jump_and_wire_packets() {
        let world = TestWorld::flat(0, 32);
        let mut p = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        p.on_ground = true;
        let _ = p.tick(Input::default(), &world);

        let forward_sprint = Input {
            forward: true,
            sprint: true,
            ..Input::default()
        };
        let out1 = p.tick(forward_sprint, &world);
        assert!(out1.input_packet.is_some());
        assert!(matches!(out1.move_packet, Some(MovePacket::Pos(_))));
        assert!(p.sprinting);
        assert!(p.position[2] > 0.5);

        let jump = Input {
            forward: true,
            sprint: true,
            jump: true,
            ..Input::default()
        };
        let _ = p.tick(jump, &world);
        assert!(!p.on_ground);
        assert!(p.position[1] > 1.0);
    }

    #[test]
    fn crouch_and_forced_poses_respect_ceilings_and_edges() {
        let mut world = TestWorld::flat(0, 4);
        let mut p = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        p.on_ground = true;

        // Place ceiling leaving 1.6m vertical gap -> forces Crouching (1.5m).
        world.blocks.insert((0, 3, 0), BlockPhysics::SOLID);
        world.blocks.insert(
            (0, 2, 0),
            BlockPhysics {
                kind: BlockKind::SlabTop,
                ..BlockPhysics::SOLID
            },
        );
        // Gap is 1.0..2.5 = 1.5 -> fits Crouching (1.5) barely or requires Crouching.
        let mut p_crouch = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        p_crouch.on_ground = true;
        let out = p_crouch.tick(Input::default(), &world);
        assert_eq!(p_crouch.pose, Pose::Crouching);
        assert!(out.pose_changed);

        // Place solid block at y=2 (gap = 1.0m) -> forces Swimming crawl (0.6m).
        world.blocks.insert((0, 2, 0), BlockPhysics::SOLID);
        let _ = p.tick(Input::default(), &world);
        assert_eq!(p.pose, Pose::Swimming);

        // Sneaking near the edge of a platform does not walk off.
        let small = TestWorld::flat(0, 0);
        let mut edge = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        edge.on_ground = true;
        let sneak_fwd = Input {
            forward: true,
            shift: true,
            ..Input::default()
        };
        for _ in 0..40 {
            edge.tick(sneak_fwd, &small);
        }
        assert!(edge.on_ground);
        assert!(edge.position[1] >= 1.0);
    }

    #[test]
    fn water_bubble_slime_cobweb_and_sync_position() {
        let mut world = TestWorld::flat(0, 8);
        world.blocks.insert(
            (0, 1, 0),
            BlockPhysics {
                kind: BlockKind::BubbleColumnUp,
                ..BlockPhysics::AIR
            },
        );
        let mut p = Player::new(0.5, 1.0, 0.5, 0.0, 0.0);
        p.tick(Input::default(), &world);
        assert!(p.in_water);
        assert!(p.velocity[1] > 0.0);
        p.tick(Input::default(), &world);
        assert!(p.position[1] > 1.0);

        let sync = SyncPosition {
            teleport_id: 7,
            position: [1.0, 2.0, -3.0],
            motion: [0.5, 0.0, 0.0],
            yaw: 90.0,
            pitch: 10.0,
            relative: REL_X | REL_Z | REL_DELTA_X,
        };
        p.apply_sync_position(&sync);
        assert!((p.position[1] - 2.0).abs() < 1e-9);
        assert_eq!(p.yaw, 90.0);
        assert_eq!(p.pitch, 10.0);
    }

    #[test]
    fn gliding_cannot_start_on_climbable_but_continues_through_it() {
        let mut world = TestWorld::flat(0, 8);
        world.blocks.insert(
            (0, 10, 0),
            BlockPhysics {
                kind: BlockKind::Climbable,
                ..BlockPhysics::AIR
            },
        );
        let jump = Input {
            jump: true,
            ..Input::default()
        };

        let mut on_vine = Player::new(0.5, 10.0, 0.5, 0.0, 0.0);
        on_vine.has_glider = true;
        on_vine.tick(jump, &world);
        assert!(!on_vine.fall_flying);

        let mut gliding = Player::new(0.5, 10.0, 0.5, 0.0, 0.0);
        gliding.has_glider = true;
        gliding.fall_flying = true;
        gliding.pose = Pose::FallFlying;
        gliding.tick(Input::default(), &world);
        assert!(gliding.fall_flying);
        assert_eq!(gliding.pose, Pose::FallFlying);
    }
}
