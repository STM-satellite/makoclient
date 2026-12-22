//! Client-side motion smoothing for tracked entities: network updates arrive at
//! up to 20 Hz while frames render far faster, so positions and rotations are
//! stepped over three ticks (matching vanilla) and sampled with partial ticks.

use mako_protocol::v774::metadata::EntityDataValue;
use rustc_hash::FxHashMap;

use crate::entities::{Entity, EntityStore};

pub const TICK_SECONDS: f64 = 0.05;

const LERP_STEPS: u32 = 3;
const SWING_TICKS: i32 = 6;
const HURT_TICKS: i32 = 10;
/// The living-entity health entry of the entity data.
const HEALTH_INDEX: u8 = 9;
const MAX_CATCH_UP_TICKS: u32 = 10;
/// How far the head may turn from the body, and the head turn that counts as a new rest.
pub const HEAD_LIMIT: f32 = 75.0;
/// The head limit of players and mannequins.
pub const AVATAR_HEAD_LIMIT: f32 = 50.0;
/// How far from a boat's heading its rider may look.
const BOAT_LOOK_LIMIT: f32 = 105.0;
const HEAD_STABLE_TURN: f32 = 15.0;
const HEAD_STABLE_TICKS: u32 = 10;
/// The squared horizontal step from which the body counts the entity as moving (single precision).
const BODY_TURN: f32 = 0.3;
const MOVING_SQ_BODY: f32 = 2.5000003e-7;
const MOVING_SQ: f64 = 0.0025;
/// The pose entity data index and the swimming pose id.
const POSE_INDEX: u8 = 6;
const POSE_SWIMMING: i32 = 3;
const POSE_FALL_FLYING: i32 = 1;
/// The shared flags entry and its gliding bit.
const FLAGS_INDEX: u8 = 0;
const FLAG_GLIDING: u8 = 0x80;
/// The part of the way the elytra wings move toward their spread in a tick.
const WING_EASE: f32 = 0.3;

/// The spread of a glider's wings for the step of one tick: full in level and rising flight,
/// folding as it dives (`1.21.11-model-pose/own_glide.json`).
fn wing_spread(step: [f64; 3]) -> f32 {
    let length = step.iter().map(|v| v * v).sum::<f64>().sqrt();
    if length <= 1e-6 || step[1] >= 0.0 {
        return 1.0;
    }
    (1.0 - (-step[1] / length).powf(1.5)) as f32
}
/// How far the swim lean moves each tick (toward 1 while swimming, toward 0 otherwise).
pub const SWIM_LEAN_STEP: f32 = 0.09;

pub fn wrap_degrees(angle: f32) -> f32 {
    let a = angle % 360.0;
    if a >= 180.0 {
        a - 360.0
    } else if a < -180.0 {
        a + 360.0
    } else {
        a
    }
}

/// Vanilla's `Mth.wrapDegrees(double)`.
fn wrap_degrees_f64(angle: f64) -> f64 {
    let mut a = angle % 360.0;
    if a >= 180.0 {
        a -= 360.0;
    }
    if a < -180.0 {
        a += 360.0;
    }
    a
}

/// One interpolation step toward `to` with `steps` left: the real client moves a double by a
/// fraction `1 / steps` of what is left and stores the result as a float (`interp_1211`).
fn step_angle(from: f32, to: f32, steps: u32) -> f32 {
    let delta = 1.0 / f64::from(steps);
    (f64::from(from) + delta * wrap_degrees_f64(f64::from(to) - f64::from(from))) as f32
}

/// Turns `value` just far enough that it is within `max` degrees of `reference`.
fn rotate_if_necessary(value: f32, reference: f32, max: f32) -> f32 {
    let diff = wrap_degrees(value - reference);
    value - (diff - diff.clamp(-max, max))
}

fn nearest_turn(mut previous: f32, now: f32) -> f32 {
    while now - previous < -180.0 {
        previous -= 360.0;
    }
    while now - previous >= 180.0 {
        previous += 360.0;
    }
    previous
}

fn lerp_angle(from: f32, to: f32, t: f32) -> f32 {
    from + wrap_degrees(to - from) * t
}

/// The share of the way the cape's point closes a tick (fitted on real frames of mannequins moved
/// at 0.1, 0.2 and 0.4 blocks a tick, `1.21.11-shots-cape`).
const CAPE_FOLLOW: f64 = 0.16;
/// Past this the cape's point jumps to the entity.
const CAPE_SNAP: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntityPose {
    pub position: [f64; 3],
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    /// The swing uses the off hand (Animate action 3), so the other arm moves.
    pub swing_off_hand: bool,
    pub hurt: bool,
    /// The swim lean, 0 (upright) to 1 (fully leant), blended by the partial tick.
    pub swim: f32,
    /// Ticks since the shared flags began to say the entity glides, plus the partial tick;
    /// `None` when they do not.
    pub gliding: Option<f32>,
    /// The step of the last tick, blocks.
    pub velocity: [f32; 3],
    /// How far the elytra wings are spread, 0 (folded) to 1.
    pub wing_spread: f32,
    /// How far the entity is ahead of the point its cape hangs toward, in blocks.
    pub cape_lag: [f32; 3],
}

/// The tick values behind a pose, with the previous tick's: the entity's own rotation, head and body
/// yaw, as the real client keeps them (`yRot`, `yRotO`, `yHeadRot`, `yBodyRot` and so on).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RawMotion {
    pub yaw: f32,
    pub prev_yaw: f32,
    pub pitch: f32,
    pub prev_pitch: f32,
    pub head_yaw: f32,
    pub prev_head_yaw: f32,
    pub body_yaw: f32,
    pub prev_body_yaw: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotionEvent {
    Swing,
    SwingOffHand,
    /// The red flash alone (Hurt Animation).
    Hurt,
    /// A Damage Event: the flash and a kick of the limbs.
    Damage,
}

impl MotionEvent {
    /// The event an Animate action starts (0 swings the main hand, 3 the off hand).
    pub const fn from_animation(animation: u8) -> Option<Self> {
        match animation {
            0 => Some(Self::Swing),
            3 => Some(Self::SwingOffHand),
            _ => None,
        }
    }
}

/// The swing fields of one entity as the real client keeps them (`swinging`, `swingTime`,
/// `swingingArm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwingState {
    pub swinging: bool,
    pub ticks: i32,
    pub off_hand: bool,
}

/// The client's sine table (65536 steps), as in `mako-physics-v774::math` (which this crate cannot
/// depend on): the real client turns a seat offset with it, so the positions agree bit for bit.
fn sine_table() -> &'static [f32; 65536] {
    static TABLE: std::sync::OnceLock<Box<[f32; 65536]>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = Box::new([0.0f32; 65536]);
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = (i as f64 * std::f64::consts::PI * 2.0 / 65536.0).sin() as f32;
        }
        table
    })
}

/// Table steps per radian, in double precision (65536 / 2 pi): the angle is widened before the
/// multiply, so a camel turned to exactly 45 degrees lands on the real client's slot.
const TABLE_PER_RADIAN: f64 = 65536.0 / (2.0 * std::f64::consts::PI);

fn table_sin(angle: f32) -> f32 {
    sine_table()[((f64::from(angle) * TABLE_PER_RADIAN) as i64 & 65535) as usize]
}

fn table_cos(angle: f32) -> f32 {
    sine_table()[((f64::from(angle) * TABLE_PER_RADIAN + 16384.0) as i64 & 65535) as usize]
}

/// What differs between entity types in how the real client moves them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionRules {
    /// How far the head may turn from the body.
    pub head_limit: f32,
    /// Whether the swing timer advances. The real client only counts a swing down for the
    /// entities whose per-tick update calls it (players and the hostile mobs); every other living
    /// entity keeps `swingTime` at -1 after an Animate packet and never draws the swing.
    pub ticks_swing: bool,
    /// Where this entity's rider sits, for the vehicle types measured (`ride_matrix`).
    pub seat: Option<Seat>,
    /// Which seat height this entity uses as a rider on a boat, raft or minecart (`rider_class`).
    pub rider: u8,
    /// How far below a living vehicle's attachment point this entity hangs as a rider
    /// (`rider_drop`), scaled for a baby.
    pub rider_drop: f64,
    /// An animal: a chest boat turns its body and head a quarter (`ride_chest_riders`).
    pub animal: bool,
    /// A boat does not turn this one at all (an armor stand, a breeze).
    pub unturned: bool,
    /// Yaw, head and body all take the boat's yaw (an endermite, a silverfish: `ride_chest_riders`).
    pub follows_boat: bool,
    /// How far an animal's head may sit from its body in a chest boat: 15 for a goat, a quarter
    /// turn for the rest (`ride_chest_riders`: the goat's head stands at 165 of a body at 180).
    pub chest_head_limit: f32,
    /// The body never turns and stays at yaw 0 (a shulker, `ride_vehicles`).
    pub body_locked: bool,
    /// The entity's own position and angles are exact each tick, not steps toward network
    /// updates: the local player, whose model is drawn where the camera is.
    pub exact: bool,
}

impl MotionRules {
    pub const DEFAULT: Self = Self {
        head_limit: HEAD_LIMIT,
        ticks_swing: true,
        seat: None,
        rider: 0,
        rider_drop: 0.0,
        animal: false,
        unturned: false,
        follows_boat: false,
        chest_head_limit: 90.0,
        body_locked: false,
        exact: false,
    };
}

/// What a vehicle does to a rider's turning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiderTurn {
    /// The rider keeps its own angles (pig, strider, minecart, ravager).
    Own,
    /// The rider's body turns to the vehicle's yaw (boats).
    Body,
    /// The rider's yaw and body take the vehicle's yaw (horses, camels, llamas).
    Yaw,
    /// Like `Body`, and an animal rider's body and head sit a quarter turn off (chest boats).
    BodyQuarter,
}

/// A rider's seat in a vehicle: the vehicle's attachment height above its feet, and the offset
/// forward (z) and sideways (x) in the vehicle's own frame, turned by its yaw. A rider hangs its
/// own attachment height (`rider_drop`) below the attachment point. Measured in `1.21.11-interp`
/// (`ride_vehicles`, `ride_riders`, `ride_vehicle_riders`, `ride_multi`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub turn: RiderTurn,
    /// The places of the first, second, ... rider (x, z) when the vehicle seats several (a boat
    /// seats two, a camel two, a happy ghast four); the last place serves any more riders.
    pub seats: &'static [[f64; 2]],
    /// How much lower a villager rider sits (a minecart).
    pub villager_extra: f64,
    /// A baby's scale of the sideways and forward places (its height is measured, not scaled).
    pub scale: f64,
}

fn seat(y: f64, z: f64, turn: RiderTurn) -> Option<Seat> {
    Some(Seat {
        x: 0.0,
        y,
        z,
        turn,
        seats: &[],
        villager_extra: 0.0,
        scale: 1.0,
    })
}

/// A boat's seat: the rider turns with the boat; two riders sit 0.2 forward and 0.6 back.
fn boat_seat(y: f64, z: f64) -> Option<Seat> {
    seat(y, z, RiderTurn::Body).map(|s| Seat {
        seats: if z == 0.0 {
            &[
                [0.0, 0.200_000_002_980_232_24],
                [0.0, -0.600_000_023_841_857_9],
            ]
        } else {
            &[]
        },
        ..s
    })
}

/// Living vehicles: attachment height, forward offset and turning of the rider, each measured
/// with a zombie rider on a vehicle of every mob type (`1.21.11-interp` `ride_vehicles`).
/// Sorted by name.
const MOB_SEATS: &[(&str, f64, f64, RiderTurn)] = &[
    ("minecraft:allay", 0.600000023841858, 0.0, RiderTurn::Own),
    (
        "minecraft:armadillo",
        0.649999976158142,
        0.0,
        RiderTurn::Own,
    ),
    (
        "minecraft:armor_stand",
        1.975000023841858,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:axolotl", 0.419999986886978, 0.0, RiderTurn::Own),
    ("minecraft:bat", 0.899999976158142, 0.0, RiderTurn::Own),
    ("minecraft:bee", 0.600000023841858, 0.0, RiderTurn::Own),
    ("minecraft:blaze", 1.799999952316284, 0.0, RiderTurn::Own),
    ("minecraft:bogged", 1.990000009536743, 0.0, RiderTurn::Own),
    ("minecraft:breeze", 1.769999980926514, 0.0, RiderTurn::Own),
    ("minecraft:camel", 2.0, 0.5, RiderTurn::Yaw),
    ("minecraft:camel_husk", 2.0, 0.5, RiderTurn::Yaw),
    ("minecraft:cat", 0.512499988079071, 0.0, RiderTurn::Own),
    ("minecraft:cave_spider", 0.5, 0.0, RiderTurn::Own),
    ("minecraft:chicken", 0.7, -0.1, RiderTurn::Body),
    ("minecraft:cod", 0.300000011920929, 0.0, RiderTurn::Own),
    (
        "minecraft:copper_golem",
        0.980000019073486,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:cow", 1.368749976158142, 0.0, RiderTurn::Own),
    ("minecraft:creaking", 2.700000047683716, 0.0, RiderTurn::Own),
    ("minecraft:creeper", 1.700000047683716, 0.0, RiderTurn::Own),
    ("minecraft:dolphin", 0.600000023841858, 0.0, RiderTurn::Own),
    ("minecraft:donkey", 1.112499952316284, 0.0, RiderTurn::Yaw),
    ("minecraft:drowned", 2.012500047683716, 0.0, RiderTurn::Own),
    (
        "minecraft:elder_guardian",
        2.350625038146973,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:enderman", 2.806250095367432, 0.0, RiderTurn::Own),
    (
        "minecraft:endermite",
        0.237499997019768,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:evoker", 2.0, 0.0, RiderTurn::Own),
    ("minecraft:fox", 0.6375, -0.25, RiderTurn::Own),
    ("minecraft:frog", 0.375, -0.25, RiderTurn::Own),
    ("minecraft:ghast", 4.0625, 0.0, RiderTurn::Own),
    ("minecraft:giant", 12.0, 0.0, RiderTurn::Own),
    (
        "minecraft:glow_squid",
        0.800000011920929,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:goat", 1.112499952316284, 0.0, RiderTurn::Own),
    ("minecraft:guardian", 0.975000023841858, 0.0, RiderTurn::Own),
    ("minecraft:happy_ghast", 4.0, 1.7, RiderTurn::Own),
    ("minecraft:hoglin", 1.493749976158142, 0.0, RiderTurn::Own),
    ("minecraft:horse", 1.443750023841858, 0.0, RiderTurn::Yaw),
    ("minecraft:husk", 2.075000047683716, 0.0, RiderTurn::Own),
    ("minecraft:illusioner", 2.0, 0.0, RiderTurn::Own),
    (
        "minecraft:iron_golem",
        2.700000047683716,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:llama", 1.37, -0.3, RiderTurn::Yaw),
    (
        "minecraft:magma_cube",
        0.504374980926514,
        0.0,
        RiderTurn::Own,
    ),
    (
        "minecraft:mannequin",
        1.799999952316284,
        0.0,
        RiderTurn::Own,
    ),
    (
        "minecraft:mooshroom",
        1.368749976158142,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:mule", 1.212499976158142, 0.0, RiderTurn::Yaw),
    ("minecraft:nautilus", 1.137500047683716, 0.0, RiderTurn::Own),
    ("minecraft:ocelot", 0.637499988079071, 0.0, RiderTurn::Own),
    ("minecraft:panda", 1.25, 0.0, RiderTurn::Own),
    ("minecraft:parched", 1.990000009536743, 0.0, RiderTurn::Own),
    ("minecraft:parrot", 0.4625000059604645, 0.0, RiderTurn::Own),
    ("minecraft:phantom", 0.3375000059604645, 0.0, RiderTurn::Own),
    ("minecraft:pig", 0.868749976158142, 0.0, RiderTurn::Own),
    ("minecraft:piglin", 2.012500047683716, 0.0, RiderTurn::Own),
    (
        "minecraft:piglin_brute",
        2.012500047683716,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:pillager", 2.0, 0.0, RiderTurn::Own),
    (
        "minecraft:polar_bear",
        1.399999976158142,
        0.0,
        RiderTurn::Own,
    ),
    (
        "minecraft:pufferfish",
        0.3499999940395355,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:rabbit", 0.5, 0.0, RiderTurn::Own),
    ("minecraft:ravager", 2.2625, -0.0625, RiderTurn::Own),
    ("minecraft:salmon", 0.4000000059604645, 0.0, RiderTurn::Own),
    ("minecraft:sheep", 1.237499952316284, 0.0, RiderTurn::Own),
    ("minecraft:shulker", 1.0, 0.0, RiderTurn::Own),
    (
        "minecraft:silverfish",
        0.237499997019768,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:skeleton", 1.990000009536743, 0.0, RiderTurn::Own),
    (
        "minecraft:skeleton_horse",
        1.318750023841858,
        0.0,
        RiderTurn::Yaw,
    ),
    ("minecraft:slime", 0.504374980926514, 0.0, RiderTurn::Own),
    ("minecraft:sniffer", 2.09375, 0.0, RiderTurn::Own),
    (
        "minecraft:snow_golem",
        1.899999976158142,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:spider", 0.764999985694885, 0.0, RiderTurn::Own),
    ("minecraft:squid", 0.800000011920929, 0.0, RiderTurn::Own),
    ("minecraft:stray", 1.990000009536743, 0.0, RiderTurn::Own),
    ("minecraft:strider", 1.700000047683716, 0.0, RiderTurn::Own),
    ("minecraft:tadpole", 0.300000011920929, 0.0, RiderTurn::Own),
    ("minecraft:trader_llama", 1.37, -0.3, RiderTurn::Yaw),
    (
        "minecraft:tropical_fish",
        0.4000000059604645,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:turtle", 0.55625, -0.25, RiderTurn::Own),
    ("minecraft:vex", 0.737500011920929, 0.0, RiderTurn::Own),
    ("minecraft:villager", 1.950000047683716, 0.0, RiderTurn::Own),
    ("minecraft:vindicator", 2.0, 0.0, RiderTurn::Own),
    (
        "minecraft:wandering_trader",
        1.950000047683716,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:warden", 3.150000095367432, 0.0, RiderTurn::Own),
    ("minecraft:witch", 2.262500047683716, 0.0, RiderTurn::Own),
    ("minecraft:wither", 3.5, 0.0, RiderTurn::Own),
    (
        "minecraft:wither_skeleton",
        2.400000095367432,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:wolf", 0.81875, -0.0625, RiderTurn::Own),
    ("minecraft:zoglin", 1.493749976158142, 0.0, RiderTurn::Own),
    ("minecraft:zombie", 2.012500047683716, 0.0, RiderTurn::Own),
    (
        "minecraft:zombie_horse",
        1.318750023841858,
        0.0,
        RiderTurn::Yaw,
    ),
    (
        "minecraft:zombie_nautilus",
        1.137500047683716,
        0.0,
        RiderTurn::Own,
    ),
    ("minecraft:zombie_villager", 2.125, 0.0, RiderTurn::Own),
    ("minecraft:zombified_piglin", 2.0, 0.0, RiderTurn::Own),
];

/// Baby vehicles, which are not their adult's seat scaled (a baby horse sits at 0.8625, not half
/// its adult's 1.44375): attachment height and forward offset with a zombie rider, measured with
/// `Age:-24000,IsBaby:1b` mobs (`1.21.11-interp` `ride_baby_vehicles`). Sorted by name; the types
/// not listed seat a baby like an adult.
const BABY_SEATS: &[(&str, f64, f64)] = &[
    ("minecraft:armadillo", 0.390000001192092, 0.0),
    ("minecraft:axolotl", 0.209999993443489, 0.0),
    ("minecraft:bee", 0.300000011920929, 0.0),
    ("minecraft:camel", 0.900000035762787, 0.22499999403953552),
    (
        "minecraft:camel_husk",
        0.900000035762787,
        0.22499999403953552,
    ),
    ("minecraft:cat", 0.2562499940395355, 0.0),
    ("minecraft:chicken", 0.35, -0.05),
    ("minecraft:cow", 0.684374988079071, 0.0),
    ("minecraft:donkey", 0.671875, 0.0),
    ("minecraft:drowned", 1.006250023841858, 0.0),
    ("minecraft:fox", 0.31875, -0.125),
    ("minecraft:goat", 0.556249976158142, 0.0),
    (
        "minecraft:happy_ghast",
        0.949999988079071,
        0.4037499949336052,
    ),
    ("minecraft:hoglin", 0.746874988079071, 0.0),
    ("minecraft:horse", 0.862500011920929, 0.0),
    ("minecraft:husk", 1.006250023841858, 0.0),
    ("minecraft:llama", 0.528750002384186, -0.15000000596046448),
    ("minecraft:mooshroom", 0.684374988079071, 0.0),
    ("minecraft:mule", 0.721875011920929, 0.0),
    ("minecraft:nautilus", 0.568750023841858, 0.0),
    ("minecraft:ocelot", 0.3187499940395355, 0.0),
    ("minecraft:panda", 0.40625, 0.0),
    ("minecraft:pig", 0.434374988079071, 0.0),
    ("minecraft:piglin", 1.006250023841858, 0.0),
    ("minecraft:polar_bear", 0.699999988079071, 0.0),
    ("minecraft:rabbit", 0.25, 0.0),
    ("minecraft:sheep", 0.618749976158142, 0.0),
    ("minecraft:skeleton_horse", 0.784375011920929, 0.0),
    ("minecraft:sniffer", 1.046875, 0.0),
    ("minecraft:strider", 0.850000023841858, 0.0),
    (
        "minecraft:trader_llama",
        0.528750002384186,
        -0.15000000596046448,
    ),
    ("minecraft:turtle", 0.120000006556511, -0.07500000298023224),
    ("minecraft:villager", 0.975000023841858, 0.0),
    ("minecraft:wolf", 0.409375, -0.03125),
    ("minecraft:zoglin", 0.746874988079071, 0.0),
    ("minecraft:zombie", 1.006250023841858, 0.0),
    ("minecraft:zombie_horse", 0.784375011920929, 0.0),
    ("minecraft:zombie_villager", 1.006250023841858, 0.0),
    ("minecraft:zombified_piglin", 1.0, 0.0),
];

/// A minecart's seat: a villager sits 0.1875 lower than the others.
fn cart_seat() -> Option<Seat> {
    seat(0.1875, 0.0, RiderTurn::Own).map(|s| Seat {
        villager_extra: 0.1875,
        ..s
    })
}

/// The seat of a baby of a vehicle type: its own measured one, else the adult's.
pub fn baby_vehicle_seat(name: &str) -> Option<Seat> {
    let adult = vehicle_seat(name)?;
    Some(
        match BABY_SEATS.binary_search_by(|(key, ..)| (*key).cmp(name)) {
            Ok(index) => Seat {
                y: BABY_SEATS[index].1,
                z: BABY_SEATS[index].2,
                scale: f64::from(crate::sizes::baby_hitbox_scale(name)),
                ..adult
            },
            Err(_) => Seat {
                scale: f64::from(crate::sizes::baby_hitbox_scale(name)),
                ..adult
            },
        },
    )
}

/// The seat of a vehicle type (registry name), when it was measured.
pub fn vehicle_seat(name: &str) -> Option<Seat> {
    match name {
        // Boats of every wood, chest boats (the rider sits 0.15 forward, one rider only) and
        // the bamboo rafts, which sit higher (measured in `1.21.11-shots-vehicles/seat_*`).
        "minecraft:bamboo_raft" => boat_seat(0.5, 0.0),
        "minecraft:bamboo_chest_raft" => boat_seat(0.5, f64::from(0.15f32)),
        _ if name.ends_with("_chest_boat") => boat_seat(0.1875, f64::from(0.15f32)).map(|s| Seat {
            turn: RiderTurn::BodyQuarter,
            ..s
        }),
        _ if name.ends_with("_boat") => boat_seat(0.1875, 0.0),
        "minecraft:minecart" => cart_seat(),
        // The other minecarts seat like the plain one (measured with all six variants).
        _ if name.ends_with("_minecart") => cart_seat(),
        _ => MOB_SEATS
            .binary_search_by(|(key, ..)| (*key).cmp(name))
            .ok()
            .map(|index| {
                let (_, attach, z, turn) = MOB_SEATS[index];
                Seat {
                    x: 0.0,
                    y: attach,
                    z,
                    turn,
                    seats: match name {
                        "minecraft:camel" | "minecraft:camel_husk" => {
                            &[[0.0, 0.5], [0.0, -0.699_999_988_079_071]]
                        }
                        "minecraft:happy_ghast" => {
                            &[[0.0, 1.7], [-1.7, 0.0], [0.0, -1.7], [1.7, 0.0]]
                        }
                        _ => &[],
                    },
                    villager_extra: 0.0,
                    scale: 1.0,
                }
            }),
    }
}

/// Which of the three measured riders a type sits like: a zombie (also any type not measured),
/// a mannequin or a villager.
/// Animals (`ride_chest_riders`: the types a chest boat turns a quarter, measured with every mob).
fn is_animal(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:").unwrap_or(name),
        "pig"
            | "zombie_horse"
            | "skeleton_horse"
            | "armadillo"
            | "axolotl"
            | "bee"
            | "chicken"
            | "cow"
            | "mooshroom"
            | "fox"
            | "frog"
            | "llama"
            | "trader_llama"
            | "polar_bear"
            | "sniffer"
            | "turtle"
            | "zombie_nautilus"
            | "nautilus"
            | "camel"
            | "camel_husk"
            | "donkey"
            | "mule"
            | "horse"
            | "goat"
            | "happy_ghast"
            | "hoglin"
            | "ocelot"
            | "cat"
            | "panda"
            | "rabbit"
            | "sheep"
            | "strider"
            | "wolf"
            | "parrot"
    )
}

fn rider_class(name: &str) -> u8 {
    match name {
        "minecraft:mannequin" | "minecraft:player" => 1,
        "minecraft:villager" => 2,
        _ => 0,
    }
}

/// How far below a living vehicle's attachment point a rider of this type hangs (its own
/// attachment height), measured with every mob type on a pig (`1.21.11-interp` `ride_riders`);
/// zero for the types that are not listed.
fn rider_drop(name: &str) -> f64 {
    match name {
        "minecraft:mannequin" | "minecraft:player" => 0.6,
        "minecraft:zombie"
        | "minecraft:husk"
        | "minecraft:drowned"
        | "minecraft:zombie_villager"
        | "minecraft:zombified_piglin"
        | "minecraft:piglin"
        | "minecraft:piglin_brute"
        | "minecraft:skeleton"
        | "minecraft:stray"
        | "minecraft:bogged"
        | "minecraft:parched" => f64::from(0.7f32),
        "minecraft:evoker"
        | "minecraft:illusioner"
        | "minecraft:pillager"
        | "minecraft:vindicator" => f64::from(0.6f32),
        "minecraft:allay" | "minecraft:vex" => f64::from(-0.04f32),
        "minecraft:ghast" | "minecraft:happy_ghast" => -0.5,
        "minecraft:giant" => 3.75,
        "minecraft:phantom" => 0.125,
        "minecraft:spider" => 0.3125,
        "minecraft:wither_skeleton" => 0.875,
        _ => 0.0,
    }
}

/// The rules of an entity type by its registry name.
pub fn motion_rules(name: &str) -> MotionRules {
    motion_rules_aged(name, false)
}

/// The rules of this entity: its type's, for a baby when its baby flag is set.
pub fn motion_rules_for(name: &str, entity: &Entity) -> MotionRules {
    let baby = crate::sizes::baby_metadata_index(name).is_some_and(|index| {
        matches!(
            entity.metadata.get(&index),
            Some(mako_protocol::v774::metadata::EntityDataValue::Boolean(
                true
            ))
        )
    });
    motion_rules_aged(name, baby)
}

/// The rules of an entity type, grown up or a baby (a baby's seat is lower and its rider's
/// attachment is scaled).
pub fn motion_rules_aged(name: &str, baby: bool) -> MotionRules {
    let scale = if baby {
        crate::sizes::baby_hitbox_scale(name)
    } else {
        1.0
    };
    MotionRules {
        head_limit: if matches!(name, "minecraft:player" | "minecraft:mannequin") {
            AVATAR_HEAD_LIMIT
        } else if name == "minecraft:happy_ghast" {
            // The body is always where it looks (`ride_gaps`: turned 30, 60, 90 by packets).
            0.0
        } else {
            HEAD_LIMIT
        },
        ticks_swing: !STILL_SWING_TYPES.contains(&name),
        seat: if baby {
            baby_vehicle_seat(name)
        } else {
            vehicle_seat(name)
        },
        rider: rider_class(name),
        rider_drop: rider_drop(name) * f64::from(scale),
        animal: is_animal(name),
        unturned: matches!(name, "minecraft:armor_stand" | "minecraft:breeze"),
        follows_boat: matches!(name, "minecraft:endermite" | "minecraft:silverfish"),
        chest_head_limit: if name == "minecraft:goat" { 15.0 } else { 90.0 },
        body_locked: name == "minecraft:shulker",
        exact: false,
    }
}

/// The limb swing a Damage Event starts, which then dies away like a walk that stopped
/// (`hurt` trace: 0.9, 0.54, 0.324 over the next ticks).
const DAMAGE_LIMB_AMOUNT: f32 = 1.5;

/// Entity types whose swing the real client never counts down (measured: after an Animate
/// packet `swingTime` stays -1; the `swing_types`, `swing_empty_hands` and `swing_rest` traces).
/// Every other living type was measured too and does count down.
const STILL_SWING_TYPES: &[&str] = &[
    "minecraft:allay",
    "minecraft:armadillo",
    "minecraft:armor_stand",
    "minecraft:axolotl",
    "minecraft:bat",
    "minecraft:bee",
    "minecraft:camel",
    "minecraft:camel_husk",
    "minecraft:cat",
    "minecraft:chicken",
    "minecraft:cod",
    "minecraft:copper_golem",
    "minecraft:cow",
    "minecraft:dolphin",
    "minecraft:donkey",
    "minecraft:ender_dragon",
    "minecraft:fox",
    "minecraft:frog",
    "minecraft:ghast",
    "minecraft:glow_squid",
    "minecraft:goat",
    "minecraft:happy_ghast",
    "minecraft:hoglin",
    "minecraft:horse",
    "minecraft:iron_golem",
    "minecraft:llama",
    "minecraft:magma_cube",
    "minecraft:mannequin",
    "minecraft:mooshroom",
    "minecraft:mule",
    "minecraft:nautilus",
    "minecraft:ocelot",
    "minecraft:panda",
    "minecraft:parrot",
    "minecraft:phantom",
    "minecraft:pig",
    "minecraft:polar_bear",
    "minecraft:pufferfish",
    "minecraft:rabbit",
    "minecraft:salmon",
    "minecraft:sheep",
    "minecraft:shulker",
    "minecraft:skeleton_horse",
    "minecraft:slime",
    "minecraft:sniffer",
    "minecraft:snow_golem",
    "minecraft:squid",
    "minecraft:strider",
    "minecraft:tadpole",
    "minecraft:trader_llama",
    "minecraft:tropical_fish",
    "minecraft:turtle",
    "minecraft:villager",
    "minecraft:wandering_trader",
    "minecraft:wolf",
    "minecraft:zombie_horse",
    "minecraft:zombie_nautilus",
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Motion {
    uuid: u128,
    seen: ([f64; 3], f32, f32),
    target: [f64; 3],
    target_yaw: f32,
    target_pitch: f32,
    steps: u32,
    /// The teleports of the entity seen so far, and the ticks left of the walk a new one skips.
    seen_teleports: u32,
    jump_ticks: u32,
    seen_head: f32,
    target_head: f32,
    head_steps: u32,
    /// Steps left of the yaw and pitch lerp (a rider's position lerp stops, its turning does not).
    turn_steps: u32,
    last_stable_head: f32,
    head_stable: u32,
    head_limit: f32,
    pos: [f64; 3],
    prev_pos: [f64; 3],
    yaw: f32,
    prev_yaw: f32,
    pitch: f32,
    prev_pitch: f32,
    head_yaw: f32,
    prev_head_yaw: f32,
    body_yaw: f32,
    prev_body_yaw: f32,
    limb_swing: f32,
    limb_amount: f32,
    prev_limb_amount: f32,
    ticks_swing: bool,
    swinging: bool,
    swing_off_hand: bool,
    swing_ticks: i32,
    swing: f32,
    prev_swing: f32,
    hurt_time: i32,
    death_time: i32,
    age: u32,
    swim: f32,
    prev_swim: f32,
    gliding: Option<u32>,
    wing_spread: f32,
    prev_wing_spread: f32,
    /// The point the cape trails toward: it closes on the entity by `CAPE_FOLLOW` a tick.
    cape_chase: [f64; 3],
    prev_cape_lag: [f64; 3],
    cape_lag: [f64; 3],
    seat: Option<Seat>,
    rider: u8,
    rider_drop: f64,
    animal: bool,
    unturned: bool,
    follows_boat: bool,
    chest_head_limit: f32,
    /// The quarter turn of a chest boat was applied to this rider.
    quartered: bool,
    /// Head and body angles of the last tick it was not riding.
    free_look: [f32; 2],
    body_locked: bool,
    exact: bool,
    /// Seated in a vehicle this tick (and the tick before).
    riding: bool,
    was_riding: bool,
    /// Something rides this entity (set by its rider each tick): its body stays where it was.
    carrying: bool,
    seat_offset: bool,
}

impl Motion {
    pub fn new(entity: &Entity) -> Self {
        Self {
            uuid: entity.uuid,
            seen: (entity.position, entity.yaw, entity.pitch),
            seen_teleports: entity.teleports,
            jump_ticks: 0,
            target: entity.position,
            target_yaw: entity.yaw,
            target_pitch: entity.pitch,
            steps: 0,
            seen_head: entity.head_yaw,
            target_head: entity.head_yaw,
            head_steps: 0,
            turn_steps: 0,
            last_stable_head: entity.head_yaw,
            head_stable: 0,
            head_limit: HEAD_LIMIT,
            pos: entity.position,
            prev_pos: entity.position,
            yaw: entity.yaw,
            prev_yaw: entity.yaw,
            pitch: entity.pitch,
            prev_pitch: entity.pitch,
            head_yaw: entity.head_yaw,
            prev_head_yaw: entity.head_yaw,
            // A living entity starts with its body turned where its head looks (the spawn
            // packet's head yaw), whatever its own yaw (a goat, `ride_vehicles`).
            body_yaw: entity.head_yaw,
            prev_body_yaw: entity.head_yaw,
            limb_swing: 0.0,
            limb_amount: 0.0,
            prev_limb_amount: 0.0,
            ticks_swing: true,
            swinging: false,
            swing_off_hand: false,
            swing_ticks: 0,
            swing: 0.0,
            prev_swing: 0.0,
            hurt_time: 0,
            death_time: 0,
            age: 0,
            swim: 0.0,
            prev_swim: 0.0,
            gliding: None,
            wing_spread: 0.0,
            prev_wing_spread: 0.0,
            cape_chase: entity.position,
            prev_cape_lag: [0.0; 3],
            cape_lag: [0.0; 3],
            seat: None,
            rider: 0,
            rider_drop: 0.0,
            animal: false,
            unturned: false,
            follows_boat: false,
            chest_head_limit: 90.0,
            quartered: false,
            free_look: [0.0; 2],
            body_locked: false,
            exact: false,
            riding: false,
            was_riding: false,
            carrying: false,
            seat_offset: false,
        }
    }

    fn apply_rules(&mut self, rules: MotionRules) {
        self.head_limit = rules.head_limit;
        self.ticks_swing = rules.ticks_swing;
        self.seat = rules.seat;
        self.rider = rules.rider;
        self.rider_drop = rules.rider_drop;
        self.animal = rules.animal;
        self.unturned = rules.unturned;
        self.follows_boat = rules.follows_boat;
        self.chest_head_limit = rules.chest_head_limit;
        self.body_locked = rules.body_locked;
        if rules.body_locked {
            self.body_yaw = 0.0;
            self.prev_body_yaw = 0.0;
        }
        self.exact = rules.exact;
    }

    /// Whether this tick it sits in a seat with a sideways or forward offset (which the real client
    /// turns with its own sine table, so positions agree to a few millionths only).
    pub fn rides_offset(&self) -> bool {
        self.riding && self.seat_offset
    }

    /// Sits this entity in `vehicle`'s seat for the tick: the position follows the vehicle's, the
    /// interpolation toward packet positions stops, and the vehicle may turn the rider.
    fn ride(&mut self, vehicle: &Motion, seat: Seat) {
        let angle = -vehicle.yaw * (std::f32::consts::PI / 180.0);
        let (sin, cos) = (f64::from(table_sin(angle)), f64::from(table_cos(angle)));
        let (x, z) = (seat.x, seat.z);
        let villager = if self.rider == 2 {
            seat.villager_extra
        } else {
            0.0
        };
        let y = vehicle.pos[1] + seat.y - self.rider_drop - villager;
        self.pos = [
            vehicle.pos[0] + x * cos + z * sin,
            y,
            vehicle.pos[2] + z * cos - x * sin,
        ];
        self.steps = 0;
        self.seat_offset = seat.x != 0.0 || seat.z != 0.0;
        match seat.turn {
            RiderTurn::Own => {}
            // An armor stand and a breeze are never turned by a boat (`ride_chest_riders`).
            RiderTurn::Body | RiderTurn::BodyQuarter if self.unturned => {}
            RiderTurn::Body | RiderTurn::BodyQuarter => {
                if seat.turn == RiderTurn::BodyQuarter && self.animal {
                    // The quarter turn comes as it mounts (the head a quarter off the look, the
                    // body off the boat's); the previous angles are those before the mount.
                    if !self.quartered {
                        [self.prev_head_yaw, self.prev_body_yaw] = self.free_look;
                        self.quartered = true;
                    }
                    self.body_yaw = vehicle.yaw + 90.0;
                    self.head_yaw =
                        rotate_if_necessary(self.yaw + 90.0, self.body_yaw, self.chest_head_limit);
                } else if seat.turn == RiderTurn::BodyQuarter && self.follows_boat {
                    self.yaw = vehicle.yaw;
                    self.head_yaw = vehicle.yaw;
                    self.body_yaw = vehicle.yaw;
                } else {
                    self.body_yaw = vehicle.yaw;
                    // The rider may look at most 105 degrees away from the boat: a look further
                    // off is pulled back, moving the previous look and the head's look with it
                    // (`ride_gaps`).
                    let off = wrap_degrees(vehicle.yaw - self.yaw);
                    let over = off - off.clamp(-BOAT_LOOK_LIMIT, BOAT_LOOK_LIMIT);
                    if over != 0.0 {
                        self.yaw += over;
                        self.prev_yaw += over;
                        self.head_yaw += over;
                    }
                }
            }
            // The rider takes the vehicle's look as it mounts and keeps it after (`ride_gaps`: a
            // donkey turned 30, 60 and 90 degrees under its rider leaves the rider at 0).
            RiderTurn::Yaw => {
                if !self.was_riding {
                    self.yaw = vehicle.yaw;
                    self.prev_yaw = vehicle.yaw;
                    self.body_yaw = vehicle.yaw;
                }
            }
        }
        self.riding = true;
    }

    pub fn event(&mut self, event: MotionEvent) {
        match event {
            MotionEvent::Swing | MotionEvent::SwingOffHand => {
                if !self.swinging || self.swing_ticks >= SWING_TICKS / 2 || self.swing_ticks < 0 {
                    self.swing_ticks = -1;
                    self.swinging = true;
                    self.swing_off_hand = event == MotionEvent::SwingOffHand;
                }
            }
            MotionEvent::Hurt => self.hurt_time = HURT_TICKS,
            MotionEvent::Damage => {
                self.hurt_time = HURT_TICKS;
                self.limb_amount = DAMAGE_LIMB_AMOUNT;
            }
        }
    }

    pub fn tick(&mut self, entity: &Entity) {
        let seen = (entity.position, entity.yaw, entity.pitch);
        if entity.teleports != self.seen_teleports {
            // The real client turns no body toward a teleport (measured: a player moved 6.5 blocks
            // in three steps kept its body 50 degrees behind the head), so the lerp does not count
            // as walking.
            self.seen_teleports = entity.teleports;
            self.jump_ticks = LERP_STEPS;
        }
        if seen != self.seen {
            self.seen = seen;
            self.target = entity.position;
            self.target_yaw = entity.yaw;
            self.target_pitch = entity.pitch;
            self.steps = LERP_STEPS;
            self.turn_steps = LERP_STEPS;
        }

        if entity.head_yaw != self.seen_head {
            self.seen_head = entity.head_yaw;
            self.target_head = entity.head_yaw;
            self.head_steps = LERP_STEPS;
        }

        self.was_riding = self.riding;
        if !self.riding {
            self.quartered = false;
            self.free_look = [self.head_yaw, self.body_yaw];
        }
        self.riding = false;
        self.prev_pos = self.pos;
        self.prev_yaw = self.yaw;
        self.prev_pitch = self.pitch;
        self.prev_head_yaw = self.head_yaw;
        self.prev_body_yaw = self.body_yaw;
        self.prev_limb_amount = self.limb_amount;
        self.prev_swing = self.swing;
        self.prev_swim = self.swim;
        let flying = matches!(
            entity.metadata.get(&FLAGS_INDEX),
            Some(EntityDataValue::Byte(flags)) if *flags as u8 & FLAG_GLIDING != 0
        );
        self.gliding = flying.then(|| self.gliding.map_or(0, |ticks| ticks.saturating_add(1)));
        // The swim stroke follows the pose: swimming, or the gliding pose without the gliding
        // flag (a mannequin posed by a command).
        let swimming = match entity.metadata.get(&POSE_INDEX) {
            Some(EntityDataValue::Pose(POSE_SWIMMING)) => true,
            Some(EntityDataValue::Pose(POSE_FALL_FLYING)) => !flying,
            _ => false,
        };
        self.swim = if swimming {
            (self.swim + SWIM_LEAN_STEP).min(1.0)
        } else {
            (self.swim - SWIM_LEAN_STEP).max(0.0)
        };

        if self.exact {
            self.pos = entity.position;
            self.yaw = entity.yaw;
            self.pitch = entity.pitch;
            self.head_yaw = entity.head_yaw;
            self.steps = 0;
            self.turn_steps = 0;
            self.head_steps = 0;
        }
        if self.steps > 0 {
            let delta = 1.0 / f64::from(self.steps);
            for (p, t) in self.pos.iter_mut().zip(self.target) {
                *p += (t - *p) * delta;
            }
            self.steps -= 1;
        }
        if self.turn_steps > 0 {
            let delta = 1.0 / f64::from(self.turn_steps);
            self.yaw = step_angle(self.yaw, self.target_yaw, self.turn_steps) % 360.0;
            self.pitch = (f64::from(self.pitch)
                + delta * (f64::from(self.target_pitch) - f64::from(self.pitch)))
                as f32;
            self.pitch %= 360.0;
            self.turn_steps -= 1;
        }
        if self.head_steps > 0 {
            self.head_yaw = step_angle(self.head_yaw, self.target_head, self.head_steps);
            self.head_steps -= 1;
        }

        if self.ticks_swing {
            if self.swinging {
                self.swing_ticks += 1;
                if self.swing_ticks >= SWING_TICKS {
                    self.swing_ticks = 0;
                    self.swinging = false;
                }
            } else {
                self.swing_ticks = 0;
            }
            self.swing = self.swing_ticks as f32 / SWING_TICKS as f32;
        }

        let dx = self.pos[0] - self.prev_pos[0];
        let dz = self.pos[2] - self.prev_pos[2];
        let moved_sq = dx * dx + dz * dz;
        let walking = if self.jump_ticks > 0 {
            self.jump_ticks -= 1;
            false
        } else {
            true
        };

        if !self.was_riding && !(self.carrying && self.head_limit != 0.0) {
            if walking || self.head_limit != AVATAR_HEAD_LIMIT {
                self.turn_body(moved_sq, dx, dz);
            } else {
                self.turn_body(0.0, 0.0, 0.0);
            }
        }
        self.carrying = false;
        // The previous angles are moved by whole turns to sit within half a turn of the
        // new ones, so a blend between them never spins the long way round.
        self.prev_yaw = nearest_turn(self.prev_yaw, self.yaw);
        self.prev_pitch = nearest_turn(self.prev_pitch, self.pitch);
        self.prev_head_yaw = nearest_turn(self.prev_head_yaw, self.head_yaw);
        self.prev_body_yaw = nearest_turn(self.prev_body_yaw, self.body_yaw);

        self.prev_wing_spread = self.wing_spread;
        let spread = if self.gliding.is_some() {
            wing_spread(std::array::from_fn(|i| self.pos[i] - self.prev_pos[i]))
        } else {
            0.0
        };
        self.wing_spread += (spread - self.wing_spread) * WING_EASE;

        let speed = ((moved_sq.sqrt() * 4.0) as f32).min(1.0);
        self.limb_amount += (speed - self.limb_amount) * 0.4;
        self.limb_swing += self.limb_amount;
        // The legs of the dead stop where they started (`hurt` trace).
        if matches!(entity.metadata.get(&HEALTH_INDEX), Some(EntityDataValue::Float(health)) if *health <= 0.0)
        {
            self.limb_amount = 0.0;
            self.limb_swing = 0.0;
        }

        if self.hurt_time > 0 {
            self.hurt_time -= 1;
        }
        // A living entity whose health (entity data 9) is zero or less keeps flashing red while
        // the server lets it lie there: the real client counts its death time up every tick.
        if matches!(entity.metadata.get(&HEALTH_INDEX), Some(EntityDataValue::Float(health)) if *health <= 0.0)
        {
            self.death_time = self.death_time.saturating_add(1);
        }
        self.age = self.age.wrapping_add(1);
    }

    /// The body follows the head the way the real client turns it (`interp_1211`): a moving
    /// entity faces where it looks and its head may stray 75 degrees; a standing one keeps its
    /// body until the head has turned 15 degrees from where it last rested, then lets the body
    /// trail 75 degrees behind, and after ten still ticks pulls the body round to the head over
    /// another ten.
    fn turn_body(&mut self, moved_sq: f64, dx: f64, dz: f64) {
        if self.body_locked {
            return;
        }
        if self.head_limit == 0.0 {
            self.body_yaw = self.head_yaw;
            return;
        }
        if self.head_limit == AVATAR_HEAD_LIMIT {
            // Players and mannequins turn the body toward where they walk and let it trail
            // the look by at most 50 degrees (`mannequin_spin`).
            let mut facing = self.body_yaw;
            if moved_sq > MOVING_SQ {
                facing = (dz.atan2(dx).to_degrees() - 90.0) as f32;
                // Walking backwards: more than a quarter turn from where it looks, the body
                // faces the other way along the walk (`mannequin_walk_back`, `_diagonal`).
                if wrap_degrees(facing - self.yaw).abs() > 90.0 {
                    facing += 180.0;
                }
            }
            if self.swing > 0.0 {
                facing = self.yaw;
            }
            self.body_yaw += wrap_degrees(facing - self.body_yaw) * BODY_TURN;
            self.body_yaw = rotate_if_necessary(self.body_yaw, self.yaw, AVATAR_HEAD_LIMIT);
            return;
        }
        if moved_sq > f64::from(MOVING_SQ_BODY) || self.swing > 0.0 {
            self.body_yaw = self.yaw;
            self.head_yaw = rotate_if_necessary(self.head_yaw, self.body_yaw, self.head_limit);
            self.last_stable_head = self.head_yaw;
            self.head_stable = 0;
        } else if (self.head_yaw - self.last_stable_head).abs() > HEAD_STABLE_TURN {
            self.head_stable = 0;
            self.last_stable_head = self.head_yaw;
            self.body_yaw = rotate_if_necessary(self.body_yaw, self.head_yaw, self.head_limit);
        } else {
            self.head_stable += 1;
            if self.head_stable > HEAD_STABLE_TICKS {
                let ramp = ((self.head_stable - HEAD_STABLE_TICKS) as f32 / 10.0).clamp(0.0, 1.0);
                self.body_yaw = rotate_if_necessary(
                    self.body_yaw,
                    self.head_yaw,
                    self.head_limit * (1.0 - ramp),
                );
            }
        }
    }

    pub fn raw(&self) -> RawMotion {
        RawMotion {
            yaw: self.yaw,
            prev_yaw: self.prev_yaw,
            pitch: self.pitch,
            prev_pitch: self.prev_pitch,
            head_yaw: self.head_yaw,
            prev_head_yaw: self.prev_head_yaw,
            body_yaw: self.body_yaw,
            prev_body_yaw: self.prev_body_yaw,
        }
    }

    /// The swing fields and the hurt countdown the real client keeps (`swinging`, `swingTime`,
    /// `swingingArm`, `hurtTime`).
    pub fn swing_state(&self) -> SwingState {
        SwingState {
            swinging: self.swinging,
            ticks: self.swing_ticks,
            off_hand: self.swing_off_hand,
        }
    }

    /// How hard the limbs swing and how far through their cycle they are, as of this tick.
    pub fn walk(&self) -> (f32, f32) {
        (self.limb_amount, self.limb_swing)
    }

    pub fn hurt_time(&self) -> i32 {
        self.hurt_time
    }

    /// Ticks since the entity's health went to zero (0 while it lives).
    pub fn death_time(&self) -> i32 {
        self.death_time
    }

    fn follow_cape(&mut self) {
        self.prev_cape_lag = self.cape_lag;
        for ((chase, lag), pos) in self
            .cape_chase
            .iter_mut()
            .zip(&mut self.cape_lag)
            .zip(self.pos)
        {
            if (pos - *chase).abs() > CAPE_SNAP {
                *chase = pos;
            }
            *chase += (pos - *chase) * CAPE_FOLLOW;
            *lag = pos - *chase;
        }
    }

    pub fn sample(&self, t: f32) -> EntityPose {
        let lerp = |a: f64, b: f64| a + (b - a) * f64::from(t);
        let body_yaw = lerp_angle(self.prev_body_yaw, self.body_yaw, t);
        let head_yaw = lerp_angle(self.prev_head_yaw, self.head_yaw, t);
        let mut swing_delta = self.swing - self.prev_swing;
        if swing_delta < 0.0 {
            swing_delta += 1.0;
        }
        let limb_amount =
            (self.prev_limb_amount + (self.limb_amount - self.prev_limb_amount) * t).min(1.0);
        EntityPose {
            position: [
                lerp(self.prev_pos[0], self.pos[0]),
                lerp(self.prev_pos[1], self.pos[1]),
                lerp(self.prev_pos[2], self.pos[2]),
            ],
            body_yaw,
            head_yaw: wrap_degrees(head_yaw - body_yaw),
            pitch: self.prev_pitch + (self.pitch - self.prev_pitch) * t,
            limb_swing: self.limb_swing - self.limb_amount * (1.0 - t),
            limb_amount,
            age: self.age as f32 + t,
            swing: self.prev_swing + swing_delta * t,
            swing_off_hand: self.swing_off_hand,
            hurt: self.hurt_time > 0 || self.death_time > 0,
            swim: self.prev_swim + (self.swim - self.prev_swim) * t,
            gliding: self.gliding.map(|ticks| ticks as f32 + t),
            velocity: std::array::from_fn(|i| (self.pos[i] - self.prev_pos[i]) as f32),
            wing_spread: self.prev_wing_spread + (self.wing_spread - self.prev_wing_spread) * t,
            cape_lag: std::array::from_fn(|i| lerp(self.prev_cape_lag[i], self.cape_lag[i]) as f32),
        }
    }
}

#[derive(Debug, Default)]
pub struct Motions {
    accumulator: f64,
    motions: FxHashMap<i32, Motion>,
    /// Scratch for `seat_riders`: (vehicle, passenger) pairs of the tick.
    riders: Vec<(i32, i32)>,
}

impl Motions {
    pub fn clear(&mut self) {
        self.motions.clear();
        self.accumulator = 0.0;
    }

    pub fn track(&mut self, entities: &EntityStore) {
        self.track_with(entities, |_| HEAD_LIMIT);
    }

    /// Like `track`, with each entity's head limit (players and mannequins turn their heads
    /// 50 degrees from the body, everything else 75).
    pub fn track_with(&mut self, entities: &EntityStore, head_limit: impl Fn(&Entity) -> f32) {
        self.track_rules(entities, |entity| MotionRules {
            head_limit: head_limit(entity),
            ..MotionRules::DEFAULT
        });
    }

    /// Like `track`, with each entity's rules (`motion_rules` by type name).
    pub fn track_rules(&mut self, entities: &EntityStore, rules: impl Fn(&Entity) -> MotionRules) {
        self.motions.retain(|id, _| entities.get(*id).is_some());
        for entity in entities.iter() {
            let motion = self.motions.entry(entity.id).or_insert_with(|| {
                let mut motion = Motion::new(entity);
                motion.apply_rules(rules(entity));
                motion
            });
            if motion.uuid != entity.uuid {
                *motion = Motion::new(entity);
                motion.apply_rules(rules(entity));
            }
        }
    }

    pub fn event(&mut self, id: i32, event: MotionEvent) {
        if let Some(motion) = self.motions.get_mut(&id) {
            motion.event(event);
        }
    }

    pub fn advance(&mut self, dt: f32, entities: &EntityStore) {
        self.accumulator += f64::from(dt.max(0.0));
        let mut ticks = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            ticks += 1;
            if ticks > MAX_CATCH_UP_TICKS {
                self.accumulator = 0.0;
                break;
            }
            for (id, motion) in &mut self.motions {
                if let Some(entity) = entities.get(*id) {
                    motion.tick(entity);
                }
            }
            self.seat_riders(entities);
            for motion in self.motions.values_mut() {
                motion.follow_cape();
            }
        }
    }

    /// After every entity stepped, seats each passenger of a measured vehicle at its seat.
    fn seat_riders(&mut self, entities: &EntityStore) {
        self.riders.clear();
        for (id, motion) in &self.motions {
            if motion.seat.is_some()
                && let Some(entity) = entities.get(*id)
            {
                for passenger in &entity.passengers {
                    self.riders.push((*id, *passenger));
                }
            }
        }
        for i in 0..self.riders.len() {
            let (vehicle, passenger) = self.riders[i];
            let Some(&driver) = self.motions.get(&vehicle) else {
                continue;
            };
            let Some(mut seat) = driver.seat else {
                continue;
            };
            let count = self.riders.iter().filter(|(v, _)| *v == vehicle).count();
            if count >= 2 && !seat.seats.is_empty() {
                // The passenger list order gives each rider its place.
                let index = self
                    .riders
                    .iter()
                    .filter(|(v, _)| *v == vehicle)
                    .position(|(_, p)| *p == passenger)
                    .unwrap_or(0);
                let [x, z] = seat.seats[index.min(seat.seats.len() - 1)];
                seat.x = x * seat.scale;
                seat.z = z * seat.scale;
            }
            if let Some(rider) = self.motions.get_mut(&passenger) {
                rider.ride(&driver, seat);
            }
            if let Some(carrier) = self.motions.get_mut(&vehicle) {
                carrier.carrying = true;
            }
        }
    }

    pub fn partial(&self) -> f32 {
        (self.accumulator / TICK_SECONDS).clamp(0.0, 1.0) as f32
    }

    pub fn get(&self, id: i32) -> Option<&Motion> {
        self.motions.get(&id)
    }

    pub fn sample(&self, id: i32) -> Option<EntityPose> {
        self.motions.get(&id).map(|m| m.sample(self.partial()))
    }

    /// The entity's own yaw at the partial tick (a boat or a minecart is drawn at it).
    pub fn sample_yaw(&self, id: i32) -> Option<f32> {
        let m = self.motions.get(&id)?;
        Some(lerp_angle(m.prev_yaw, m.yaw, self.partial()))
    }

    #[cfg(test)]
    pub fn tracked_len(&self) -> usize {
        self.motions.len()
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::entities::LpVec3;
    use mako_protocol::v774::entities::clientbound::{
        MoveEntityPos, MoveEntityPosRot, RemoveEntities, RotateHead, SpawnEntity, TeleportEntity,
    };

    use super::*;

    fn spawn(id: i32, uuid: u128, x: f64, y: f64, z: f64, yaw: i8) -> SpawnEntity {
        SpawnEntity {
            entity_id: id,
            uuid,
            kind: 55,
            position: [x, y, z],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw,
            head_yaw: yaw,
            data: 0,
        }
    }

    fn advance_ticks(motions: &mut Motions, store: &EntityStore, ticks: u32) {
        for _ in 0..ticks {
            motions.advance(TICK_SECONDS as f32, store);
        }
    }

    #[test]
    fn tracks_spawn_update_destroy_and_id_reuse() {
        let mut store = EntityStore::new();
        let mut motions = Motions::default();
        store.spawn(&spawn(5, 100, 0.0, 64.0, 0.0, 0));
        motions.track(&store);
        assert_eq!(motions.tracked_len(), 1);
        let pose = motions.sample(5).unwrap();
        assert_eq!(pose.position, [0.0, 64.0, 0.0]);

        assert!(store.move_rel(&MoveEntityPos {
            entity_id: 5,
            dx: 3 * 4096,
            dy: 0,
            dz: 0,
            on_ground: true,
        }));
        advance_ticks(&mut motions, &store, 3);
        assert_eq!(motions.get(5).unwrap().pos[0], 3.0);

        store.remove(&RemoveEntities {
            entity_ids: vec![5],
        });
        motions.track(&store);
        assert!(motions.sample(5).is_none());
        assert_eq!(motions.tracked_len(), 0);

        store.spawn(&spawn(5, 200, 10.0, 64.0, 10.0, 0));
        motions.track(&store);
        let pose = motions.sample(5).unwrap();
        assert_eq!(pose.position, [10.0, 64.0, 10.0]);
        assert!(pose.age < 1.0);
    }

    #[test]
    fn moves_to_a_new_position_in_three_ticks() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);

        assert!(store.move_rel(&MoveEntityPos {
            entity_id: 7,
            dx: 3 * 4096,
            dy: 0,
            dz: 0,
            on_ground: false,
        }));
        let mut xs = Vec::new();
        for _ in 0..4 {
            motions.advance(TICK_SECONDS as f32, &store);
            xs.push(motions.get(7).unwrap().pos[0]);
        }
        assert_eq!(xs, vec![1.0, 2.0, 3.0, 3.0]);
    }

    #[test]
    fn samples_between_ticks_with_partial_time() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        assert!(store.move_rel(&MoveEntityPos {
            entity_id: 7,
            dx: 6 * 4096,
            dy: 0,
            dz: 0,
            on_ground: false,
        }));
        motions.advance(TICK_SECONDS as f32, &store);
        motions.advance(TICK_SECONDS as f32 * 0.5, &store);
        let pose = motions.sample(7).unwrap();
        assert!((pose.position[0] - 1.0).abs() < 1e-9, "{pose:?}");
        assert!(pose.age > 1.0 && pose.age < 2.0, "{pose:?}");
    }

    #[test]
    fn yaw_lerp_takes_the_short_way_around() {
        assert_eq!(wrap_degrees(190.0), -170.0);
        assert_eq!(wrap_degrees(-190.0), 170.0);
        assert_eq!(wrap_degrees(180.0), -180.0);
        assert_eq!(wrap_degrees(-180.0), -180.0);
        assert_eq!(wrap_degrees(725.0), 5.0);
        assert_eq!(lerp_angle(170.0, -170.0, 0.5), 180.0);

        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 120));
        let mut motions = Motions::default();
        motions.track(&store);
        assert!(store.move_rel_rot(&MoveEntityPosRot {
            entity_id: 7,
            dx: 0,
            dy: 0,
            dz: 0,
            yaw: -120,
            pitch: 0,
            on_ground: false,
        }));
        motions.advance(TICK_SECONDS as f32, &store);
        assert!((motions.get(7).unwrap().yaw - 176.25).abs() < 1e-4);
        advance_ticks(&mut motions, &store, 2);
        // The recorded client keeps the angle in 0..360 after the lerp (`1.21.11-interp`).
        assert!((motions.get(7).unwrap().yaw - 191.25).abs() < 1e-4);
    }

    #[test]
    fn walking_builds_up_limb_swing_and_turns_the_body() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        for _ in 0..20 {
            assert!(store.move_rel(&MoveEntityPos {
                entity_id: 7,
                dx: -7 * 4096 / 10,
                dy: 0,
                dz: 0,
                on_ground: true,
            }));
            motions.advance(TICK_SECONDS as f32, &store);
        }
        let pose = motions.get(7).unwrap().sample(1.0);
        assert!(pose.limb_amount > 0.5, "{pose:?}");
        assert!(pose.limb_swing > 2.0);
        // A moving mob's body follows its yaw (measured, `pig_walk`), here 0.
        assert!(pose.body_yaw.abs() < 1e-4, "{pose:?}");
        advance_ticks(&mut motions, &store, 40);
        assert!(motions.get(7).unwrap().sample(1.0).limb_amount < 0.01);
    }

    #[test]
    fn the_gliding_pose_swims_only_without_the_gliding_flag() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let data = &mut store.get_mut(7).unwrap().metadata;
        data.insert(POSE_INDEX, EntityDataValue::Pose(POSE_FALL_FLYING));
        let mut motions = Motions::default();
        motions.track(&store);
        advance_ticks(&mut motions, &store, 20);
        let pose = motions.get(7).unwrap().sample(1.0);
        assert_eq!((pose.gliding, pose.swim), (None, 1.0));
        store
            .get_mut(7)
            .unwrap()
            .metadata
            .insert(FLAGS_INDEX, EntityDataValue::Byte(FLAG_GLIDING as i8));
        advance_ticks(&mut motions, &store, 20);
        let pose = motions.get(7).unwrap().sample(1.0);
        assert_eq!((pose.gliding, pose.swim), (Some(20.0), 0.0));
    }

    #[test]
    fn a_teleported_player_keeps_its_body_behind_the_head_instead_of_walking() {
        // The real client (`27_flip_yaws` trace, a player teleported 6.5 blocks while turning to
        // 180 degrees): the body ends 50 degrees behind the head and is never turned toward the
        // jump.
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 1));
        let mut motions = Motions::default();
        motions.track_with(&store, |_| AVATAR_HEAD_LIMIT);
        advance_ticks(&mut motions, &store, 2);
        assert!(store.teleport(&TeleportEntity {
            entity_id: 7,
            position: [0.5, 64.0, 6.5],
            motion: [0.0; 3],
            yaw: 180.0,
            pitch: 0.0,
            relative: 0,
            on_ground: true,
        }));
        assert!(store.rotate_head(&RotateHead {
            entity_id: 7,
            head_yaw: -128,
        }));
        advance_ticks(&mut motions, &store, 30);
        let pose = motions.get(7).unwrap().sample(1.0);
        assert!(
            (wrap_degrees(pose.body_yaw - 130.0)).abs() < 1.0,
            "{pose:?}"
        );
    }

    #[test]
    fn boats_rafts_and_minecarts_seat_their_riders_as_measured() {
        // Measured with the real client (`ride_vehicle_riders`): the attachment heights of a boat
        // (0.1875), a raft (0.5) and a minecart (0.1875, a villager 0.1875 lower).
        let boat = vehicle_seat("minecraft:oak_boat").unwrap();
        assert_eq!(boat.y, 0.1875);
        assert_eq!(boat.z, 0.0);
        let chest = vehicle_seat("minecraft:cherry_chest_boat").unwrap();
        assert_eq!(chest.z, f64::from(0.15f32));
        assert_eq!(
            boat.seats,
            &[
                [0.0, 0.200_000_002_980_232_24],
                [0.0, -0.600_000_023_841_857_9]
            ]
        );
        let raft = vehicle_seat("minecraft:bamboo_raft").unwrap();
        assert_eq!(raft.y, 0.5);
        for cart in [
            "minecraft:minecart",
            "minecraft:chest_minecart",
            "minecraft:furnace_minecart",
            "minecraft:hopper_minecart",
            "minecraft:tnt_minecart",
            "minecraft:spawner_minecart",
            "minecraft:command_block_minecart",
        ] {
            let seat = vehicle_seat(cart).unwrap();
            assert!(
                seat.y == 0.1875 && seat.villager_extra == 0.1875 && seat.seats.is_empty(),
                "{cart}"
            );
        }
    }

    #[test]
    fn swing_runs_six_ticks_and_hurt_flashes_ten() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        motions.event(7, MotionEvent::Swing);
        motions.event(7, MotionEvent::Hurt);
        motions.event(999, MotionEvent::Swing);
        let expected = [0.0, 1.0 / 6.0, 2.0 / 6.0, 0.5, 4.0 / 6.0, 5.0 / 6.0, 1.0];
        for want in expected {
            motions.advance(TICK_SECONDS as f32, &store);
            let swing = motions.get(7).unwrap().sample(1.0).swing;
            assert!((swing - want).abs() < 1e-4, "{swing} vs {want}");
        }
        assert!(motions.sample(7).unwrap().hurt);
        advance_ticks(&mut motions, &store, 3);
        assert!(!motions.sample(7).unwrap().hurt);
    }

    #[test]
    fn catch_up_is_capped() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        motions.advance(10.0, &store);
        assert!(motions.partial() < 1.0);
        assert_eq!(motions.sample(7).unwrap().age, 10.0 + motions.partial());
    }

    /// A real client's first nineteen ticks of a level glide out of a fall
    /// (`1.21.11-model-pose/own_glide.json`, run 50957107551): the step of the tick before
    /// (down, forward), the partial tick of the frame and the drawn wing's `z` rotation. A fit
    /// over 186 ticks leaves 0.00004 radians at ease 0.3 and power 1.5; power 1.49 or 1.51
    /// leaves thirty times as much.
    #[test]
    fn the_wings_follow_the_real_client_tick_by_tick() {
        const TICKS: [(f64, f64, f32, f32); 19] = [
            (-1.1951, 0.0, 0.14, -0.2614),
            (-1.1198, 0.1131, 0.48, -0.263),
            (-1.0053, 0.2135, 0.28, -0.2679),
            (-0.9043, 0.3028, 0.58, -0.2914),
            (-0.8152, 0.3821, 0.38, -0.3182),
            (-0.7367, 0.4527, 0.08, -0.3491),
            (-0.6674, 0.5156, 0.5, -0.4404),
            (-0.6063, 0.5717, 0.14, -0.489),
            (-0.5524, 0.6217, 0.38, -0.5959),
            (-0.5048, 0.6665, 0.8, -0.725),
            (-0.4629, 0.7066, 0.5, -0.7877),
            (-0.4259, 0.7426, 0.14, -0.844),
            (-0.3933, 0.7749, 0.26, -0.936),
            (-0.3645, 0.804, 0.18, -1.0053),
            (-0.3392, 0.8302, 0.44, -1.089),
            (-0.3168, 0.8539, 0.1, -1.1287),
            (-0.297, 0.8754, 0.18, -1.1854),
            (-0.2796, 0.8948, 0.2, -1.2317),
            (-0.2643, 0.9126, 0.02, -1.2645),
        ];
        let rest = std::f32::consts::PI / 12.0;
        let drawn = |spread: f32| -(rest + spread * (std::f32::consts::FRAC_PI_2 - rest));
        let mut spread = 0.0;
        for (tick, (down, forward, partial, real)) in TICKS.into_iter().enumerate() {
            let next = spread + (wing_spread([0.0, down, forward]) - spread) * WING_EASE;
            let ours = drawn(spread + (next - spread) * partial);
            spread = next;
            assert!(
                (ours - real).abs() < 1.0e-3,
                "tick {tick}: {ours} against {real}"
            );
        }
    }

    #[test]
    fn swim_lean_moves_nine_hundredths_a_tick_by_the_pose_alone() {
        use mako_protocol::v774::metadata::{EntityDataEntry, clientbound::SetEntityData};
        let mut store = EntityStore::new();
        let mut motions = Motions::default();
        store.spawn(&spawn(5, 100, 0.0, 64.0, 0.0, 0));
        motions.track(&store);
        let pose = |id| SetEntityData {
            entity_id: 5,
            entries: vec![EntityDataEntry {
                index: 6,
                value: EntityDataValue::Pose(id),
            }],
        };
        let lean = |motions: &Motions| motions.get(5).unwrap().swim;
        advance_ticks(&mut motions, &store, 3);
        assert_eq!(lean(&motions), 0.0);
        assert!(store.apply_metadata(&pose(3)));
        advance_ticks(&mut motions, &store, 1);
        assert!((lean(&motions) - 0.09).abs() < 1e-6);
        advance_ticks(&mut motions, &store, 10);
        assert!(
            (lean(&motions) - 0.99).abs() < 1e-5,
            "11 ticks: {}",
            lean(&motions)
        );
        advance_ticks(&mut motions, &store, 1);
        assert_eq!(lean(&motions), 1.0);
        // Another pose takes it back down at the same pace.
        assert!(store.apply_metadata(&pose(5)));
        advance_ticks(&mut motions, &store, 1);
        assert!((lean(&motions) - 0.91).abs() < 1e-5);
        advance_ticks(&mut motions, &store, 11);
        assert_eq!(lean(&motions), 0.0);
    }

    #[test]
    fn tracks_entities_of_any_kind() {
        let mut store = EntityStore::new();
        store.spawn(&spawn(7, 1, 0.0, 64.0, 0.0, 0));
        let mut motions = Motions::default();
        motions.track(&store);
        store.spawn(&SpawnEntity {
            kind: 999999,
            ..spawn(8, 2, 1.0, 64.0, 1.0, 0)
        });
        motions.track(&store);
        assert!(motions.sample(8).is_some());
        assert_eq!(motions.tracked_len(), 2);
    }
}
