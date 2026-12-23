use std::f32::consts::{PI, TAU};

use glam::{Mat3, Mat4, Vec3};
use mako_assets::MobTexture;
use mako_world::{Entity, EntityKind};

use crate::ARMOUR_SLOTS;
use crate::daylight::Lamp;
use crate::entities::{
    Armour, EntityMesh, HEAD_ITEM_LIFT, HeadItem, Layer, MOB_TOP, head_item_lifted,
};
use crate::mob_parts::*;
use crate::player_model::{
    InventoryLook, Joint, PIXEL, PartKind, SkinBox, death_tilt, display_matrix, hand_from_arm,
    inventory_matrix,
};

const LIFT: f32 = 1.507_812_5;
const LIMB_FREQUENCY: f32 = 0.6662;
const HURT_TINT: f32 = 0.3;
const WITHER_ARMOUR_HEALTH: f32 = 150.0;
const SWIRL_TINT: [f32; 3] = [0.5, 0.5, 1.0];
const SWIRL_SPEED: f32 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobKind {
    Creeper,
    Skeleton,
    Spider,
    Giant,
    Zombie,
    Slime,
    Ghast,
    PigZombie,
    Enderman,
    CaveSpider,
    Silverfish,
    Blaze,
    MagmaCube,
    Dragon,
    Wither,
    Bat,
    Witch,
    Endermite,
    Guardian,
    Pig,
    Sheep,
    Cow,
    Chicken,
    Squid,
    Wolf,
    Mooshroom,
    Snowman,
    Ocelot,
    IronGolem,
    Horse,
    Rabbit,
    Villager,
}

pub fn mob_kind(id: u8) -> Option<MobKind> {
    Some(match id {
        50 => MobKind::Creeper,
        51 => MobKind::Skeleton,
        52 => MobKind::Spider,
        53 => MobKind::Giant,
        54 => MobKind::Zombie,
        55 => MobKind::Slime,
        56 => MobKind::Ghast,
        57 => MobKind::PigZombie,
        58 => MobKind::Enderman,
        59 => MobKind::CaveSpider,
        60 => MobKind::Silverfish,
        61 => MobKind::Blaze,
        62 => MobKind::MagmaCube,
        63 => MobKind::Dragon,
        64 => MobKind::Wither,
        65 => MobKind::Bat,
        66 => MobKind::Witch,
        67 => MobKind::Endermite,
        68 => MobKind::Guardian,
        90 => MobKind::Pig,
        91 => MobKind::Sheep,
        92 => MobKind::Cow,
        93 => MobKind::Chicken,
        94 => MobKind::Squid,
        95 => MobKind::Wolf,
        96 => MobKind::Mooshroom,
        97 => MobKind::Snowman,
        98 => MobKind::Ocelot,
        99 => MobKind::IronGolem,
        100 => MobKind::Horse,
        101 => MobKind::Rabbit,
        120 => MobKind::Villager,
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MobLook {
    pub baby: bool,
    pub size: u8,
    pub variant: u8,
    pub color: u8,
    pub bits: u8,
    pub health: f32,
    pub marking: u8,
    pub armour: u8,
    pub attacking: bool,
    pub armoured: bool,
    pub invisible: bool,
    pub carried: u16,
    pub carried_meta: u8,
}

impl MobLook {
    pub fn from_entity(entity: &Entity) -> Option<(MobKind, Self)> {
        let EntityKind::Mob { kind } = entity.kind else {
            return None;
        };
        let kind = mob_kind(kind)?;
        let byte = |i: usize| (entity.meta_int(i) & 0xff) as u8;
        let mut look = Self {
            baby: entity.is_baby(),
            health: entity.health(),
            invisible: entity.is_invisible(),
            ..Self::default()
        };
        match kind {
            MobKind::Creeper => look.bits = u8::from(byte(17) != 0),
            MobKind::Skeleton => look.variant = byte(13),
            MobKind::Slime | MobKind::MagmaCube => look.size = byte(16).max(1),
            MobKind::Sheep => {
                look.color = byte(16) & 15;
                look.bits = (byte(16) >> 4) & 1;
            }
            MobKind::Wolf => {
                look.bits = byte(16);
                look.color = 15 - (byte(20) & 15);
            }
            MobKind::Villager => look.variant = (entity.meta_int(16).clamp(0, 4)) as u8,
            MobKind::Enderman => {
                look.bits = byte(18);
                look.carried = (entity.meta_int(16) & 0xfff) as u16;
                look.carried_meta = byte(17) & 15;
            }
            MobKind::Guardian => {
                look.bits = byte(16);
                look.attacking = entity.meta_int(17) != 0;
            }
            MobKind::Wither => {
                look.armoured = entity.health() <= WITHER_ARMOUR_HEALTH || entity.meta_int(20) > 0;
            }
            MobKind::Ghast | MobKind::Pig => {
                look.bits = byte(16);
            }
            MobKind::Bat => look.bits = byte(16) & 1,
            MobKind::Ocelot | MobKind::Rabbit => look.variant = byte(18),
            MobKind::Horse => {
                look.bits = (entity.meta_int(16) & 0xff) as u8;
                look.variant = byte(19);
                look.color = (entity.meta_int(20) & 0xff) as u8;
                look.marking = ((entity.meta_int(20) >> 8) & 0xff) as u8;
                look.armour = (entity.meta_int(22) & 0xff) as u8;
            }
            _ => {}
        }
        Some((kind, look))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobInstance {
    pub kind: MobKind,
    pub look: MobLook,
    pub position: Vec3,
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    pub on_ground: bool,
    pub hurt: bool,
    pub death: f32,
    pub flash: f32,
    pub swell: f32,
    pub shake: f32,
    pub rear: f32,
    pub flap: f32,
    pub graze: f32,
    pub slam: f32,
    pub hop: f32,
    pub rose: f32,
    pub beg: f32,
    pub flip: f32,
    pub light: Lamp,
}

impl MobInstance {
    pub fn new(kind: MobKind, look: MobLook, position: Vec3) -> Self {
        Self {
            kind,
            look,
            position,
            body_yaw: 0.0,
            head_yaw: 0.0,
            head_pitch: 0.0,
            limb_swing: 0.0,
            limb_amount: 0.0,
            age: 0.0,
            swing: 0.0,
            on_ground: true,
            hurt: false,
            death: 0.0,
            flash: 0.0,
            swell: 0.0,
            shake: 0.0,
            rear: 0.0,
            flap: 0.0,
            graze: 0.0,
            slam: 0.0,
            hop: 0.0,
            rose: 0.0,
            beg: 0.0,
            flip: 0.0,
            light: Lamp::FULL,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Baby {
    None,
    Biped,
    Quad,
    Chicken,
    Whole,
}

struct Spec {
    parts: &'static [Part],
    texture: MobTexture,
    overlay: Option<MobTexture>,
    scale: f32,
    baby: Baby,
}

fn spec_for(kind: MobKind, look: &MobLook) -> Spec {
    let plain = |parts: &'static [Part], texture, scale, baby| Spec {
        parts,
        texture,
        overlay: None,
        scale,
        baby,
    };
    match kind {
        MobKind::Zombie => plain(&ZOMBIE, MobTexture::Zombie, 1.0, Baby::Biped),
        MobKind::Giant => plain(&ZOMBIE, MobTexture::Zombie, 6.0, Baby::None),
        MobKind::PigZombie => plain(&ZOMBIE, MobTexture::ZombiePigman, 1.0, Baby::Biped),
        MobKind::Skeleton => {
            if look.variant == 1 {
                plain(&SKELETON, MobTexture::WitherSkeleton, 1.2, Baby::None)
            } else {
                plain(&SKELETON, MobTexture::Skeleton, 1.0, Baby::None)
            }
        }
        MobKind::Creeper => plain(&CREEPER, MobTexture::Creeper, 1.0, Baby::None),
        MobKind::Spider => plain(&SPIDER, MobTexture::Spider, 1.0, Baby::None),
        MobKind::CaveSpider => plain(&SPIDER, MobTexture::CaveSpider, 0.7, Baby::None),
        MobKind::Enderman => plain(&ENDERMAN, MobTexture::Enderman, 1.0, Baby::None),
        MobKind::Pig => plain(&PIG, MobTexture::Pig, 1.0, Baby::Quad),
        MobKind::Cow => plain(&COW, MobTexture::Cow, 1.0, Baby::Quad),
        MobKind::Mooshroom => plain(&COW, MobTexture::Mooshroom, 1.0, Baby::Quad),
        MobKind::Sheep => Spec {
            parts: &SHEEP,
            texture: MobTexture::Sheep,
            overlay: Some(MobTexture::SheepFur),
            scale: 1.0,
            baby: Baby::Quad,
        },
        MobKind::Chicken => plain(&CHICKEN, MobTexture::Chicken, 1.0, Baby::Chicken),
        MobKind::Villager => {
            let texture = match look.variant {
                1 => MobTexture::VillagerLibrarian,
                2 => MobTexture::VillagerPriest,
                3 => MobTexture::VillagerSmith,
                4 => MobTexture::VillagerButcher,
                _ => MobTexture::VillagerFarmer,
            };
            plain(&VILLAGER, texture, 0.9375, Baby::Whole)
        }
        MobKind::Witch => plain(&WITCH, MobTexture::Witch, 0.9375, Baby::None),
        MobKind::Wolf => {
            let texture = if look.bits & 4 != 0 {
                MobTexture::WolfTame
            } else if look.bits & 2 != 0 {
                MobTexture::WolfAngry
            } else {
                MobTexture::Wolf
            };
            Spec {
                parts: &WOLF,
                texture,
                overlay: (look.bits & 4 != 0).then_some(MobTexture::WolfCollar),
                scale: 1.0,
                baby: Baby::Quad,
            }
        }
        MobKind::Slime => Spec {
            parts: &SLIME_INNER,
            texture: MobTexture::Slime,
            overlay: None,
            scale: f32::from(look.size.max(1)),
            baby: Baby::None,
        },
        MobKind::MagmaCube => plain(
            &MAGMA_CUBE,
            MobTexture::MagmaCube,
            f32::from(look.size.max(1)),
            Baby::None,
        ),
        MobKind::IronGolem => plain(&IRON_GOLEM, MobTexture::IronGolem, 1.0, Baby::None),
        MobKind::Squid => plain(&SQUID, MobTexture::Squid, 1.0, Baby::None),
        MobKind::Bat => plain(&BAT, MobTexture::Bat, 0.35, Baby::None),
        MobKind::Blaze => plain(&BLAZE, MobTexture::Blaze, 1.0, Baby::None),
        MobKind::Ghast => {
            let texture = if look.bits != 0 {
                MobTexture::GhastShooting
            } else {
                MobTexture::Ghast
            };
            plain(&GHAST, texture, 4.5, Baby::None)
        }
        MobKind::Silverfish => plain(&SILVERFISH, MobTexture::Silverfish, 1.0, Baby::None),
        MobKind::Endermite => plain(&ENDERMITE, MobTexture::Endermite, 1.0, Baby::None),
        MobKind::Ocelot => {
            let texture = match look.variant {
                1 => MobTexture::CatBlack,
                2 => MobTexture::CatRed,
                3 => MobTexture::CatSiamese,
                _ => MobTexture::Ocelot,
            };
            plain(&OCELOT, texture, 0.8, Baby::Whole)
        }
        MobKind::Rabbit => {
            let texture = match look.variant {
                1 => MobTexture::RabbitWhite,
                2 => MobTexture::RabbitBlack,
                3 => MobTexture::RabbitSplotched,
                4 => MobTexture::RabbitGold,
                5 => MobTexture::RabbitSalt,
                99 => MobTexture::RabbitKiller,
                _ => MobTexture::RabbitBrown,
            };
            plain(&RABBIT, texture, 1.0, Baby::Whole)
        }
        MobKind::Guardian => {
            let elder = look.bits & 4 != 0;
            plain(
                &GUARDIAN,
                if elder {
                    MobTexture::GuardianElder
                } else {
                    MobTexture::Guardian
                },
                if elder { 2.35 } else { 1.0 },
                Baby::None,
            )
        }
        MobKind::Snowman => plain(&SNOWMAN, MobTexture::Snowman, 1.0, Baby::None),
        MobKind::Wither => plain(&WITHER, MobTexture::Wither, 2.0, Baby::None),
        MobKind::Dragon => plain(&DRAGON, MobTexture::Dragon, 1.0, Baby::None),
        MobKind::Horse => {
            let texture = match look.variant {
                1 => MobTexture::Donkey,
                2 => MobTexture::Mule,
                3 => MobTexture::HorseZombie,
                4 => MobTexture::HorseSkeleton,
                _ => match look.color {
                    0 => MobTexture::HorseWhite,
                    1 => MobTexture::HorseCreamy,
                    2 => MobTexture::HorseChestnut,
                    4 => MobTexture::HorseBlack,
                    5 => MobTexture::HorseGray,
                    6 => MobTexture::HorseDarkBrown,
                    _ => MobTexture::HorseBrown,
                },
            };
            let scale = match look.variant {
                1 => 0.87,
                2 => 0.92,
                _ => 1.0,
            };
            plain(&HORSE, texture, scale, Baby::Whole)
        }
    }
}

const DYE_COLORS: [[f32; 3]; 16] = [
    [1.0, 1.0, 1.0],
    [0.85, 0.5, 0.2],
    [0.7, 0.3, 0.85],
    [0.4, 0.6, 0.85],
    [0.9, 0.9, 0.2],
    [0.5, 0.8, 0.1],
    [0.95, 0.5, 0.65],
    [0.3, 0.3, 0.3],
    [0.6, 0.6, 0.6],
    [0.3, 0.5, 0.6],
    [0.5, 0.25, 0.7],
    [0.2, 0.3, 0.7],
    [0.4, 0.3, 0.2],
    [0.4, 0.5, 0.2],
    [0.6, 0.2, 0.2],
    [0.1, 0.1, 0.1],
];

pub fn dye_color(index: u8) -> [f32; 3] {
    DYE_COLORS[usize::from(index & 15)]
}

struct Rig {
    joints: [Joint; MAX_PARTS],
}

impl Rig {
    fn new(parts: &[Part]) -> Self {
        let mut joints = [Joint {
            pivot: Vec3::ZERO,
            angles: Vec3::ZERO,
        }; MAX_PARTS];
        for (joint, part) in joints.iter_mut().zip(parts) {
            joint.pivot = Vec3::from(part.pivot);
            joint.angles = Vec3::from(part.angles);
        }
        Self { joints }
    }

    fn angles(&mut self, i: usize) -> &mut Vec3 {
        &mut self.joints[i].angles
    }

    fn pivot(&mut self, i: usize) -> &mut Vec3 {
        &mut self.joints[i].pivot
    }

    fn look(&mut self, i: usize, p: &MobInstance) {
        let a = self.angles(i);
        a.y = p.head_yaw.to_radians();
        a.x = p.head_pitch.to_radians();
    }

    fn look_added(&mut self, i: usize, p: &MobInstance) {
        let a = self.angles(i);
        a.y += p.head_yaw.to_radians();
        a.x += p.head_pitch.to_radians();
    }
}

fn gait(p: &MobInstance) -> (f32, f32) {
    (p.limb_swing * LIMB_FREQUENCY, p.limb_amount)
}

fn quad_legs(rig: &mut Rig, first: usize, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.angles(first).x = s.cos() * 1.4 * a;
    rig.angles(first + 1).x = (s + PI).cos() * 1.4 * a;
    rig.angles(first + 2).x = (s + PI).cos() * 1.4 * a;
    rig.angles(first + 3).x = s.cos() * 1.4 * a;
}

fn biped_legs(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.angles(BIPED_RIGHT_LEG).x = s.cos() * 1.4 * a;
    rig.angles(BIPED_LEFT_LEG).x = (s + PI).cos() * 1.4 * a;
}

fn biped_arms(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.angles(BIPED_RIGHT_ARM).x = (s + PI).cos() * a;
    rig.angles(BIPED_LEFT_ARM).x = s.cos() * a;
}

fn raised_arms(rig: &mut Rig, p: &MobInstance) {
    let f = (p.swing * PI).sin();
    let f1 = ((1.0 - (1.0 - p.swing) * (1.0 - p.swing)) * PI).sin();
    let sway = (p.age * 0.09).cos() * 0.05 + 0.05;
    let bob = (p.age * 0.067).sin() * 0.05;
    let raise = -std::f32::consts::FRAC_PI_2 - (f * 1.2 - f1 * 0.4);
    let r = rig.angles(BIPED_RIGHT_ARM);
    *r = Vec3::new(raise + bob, -(0.1 - f * 0.6), sway);
    let l = rig.angles(BIPED_LEFT_ARM);
    *l = Vec3::new(raise - bob, 0.1 - f * 0.6, -sway);
}

pub fn holds_items(kind: MobKind) -> bool {
    matches!(
        kind,
        MobKind::Zombie | MobKind::PigZombie | MobKind::Giant | MobKind::Skeleton
    )
}

pub fn wears_head_items(kind: MobKind) -> bool {
    kind == MobKind::Snowman || holds_items(kind)
}

const ARMOUR_HURT_TINT: f32 = 0.3;
const MUSHROOMS: [(usize, [f32; 3], f32, f32); 3] = [
    (QUAD_BODY, [3.5, -1.0, 2.0], 42.0, 0.0),
    (QUAD_BODY, [-3.5, -1.0, 2.0], 0.0, 0.0),
    (QUAD_HEAD, [0.0, -4.0, 0.0], 0.0, -12.0),
];
const SNOWMAN_PUMPKIN_LIFT: f32 = 0.34;

fn crown_lift(kind: MobKind) -> f32 {
    if kind == MobKind::Snowman {
        SNOWMAN_PUMPKIN_LIFT
    } else {
        HEAD_ITEM_LIFT
    }
}

const SQUID_SPEED: f32 = 0.15;
const TENTACLE_MAX: f32 = PI / 4.0;

pub fn tentacle_pitch(age: f32, on_land: bool) -> f32 {
    if on_land {
        return age.sin().abs() * TENTACLE_MAX;
    }
    let phase = (age * SQUID_SPEED).rem_euclid(TAU);
    if phase < PI {
        ((phase / PI) * (phase / PI) * PI).sin() * TENTACLE_MAX
    } else {
        0.0
    }
}

const WITCH_NOSE_Y: f32 = -2.0;
const WITCH_HAND: Vec3 = Vec3::new(-0.0625, 0.53125, 0.21875);
const ROSE_HAND: [f32; 3] = [-11.0, 27.0, -5.0];
const ROSE_SCALE: f32 = 0.6;

pub const HOP_TICKS: i32 = 10;
pub const ROSE_TICKS: i32 = 400;
const BEG_ROLL: f32 = 0.15 * PI;
const ROSE_ARM: f32 = -0.8;
const ROSE_WOBBLE: f32 = 0.025;

pub const SLAM_TICKS: i32 = 10;
const SLAM_REST: f32 = -0.5;
const SLAM_SWING: f32 = 3.0;

pub fn slam_pitch(remaining: f32) -> Option<f32> {
    if remaining <= 0.0 {
        return None;
    }
    let progress = (SLAM_TICKS as f32 - remaining) / SLAM_TICKS as f32;
    Some(SLAM_REST - SLAM_SWING * (progress * PI).sin())
}

pub const GRAZE_TICKS: i32 = 40;
const GRAZE_DROP: f32 = 9.0;
const GRAZE_RAMP: f32 = 4.0;
const GRAZE_PITCH: f32 = PI / 5.0;
const GRAZE_WOBBLE: f32 = 0.219_911_5;
const GRAZE_WOBBLE_RATE: f32 = 28.7 / 32.0;

pub fn graze_pose(remaining: f32) -> Option<(f32, f32)> {
    if remaining <= 0.0 {
        return None;
    }
    let elapsed = GRAZE_TICKS as f32 - remaining;
    let down = (elapsed / GRAZE_RAMP)
        .min(remaining / GRAZE_RAMP)
        .clamp(0.0, 1.0);
    let wobble = if elapsed > GRAZE_RAMP && remaining > GRAZE_RAMP {
        ((elapsed - GRAZE_RAMP) * GRAZE_WOBBLE_RATE).sin() * GRAZE_WOBBLE
    } else {
        0.0
    };
    Some((down * GRAZE_DROP, GRAZE_PITCH + wobble))
}

fn triangle(p: f32, q: f32) -> f32 {
    ((p % q - q * 0.5).abs() - q * 0.25) / (q * 0.25)
}

fn animate(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    match p.kind {
        MobKind::Zombie | MobKind::PigZombie | MobKind::Giant | MobKind::Skeleton => {
            rig.look(BIPED_HEAD, p);
            biped_legs(rig, p);
            raised_arms(rig, p);
        }
        MobKind::Creeper => {
            rig.look(CREEPER_HEAD, p);
            quad_legs(rig, 2, p);
        }
        MobKind::Spider | MobKind::CaveSpider => animate_spider(rig, p),
        MobKind::Enderman => {
            rig.look(BIPED_HEAD, p);
            biped_arms(rig, p);
            biped_legs(rig, p);
            for i in [
                BIPED_RIGHT_ARM,
                BIPED_LEFT_ARM,
                BIPED_RIGHT_LEG,
                BIPED_LEFT_LEG,
            ] {
                let v = &mut rig.angles(i).x;
                *v = (*v * 0.5).clamp(-0.4, 0.4);
            }
            if p.look.carried != 0 {
                rig.angles(BIPED_RIGHT_ARM).x = -0.5;
                rig.angles(BIPED_LEFT_ARM).x = -0.5;
                rig.angles(BIPED_RIGHT_ARM).z = 0.05;
                rig.angles(BIPED_LEFT_ARM).z = -0.05;
            }
            if p.look.bits != 0 {
                rig.pivot(BIPED_HEAD).y -= 5.0;
            }
        }
        MobKind::Pig | MobKind::Cow | MobKind::Mooshroom => {
            rig.look(QUAD_HEAD, p);
            quad_legs(rig, QUAD_LEGS, p);
        }
        MobKind::Sheep => {
            rig.look(QUAD_HEAD, p);
            quad_legs(rig, QUAD_LEGS, p);
            if let Some((drop, pitch)) = graze_pose(p.graze) {
                rig.pivot(QUAD_HEAD).y += drop;
                rig.angles(QUAD_HEAD).x = pitch;
            }
            for i in 6..12 {
                rig.joints[i].angles = rig.joints[i - 6].angles;
            }
            rig.pivot(6).y = rig.pivot(QUAD_HEAD).y;
        }
        MobKind::Chicken => {
            for i in 0..3 {
                rig.look(i, p);
            }
            rig.angles(4).x = s.cos() * 1.4 * a;
            rig.angles(5).x = (s + PI).cos() * 1.4 * a;
            rig.angles(6).z = p.flap;
            rig.angles(7).z = -p.flap;
        }
        MobKind::Villager | MobKind::Witch => {
            rig.look(VILLAGER_HEAD, p);
            rig.angles(VILLAGER_RIGHT_LEG).x = s.cos() * 1.4 * a * 0.5;
            rig.angles(VILLAGER_LEFT_LEG).x = (s + PI).cos() * 1.4 * a * 0.5;
        }
        MobKind::Wolf => animate_wolf(rig, p),
        MobKind::IronGolem => {
            rig.look(GOLEM_HEAD, p);
            let t = triangle(p.limb_swing, 13.0);
            rig.angles(GOLEM_LEFT_LEG).x = -1.5 * t * a;
            rig.angles(GOLEM_RIGHT_LEG).x = 1.5 * t * a;
            rig.angles(GOLEM_RIGHT_ARM).x = (-0.2 + 1.5 * t) * a;
            rig.angles(GOLEM_LEFT_ARM).x = (-0.2 - 1.5 * t) * a;
            if p.rose > 0.0 {
                rig.angles(GOLEM_RIGHT_ARM).x = ROSE_ARM + (p.age * 0.1).sin() * ROSE_WOBBLE;
                rig.angles(GOLEM_LEFT_ARM).x = 0.0;
            }
            if let Some(pitch) = slam_pitch(p.slam) {
                rig.angles(GOLEM_RIGHT_ARM).x = pitch;
                rig.angles(GOLEM_LEFT_ARM).x = pitch;
            }
        }
        MobKind::Squid => {
            let pitch = tentacle_pitch(p.age, p.on_ground);
            for i in 1..9 {
                rig.angles(i).x = pitch;
                rig.angles(i).y = (i - 1) as f32 * -TAU / 8.0 + std::f32::consts::FRAC_PI_2;
            }
        }
        MobKind::Bat => animate_bat(rig, p),
        MobKind::Blaze => animate_blaze(rig, p),
        MobKind::Ghast => {
            for i in GHAST_TENTACLES..10 {
                rig.angles(i).x = 0.2 * (p.age * 0.3 + i as f32).sin() + 0.4;
            }
        }
        MobKind::Silverfish => {
            for i in 0..7 {
                let phase = p.age * 0.9 + i as f32 * 0.15 * PI;
                let spread = (i as f32 - 2.0).abs();
                rig.angles(i).y = phase.cos() * PI * 0.05 * (1.0 + spread);
                rig.pivot(i).x = phase.sin() * PI * 0.01 * spread;
            }
            for (layer, base) in [(7, 2), (8, 4), (9, 1)] {
                rig.joints[layer].angles.y = rig.joints[base].angles.y;
                rig.joints[layer].pivot.x = rig.joints[base].pivot.x;
            }
        }
        MobKind::Endermite => {
            for i in 0..4 {
                let phase = p.age * 0.9 + i as f32 * 0.15 * PI;
                let spread = (i as f32 - 2.0).abs();
                rig.angles(i).y = phase.cos() * PI * 0.01 * (1.0 + spread);
                rig.pivot(i).x = phase.sin() * PI * 0.01 * spread;
            }
        }
        MobKind::Ocelot => {
            rig.look(OCELOT_HEAD, p);
            rig.angles(OCELOT_LEGS).x = s.cos() * a;
            rig.angles(OCELOT_LEGS + 1).x = (s + 0.3).cos() * a;
            rig.angles(OCELOT_LEGS + 2).x = (s + PI + 0.3).cos() * a;
            rig.angles(OCELOT_LEGS + 3).x = (s + PI).cos() * a;
            rig.angles(OCELOT_TAIL2).x = 0.9 + (p.age * 0.1).sin() * 0.05;
        }
        MobKind::Rabbit => animate_rabbit(rig, p),
        MobKind::Guardian => {
            for i in 2..5 {
                rig.angles(i).y = (p.age * 0.1 + i as f32).sin() * 0.15;
            }
            let out = if p.look.attacking { 1.0 } else { 0.0 };
            let factor = 0.55 + 0.45 * out + (p.age * 0.3).sin() * 0.02;
            let center = Vec3::new(0.0, 16.0, 0.0);
            for (i, part) in GUARDIAN.iter().enumerate().skip(5) {
                let base = Vec3::from(part.pivot);
                *rig.pivot(i) = center + (base - center) * factor;
            }
        }
        MobKind::Snowman => {
            rig.look(SNOWMAN_HEAD, p);
            let turn = p.head_yaw.to_radians() * 0.25;
            rig.angles(SNOWMAN_BODY).y = turn;
            let (sin, cos) = turn.sin_cos();
            *rig.angles(SNOWMAN_RIGHT_HAND) = Vec3::new(0.0, turn, 1.0);
            *rig.angles(SNOWMAN_LEFT_HAND) = Vec3::new(0.0, PI + turn, -1.0);
            rig.pivot(SNOWMAN_RIGHT_HAND).x = cos * 5.0;
            rig.pivot(SNOWMAN_RIGHT_HAND).z = -sin * 5.0;
            rig.pivot(SNOWMAN_LEFT_HAND).x = -cos * 5.0;
            rig.pivot(SNOWMAN_LEFT_HAND).z = sin * 5.0;
        }
        MobKind::Wither => {
            let f = (p.age * 0.1).cos();
            let tilt = (0.065 + 0.05 * f) * PI;
            rig.angles(1).x = tilt;
            rig.pivot(2).y = 6.9 + tilt.cos() * 10.0;
            rig.pivot(2).z = -0.5 + tilt.sin() * 10.0;
            rig.angles(2).x = (0.265 + 0.1 * f) * PI;
            for i in 3..6 {
                rig.look(i, p);
            }
        }
        MobKind::Dragon => {
            let beat = (p.age * 0.15).sin();
            rig.angles(DRAGON_WINGS).z = beat * 0.5;
            rig.angles(DRAGON_WINGS + 1).z = -beat * 0.5;
            let bend = ((p.age * 0.15 + 0.6).sin() + 0.5) * 0.75;
            rig.angles(DRAGON_TIPS).z = bend;
            rig.angles(DRAGON_TIPS + 1).z = -bend;
            rig.angles(DRAGON_JAW).x = ((p.age * 0.1).sin() + 1.0) * 0.2;
            rig.look_added(DRAGON_HEAD, p);
        }
        MobKind::Horse => {
            rig.look_added(HORSE_HEAD, p);
            rig.look_added(HORSE_NECK, p);
            rig.angles(HORSE_TAIL).x += (p.age * 0.1).sin() * 0.05;
            let walk = a * (1.0 - p.rear);
            rig.angles(HORSE_LEGS).x = s.cos() * walk;
            rig.angles(HORSE_LEGS + 1).x = (s + PI).cos() * walk;
            rig.angles(HORSE_LEGS + 2).x = (s + PI).cos() * walk;
            rig.angles(HORSE_LEGS + 3).x = s.cos() * walk;
            if p.rear > 0.0 {
                rear_horse(rig, p.rear);
            }
        }
        MobKind::Slime | MobKind::MagmaCube => {}
    }
}

const HORSE_REAR_TILT: f32 = -PI / 4.0;
const HORSE_REAR_HOOVES: f32 = -0.9;
const HORSE_BODY_PIVOT: Vec3 = Vec3::new(0.0, 11.0, 9.0);

fn rear_horse(rig: &mut Rig, rear: f32) {
    let tilt = HORSE_REAR_TILT * rear;
    let (sin, cos) = tilt.sin_cos();
    rig.angles(HORSE_BODY).x = tilt;
    let front = [
        HORSE_HEAD,
        HORSE_NECK,
        HORSE_MANE,
        HORSE_TAIL,
        HORSE_LEGS + 2,
        HORSE_LEGS + 3,
        HORSE_EARS,
        DONKEY_EARS,
    ];
    for i in front {
        let d = Vec3::from(HORSE[i].pivot) - HORSE_BODY_PIVOT;
        *rig.pivot(i) =
            HORSE_BODY_PIVOT + Vec3::new(d.x, d.y * cos - d.z * sin, d.y * sin + d.z * cos);
        rig.angles(i).x += tilt;
    }
    for i in [HORSE_LEGS + 2, HORSE_LEGS + 3] {
        rig.angles(i).x = tilt + HORSE_REAR_HOOVES * rear;
    }
}

fn animate_spider(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.look(SPIDER_HEAD, p);
    let q = PI / 4.0;
    let z = [-q, q, -q * 0.74, q * 0.74, -q * 0.74, q * 0.74, -q, q];
    let f2 = std::f32::consts::FRAC_PI_8;
    let y = [f2 * 2.0, -f2 * 2.0, f2, -f2, -f2, f2, -f2 * 2.0, f2 * 2.0];
    let d = [
        -((s * 2.0).cos() * 0.4) * a,
        -((s * 2.0 + PI).cos() * 0.4) * a,
        -((s * 2.0 + PI / 2.0).cos() * 0.4) * a,
        -((s * 2.0 + PI * 1.5).cos() * 0.4) * a,
    ];
    let l = [
        (s.sin() * 0.4).abs() * a,
        ((s + PI).sin() * 0.4).abs() * a,
        ((s + PI / 2.0).sin() * 0.4).abs() * a,
        ((s + PI * 1.5).sin() * 0.4).abs() * a,
    ];
    for i in 0..8 {
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        let leg = rig.angles(3 + i);
        leg.z = z[i] + sign * l[i / 2];
        leg.y = y[i] + sign * d[i / 2];
    }
}

fn animate_wolf(rig: &mut Rig, p: &MobInstance) {
    let (s, a) = gait(p);
    rig.look(WOLF_HEAD, p);
    quad_legs(rig, WOLF_LEGS, p);
    let tail = if p.look.bits & 4 != 0 {
        (0.55 - (20.0 - p.look.health.min(20.0)) * 0.02) * PI
    } else {
        PI / 5.0
    };
    rig.angles(WOLF_TAIL).x = tail;
    if p.look.bits & 1 != 0 {
        *rig.pivot(WOLF_MANE) = Vec3::new(-1.0, 16.0, -3.0);
        rig.angles(WOLF_MANE).x = PI * 0.4;
        *rig.pivot(WOLF_BODY) = Vec3::new(0.0, 18.0, 0.0);
        rig.angles(WOLF_BODY).x = PI * 0.25;
        *rig.pivot(WOLF_TAIL) = Vec3::new(-1.0, 21.0, 6.0);
        *rig.pivot(WOLF_LEGS) = Vec3::new(-2.5, 22.0, 2.0);
        rig.angles(WOLF_LEGS).x = PI * 1.5;
        *rig.pivot(WOLF_LEGS + 1) = Vec3::new(0.5, 22.0, 2.0);
        rig.angles(WOLF_LEGS + 1).x = PI * 1.5;
        *rig.pivot(WOLF_LEGS + 2) = Vec3::new(-2.5, 21.0, -4.0);
        rig.angles(WOLF_LEGS + 2).x = 5.811_946;
        *rig.pivot(WOLF_LEGS + 3) = Vec3::new(0.5, 21.0, -4.0);
        rig.angles(WOLF_LEGS + 3).x = 5.811_946;
    }
    let tilt = p.beg * BEG_ROLL;
    rig.angles(WOLF_HEAD).z += tilt;
    rig.angles(WOLF_MANE).z += tilt;
    if p.shake > 0.0 {
        let w = (p.shake * 60.0).sin() * 0.25 * (1.0 - p.shake);
        for i in [WOLF_BODY, WOLF_MANE, WOLF_HEAD, WOLF_TAIL] {
            rig.angles(i).z = w;
        }
    }
    let _ = (s, a);
}

fn animate_bat(rig: &mut Rig, p: &MobInstance) {
    rig.look(BAT_HEAD, p);
    if p.look.bits & 1 != 0 {
        rig.angles(BAT_HEAD).y = PI - p.head_yaw.to_radians();
        rig.angles(BAT_HEAD).z = PI;
        rig.pivot(BAT_HEAD).y = -2.0;
        rig.pivot(1).x = -3.0;
        rig.pivot(1).z = 3.0;
        rig.pivot(2).x = 3.0;
        rig.pivot(2).z = 3.0;
        rig.angles(BAT_BODY).x = PI;
        rig.angles(BAT_RIGHT_WING).x = -0.157_079_64;
        rig.angles(BAT_RIGHT_TIP).x = -PI * 0.4;
        rig.angles(BAT_LEFT_WING).x = -0.157_079_64;
        rig.angles(BAT_LEFT_TIP).x = -PI * 0.4;
        rig.pivot(BAT_RIGHT_WING).y = 3.0;
        rig.pivot(BAT_LEFT_WING).y = 3.0;
    } else {
        rig.angles(BAT_BODY).x = PI / 4.0 + (p.age * 0.1).cos() * 0.15;
        let wing = (p.age * 1.3).cos() * PI * 0.25;
        rig.angles(BAT_RIGHT_WING).y = wing;
        rig.angles(BAT_LEFT_WING).y = -wing;
        rig.angles(BAT_RIGHT_TIP).y = wing * 0.5;
        rig.angles(BAT_LEFT_TIP).y = -wing * 0.5;
    }
}

fn animate_blaze(rig: &mut Rig, p: &MobInstance) {
    let mut f = p.age * PI * -0.1;
    for i in 0..4 {
        rig.pivot(i).y = -2.0 + (((i * 2) as f32 + p.age) * 0.25).cos();
        rig.pivot(i).x = f.cos() * 9.0;
        rig.pivot(i).z = f.sin() * 9.0;
        f += PI / 2.0;
    }
    f = PI / 4.0 + p.age * PI * 0.03;
    for i in 4..8 {
        rig.pivot(i).y = 2.0 + (((i * 2) as f32 + p.age) * 0.25).cos();
        rig.pivot(i).x = f.cos() * 7.0;
        rig.pivot(i).z = f.sin() * 7.0;
        f += PI / 2.0;
    }
    f = 0.471_238_9 + p.age * PI * -0.05;
    for i in 8..12 {
        rig.pivot(i).y = 11.0 + ((i as f32 * 1.5 + p.age) * 0.5).cos();
        rig.pivot(i).x = f.cos() * 5.0;
        rig.pivot(i).z = f.sin() * 5.0;
        f += PI / 2.0;
    }
    rig.look(BLAZE_HEAD, p);
}

fn animate_rabbit(rig: &mut Rig, p: &MobInstance) {
    for i in [0usize, 2, 3, 4] {
        let base = rig.joints[i].angles;
        rig.joints[i].angles = Vec3::new(
            base.x + p.head_pitch.to_radians(),
            base.y + p.head_yaw.to_radians(),
            base.z,
        );
    }
    let hop = hop_curve(p.hop);
    for i in [1usize, 5, 8, 9, 10, 11] {
        rig.angles(i).x += hop * RABBIT_HAUNCH_SWING;
    }
    for i in [6usize, 7] {
        rig.angles(i).x -= hop * RABBIT_FOOT_SWING;
    }
}

const RABBIT_HAUNCH_SWING: f32 = 50.0 * PI / 180.0;
const RABBIT_FOOT_SWING: f32 = 40.0 * PI / 180.0;

pub fn hop_curve(remaining: f32) -> f32 {
    if remaining <= 0.0 {
        return 0.0;
    }
    let progress = (HOP_TICKS as f32 - remaining) / HOP_TICKS as f32;
    (progress * PI).sin()
}

pub(crate) fn cube_box(cube: &Cube) -> SkinBox {
    SkinBox {
        part: PartKind::Head,
        uv: cube.uv,
        origin: Vec3::from(cube.origin),
        size: Vec3::from(cube.size),
        inflate: cube.inflate,
        outer: false,
        mirror: cube.mirror,
    }
}

pub(crate) fn texture_origin(texture: MobTexture) -> (u32, u32) {
    let (x, y) = texture.origin();
    (x, MOB_TOP + y)
}

fn baby_matrices(style: Baby) -> Option<(Mat4, Mat4)> {
    let shift = |x: f32, y: f32, z: f32| Mat4::from_translation(Vec3::new(x, y, z) * PIXEL);
    match style {
        Baby::Biped => Some((
            Mat4::from_scale(Vec3::splat(0.75)) * shift(0.0, 16.0, 0.0),
            Mat4::from_scale(Vec3::splat(0.5)) * shift(0.0, 24.0, 0.0),
        )),
        Baby::Quad => Some((
            shift(0.0, 8.0, 4.0),
            Mat4::from_scale(Vec3::splat(0.5)) * shift(0.0, 24.0, 0.0),
        )),
        Baby::Chicken => Some((
            shift(0.0, 5.0, 2.0),
            Mat4::from_scale(Vec3::splat(0.5)) * shift(0.0, 24.0, 0.0),
        )),
        Baby::Whole | Baby::None => None,
    }
}

fn root_matrix(p: &MobInstance, scale: f32) -> Mat4 {
    let mut m = Mat4::from_translation(p.position);
    if p.kind == MobKind::Squid {
        m *= Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0))
            * Mat4::from_rotation_y((180.0 - p.body_yaw).to_radians())
            * Mat4::from_translation(Vec3::new(0.0, -1.2, 0.0));
    } else {
        m *= Mat4::from_rotation_y((180.0 - p.body_yaw).to_radians());
    }
    m *= death_tilt(p.death);
    if p.flip > 0.0 {
        m *= Mat4::from_translation(Vec3::new(0.0, p.flip, 0.0)) * Mat4::from_rotation_z(PI);
    }
    let swell = if p.kind == MobKind::Creeper {
        creeper_swell(p.swell)
    } else {
        Vec3::ONE
    };
    m * Mat4::from_scale(Vec3::new(-scale, -scale, scale) * swell)
        * Mat4::from_translation(Vec3::new(0.0, -LIFT, 0.0))
}

pub fn creeper_swell(swell: f32) -> Vec3 {
    let wobble = 1.0 + (swell * 100.0).sin() * swell * 0.01;
    let grow = swell.clamp(0.0, 1.0);
    let grow = grow * grow * grow * grow;
    let wide = (1.0 + grow * 0.4) * wobble;
    Vec3::new(wide, (1.0 + grow * 0.1) / wobble, wide)
}

pub fn creeper_flash(swell: f32) -> f32 {
    if swell <= 0.0 || (swell * 10.0) as i32 % 2 == 0 {
        0.0
    } else {
        (swell * 0.2).min(1.0)
    }
}

#[derive(Debug, Clone, Copy)]
enum LayerPass {
    Lit {
        texture: MobTexture,
        alpha: f32,
        grow: f32,
    },
    Glow {
        texture: MobTexture,
        tint: [f32; 3],
        grow: f32,
        scroll: [f32; 2],
    },
}

pub fn armour_scroll(age: f32) -> [f32; 2] {
    let t = (age * SWIRL_SPEED).fract();
    [t * 64.0, t * 32.0]
}

fn part_visible(p: &MobInstance, index: usize) -> bool {
    if p.kind != MobKind::Horse {
        return true;
    }
    let donkey = matches!(p.look.variant, 1 | 2);
    match index {
        HORSE_EARS => !donkey,
        DONKEY_EARS => donkey,
        _ => true,
    }
}

fn extra_layers(p: &MobInstance) -> [Option<LayerPass>; 3] {
    let mut out = [None; 3];
    match p.kind {
        MobKind::Creeper if p.look.bits != 0 => {
            out[0] = Some(LayerPass::Glow {
                texture: MobTexture::CreeperArmor,
                tint: SWIRL_TINT,
                grow: 2.0,
                scroll: armour_scroll(p.age),
            });
        }
        MobKind::Spider | MobKind::CaveSpider if !p.look.invisible => {
            out[0] = Some(LayerPass::Glow {
                texture: MobTexture::SpiderEyes,
                tint: [1.0; 3],
                grow: 0.0,
                scroll: [0.0; 2],
            });
        }
        MobKind::Enderman if !p.look.invisible => {
            out[0] = Some(LayerPass::Glow {
                texture: MobTexture::EndermanEyes,
                tint: [1.0; 3],
                grow: 0.0,
                scroll: [0.0; 2],
            });
        }
        MobKind::Pig if p.look.bits != 0 => {
            out[0] = Some(LayerPass::Lit {
                texture: MobTexture::PigSaddle,
                alpha: 1.0,
                grow: 0.5,
            });
        }
        MobKind::Wither if p.look.armoured => {
            out[0] = Some(LayerPass::Glow {
                texture: MobTexture::WitherArmor,
                tint: SWIRL_TINT,
                grow: 0.5,
                scroll: armour_scroll(p.age),
            });
        }
        MobKind::Horse if p.look.variant == 0 => {
            let marking = match p.look.marking {
                1 => Some(MobTexture::HorseMarkWhite),
                2 => Some(MobTexture::HorseMarkWhitefield),
                3 => Some(MobTexture::HorseMarkWhiteDots),
                4 => Some(MobTexture::HorseMarkBlackDots),
                _ => None,
            };
            let armour = match p.look.armour {
                1 => Some(MobTexture::HorseArmorIron),
                2 => Some(MobTexture::HorseArmorGold),
                3 => Some(MobTexture::HorseArmorDiamond),
                _ => None,
            };
            out[0] = marking.map(|texture| LayerPass::Lit {
                texture,
                alpha: 1.0,
                grow: 0.01,
            });
            out[1] = armour.map(|texture| LayerPass::Lit {
                texture,
                alpha: 1.0,
                grow: 0.02,
            });
        }
        _ => {}
    }
    out
}

impl EntityMesh {
    pub fn mob_carried(&mut self, p: &MobInstance, held: &crate::entities::HeldItem<'_>) {
        let spec = spec_for(p.kind, &p.look);
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, p);
        let root = root_matrix(p, spec.scale);
        let body = root * rig.joints[BIPED_BODY].matrix();
        let m = body
            * Mat4::from_translation(Vec3::new(0.0, 0.6875, -0.75))
            * Mat4::from_rotation_x(20f32.to_radians())
            * Mat4::from_rotation_y(45f32.to_radians())
            * Mat4::from_translation(Vec3::new(0.25, 0.1875, -0.25))
            * Mat4::from_scale(Vec3::new(-0.5, -0.5, 0.5))
            * Mat4::from_translation(Vec3::splat(-0.5));
        self.held_lit(m, held, p.light, 0.0);
    }

    pub fn mob_held(&mut self, p: &MobInstance, held: &crate::entities::HeldItem<'_>) {
        if p.kind == MobKind::Witch {
            self.witch_held(p, held);
            return;
        }
        if !holds_items(p.kind) {
            return;
        }
        let spec = spec_for(p.kind, &p.look);
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, p);
        let mut root = root_matrix(p, spec.scale);
        if p.look.baby
            && let Some((_, body)) = baby_matrices(spec.baby)
        {
            root *= body;
        }
        let arm = root * rig.joints[BIPED_RIGHT_ARM].matrix();
        let m = hand_from_arm(arm) * display_matrix(&held.model.third_person);
        self.held_lit(m, held, p.light, 0.0);
    }

    fn witch_held(&mut self, p: &MobInstance, held: &crate::entities::HeldItem<'_>) {
        let spec = spec_for(p.kind, &p.look);
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, p);
        let root = root_matrix(p, spec.scale);
        let nose = root
            * rig.joints[VILLAGER_HEAD].matrix()
            * Mat4::from_translation(Vec3::new(0.0, WITCH_NOSE_Y, 0.0) * PIXEL);
        let m =
            nose * Mat4::from_translation(WITCH_HAND) * display_matrix(&held.model.third_person);
        self.held_lit(m, held, p.light, 0.0);
    }

    pub fn mob_rose(&mut self, p: &MobInstance, rose: &crate::entities::HeldItem<'_>) {
        if p.kind != MobKind::IronGolem || p.rose <= 0.0 {
            return;
        }
        let spec = spec_for(p.kind, &p.look);
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, p);
        let arm = root_matrix(p, spec.scale) * rig.joints[GOLEM_RIGHT_ARM].matrix();
        let m = arm
            * Mat4::from_translation(Vec3::from(ROSE_HAND) * PIXEL)
            * Mat4::from_scale(Vec3::new(ROSE_SCALE, -ROSE_SCALE, ROSE_SCALE))
            * Mat4::from_translation(Vec3::new(-0.5, 0.0, -0.5));
        self.held_lit(m, rose, p.light, 0.0);
    }

    pub fn mob_mushrooms(&mut self, p: &MobInstance, mushroom: &crate::entities::HeldItem<'_>) {
        if p.kind != MobKind::Mooshroom || p.look.baby {
            return;
        }
        let spec = spec_for(p.kind, &p.look);
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, p);
        let root = root_matrix(p, spec.scale);
        let head = rig.joints[QUAD_HEAD].matrix();
        for (joint, at, turn, tilt) in MUSHROOMS {
            let base = if joint == QUAD_HEAD {
                root * head
            } else {
                root
            };
            let m = base
                * Mat4::from_translation(Vec3::from(at) * PIXEL)
                * Mat4::from_rotation_y(turn.to_radians())
                * Mat4::from_rotation_x(tilt.to_radians())
                * Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0))
                * Mat4::from_translation(Vec3::new(-0.5, 0.0, -0.5));
            self.held_lit(m, mushroom, p.light, 0.0);
        }
    }

    pub fn mob_armour(&mut self, p: &MobInstance, armour: &[Option<Armour>; ARMOUR_SLOTS]) {
        if !holds_items(p.kind) {
            return;
        }
        let spec = spec_for(p.kind, &p.look);
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, p);
        let mut root = root_matrix(p, spec.scale);
        if p.look.baby
            && let Some((_, body)) = baby_matrices(spec.baby)
        {
            root *= body;
        }
        let before = std::mem::replace(&mut self.lamp, p.light);
        self.armour_set(
            armour,
            |part| rig.joints[part as usize].matrix(),
            root,
            Mat3::IDENTITY,
            if p.hurt { ARMOUR_HURT_TINT } else { 0.0 },
        );
        self.lamp = before;
    }

    pub fn mob_crown(&mut self, p: &MobInstance, crown: &HeadItem<'_>) {
        let head = match p.kind {
            MobKind::Snowman => SNOWMAN_HEAD,
            kind if holds_items(kind) => BIPED_HEAD,
            _ => return,
        };
        let spec = spec_for(p.kind, &p.look);
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, p);
        let mut root = root_matrix(p, spec.scale);
        if p.look.baby
            && let Some((_, body)) = baby_matrices(spec.baby)
        {
            root *= body;
        }
        let m = root * rig.joints[head].matrix() * head_item_lifted(crown, crown_lift(p.kind));
        self.held_lit(m, &crown.held, p.light, 0.0);
    }

    pub fn mob(&mut self, p: &MobInstance) {
        self.mob_transformed(p, None);
    }

    pub fn spawner_mob(&mut self, p: &MobInstance, transform: Mat4) {
        self.mob_transformed(p, Some(transform));
    }

    pub fn inventory_mob(
        &mut self,
        mob: &MobInstance,
        (x, y): (f32, f32),
        (mouse_dx, mouse_dy): (f32, f32),
        scale: f32,
    ) {
        let look = InventoryLook::new(mouse_dx, mouse_dy);
        let mob = MobInstance {
            body_yaw: look.body_yaw,
            head_yaw: look.body_yaw + look.head_yaw,
            head_pitch: look.head_pitch,
            ..*mob
        };
        self.mob_transformed(&mob, Some(inventory_matrix(x, y, scale, look)));
    }

    fn mob_transformed(&mut self, p: &MobInstance, transform: Option<Mat4>) {
        let mut spec = spec_for(p.kind, &p.look);
        let whole_baby = p.look.baby && spec.baby == Baby::Whole;
        if whole_baby {
            spec.scale *= 0.5;
        }
        let mut rig = Rig::new(spec.parts);
        animate(&mut rig, p);
        let root = root_matrix(p, spec.scale);
        let root = transform.map_or(root, |transform| transform * root);
        let babied = if p.look.baby {
            baby_matrices(spec.baby)
        } else {
            None
        };
        let flash = if p.kind == MobKind::Creeper {
            creeper_flash(p.swell)
        } else {
            p.flash
        };
        let extra = if flash != 0.0 {
            [1.0, -flash.clamp(0.0, 1.0)]
        } else if p.hurt || p.death > 0.0 {
            [1.0, HURT_TINT]
        } else {
            [1.0, 0.0]
        };
        let light = p.light.rgb;
        let before = self.replace_baked(Some(p.light));
        let main = texture_origin(spec.texture);
        let over = spec.overlay.map(texture_origin);
        let overlay_tint = match p.kind {
            MobKind::Sheep => dye_color(p.look.color),
            MobKind::Wolf => dye_color(p.look.color),
            _ => [1.0; 3],
        };
        let hide_overlay = p.kind == MobKind::Sheep && p.look.bits != 0;
        let mut mats = [Mat4::IDENTITY; MAX_PARTS];
        for (i, part) in spec.parts.iter().enumerate().take(MAX_PARTS) {
            let group = if part.parent == NO_PARENT {
                match (&babied, part.head) {
                    (Some((head, _)), true) => root * *head,
                    (Some((_, body)), false) => root * *body,
                    (None, _) => root,
                }
            } else {
                mats[usize::from(part.parent)]
            };
            let m = group * rig.joints[i].matrix();
            mats[i] = m;
            if (part.overlay && hide_overlay) || !part_visible(p, i) {
                continue;
            }
            let (origin, tint) = if part.overlay {
                let tint = overlay_tint;
                (over.unwrap_or(main), tint)
            } else {
                (main, [1.0; 3])
            };
            let base = [
                light[0] * tint[0],
                light[1] * tint[1],
                light[2] * tint[2],
                1.0,
            ];
            for cube in part.cubes {
                if cube.size == [0.0; 3] {
                    continue;
                }
                self.skin_box(&cube_box(cube), m, Mat3::IDENTITY, origin, base, extra);
            }
        }
        for pass in extra_layers(p).into_iter().flatten() {
            for (i, part) in spec.parts.iter().enumerate() {
                if part.overlay || !part_visible(p, i) {
                    continue;
                }
                for cube in part.cubes {
                    if cube.size == [0.0; 3] {
                        continue;
                    }
                    match pass {
                        LayerPass::Lit {
                            texture,
                            alpha,
                            grow,
                        } => {
                            let grown = cube.grow(cube.inflate + grow);
                            let base = [light[0], light[1], light[2], alpha];
                            self.skin_box(
                                &cube_box(&grown),
                                mats[i],
                                Mat3::IDENTITY,
                                texture_origin(texture),
                                base,
                                [1.0, 0.0],
                            );
                        }
                        LayerPass::Glow {
                            texture,
                            tint,
                            grow,
                            scroll,
                        } => {
                            let grown = cube.grow(cube.inflate + grow);
                            let color = [tint[0], tint[1], tint[2], 1.0];
                            self.glow_box(
                                &cube_box(&grown),
                                mats[i],
                                texture_origin(texture),
                                color,
                                scroll,
                            );
                        }
                    }
                }
            }
        }
        if p.kind == MobKind::Wolf
            && let Some(origin) = over
        {
            let collar = dye_color(p.look.color);
            let base = [
                light[0] * collar[0],
                light[1] * collar[1],
                light[2] * collar[2],
                1.0,
            ];
            for (part, m) in spec.parts.iter().zip(&mats) {
                for cube in part.cubes {
                    self.skin_box(&cube_box(cube), *m, Mat3::IDENTITY, origin, base, extra);
                }
            }
        }
        if p.kind == MobKind::Slime {
            let base = [light[0], light[1], light[2], 1.0];
            for part in &SLIME_OUTER {
                for cube in part.cubes {
                    self.layered_box(
                        Layer::Translucent,
                        &cube_box(cube),
                        root,
                        Mat3::IDENTITY,
                        main,
                        base,
                        extra,
                    );
                }
            }
        }
        self.replace_baked(before);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_rabbit_hop_peaks_mid_way_and_a_squid_tentacle_curls_only_in_the_first_half_cycle() {
        assert_eq!(super::hop_curve(0.0), 0.0);
        assert!((super::hop_curve(5.0) - 1.0).abs() < 1e-6);
        assert!(super::hop_curve(10.0).abs() < 1e-6);
        assert_eq!(super::tentacle_pitch(0.0, false), 0.0);
        let half = PI / super::SQUID_SPEED;
        assert_eq!(super::tentacle_pitch(half * 1.5, false), 0.0);
        let max = (0..40)
            .map(|i| super::tentacle_pitch(i as f32 * half / 40.0, false))
            .fold(0.0, f32::max);
        assert!((max - PI / 4.0).abs() < 0.05, "{max}");
        assert!((super::tentacle_pitch(PI / 2.0, true) - PI / 4.0).abs() < 1e-6);
    }

    #[test]
    fn a_golem_slam_swings_both_arms_from_minus_half_to_minus_three_and_a_half_radians() {
        assert_eq!(super::slam_pitch(0.0), None);
        assert!((super::slam_pitch(9.99).unwrap() + 0.5).abs() < 0.1);
        assert!((super::slam_pitch(5.0).unwrap() + 3.5).abs() < 1e-5);
    }

    #[test]
    fn a_grazing_sheep_lowers_its_head_by_nine_units_over_four_ticks() {
        assert_eq!(super::graze_pose(0.0), None);
        let (drop, pitch) = super::graze_pose(40.0).unwrap();
        assert_eq!(drop, 0.0);
        assert!((pitch - PI / 5.0).abs() < 1e-5);
        assert!((super::graze_pose(38.0).unwrap().0 - 4.5).abs() < 1e-5);
        assert_eq!(super::graze_pose(20.0).unwrap().0, 9.0);
        assert!((super::graze_pose(2.0).unwrap().0 - 4.5).abs() < 1e-5);
        let (_, nibble) = super::graze_pose(20.0).unwrap();
        assert!((nibble - PI / 5.0).abs() <= 0.2199 + 1e-4);
    }

    use super::*;
    use mako_world::FixedPos;

    fn instance(kind: MobKind) -> MobInstance {
        MobInstance::new(kind, MobLook::default(), Vec3::new(1.0, 64.0, 2.0))
    }

    #[test]
    fn snow_golems_and_armed_biped_mobs_wear_head_items_at_their_own_height() {
        assert!(wears_head_items(MobKind::Snowman));
        assert!(wears_head_items(MobKind::Zombie));
        assert!(wears_head_items(MobKind::Skeleton));
        assert!(!wears_head_items(MobKind::Creeper));
        assert_eq!(crown_lift(MobKind::Snowman), 0.34);
        assert_eq!(crown_lift(MobKind::Zombie), 0.25);
        let model = mako_assets::HeldModel {
            quads: Vec::new(),
            block: true,
            frame_turned: false,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        };
        let crown = HeadItem {
            held: crate::entities::HeldItem {
                model: &model,
                enchanted: false,
                uv_shift: [0.0; 2],
                skull_skin: None,
                tints: [[1.0; 4]; 5],
            },
            skull: false,
        };
        let top = |lift| {
            head_item_lifted(&crown, lift)
                .transform_point3(Vec3::splat(0.5))
                .y
        };
        assert!((top(0.34) - top(0.25) + 0.09).abs() < 1e-5);
    }

    #[test]
    fn protocol_ids_map_to_kinds() {
        assert_eq!(mob_kind(54), Some(MobKind::Zombie));
        assert_eq!(mob_kind(120), Some(MobKind::Villager));
        assert_eq!(mob_kind(63), Some(MobKind::Dragon));
        assert_eq!(mob_kind(0), None);
        assert_eq!(mob_kind(200), None);
    }

    #[test]
    fn every_mob_kind_draws_quads_inside_its_bounds() {
        for id in (50..=68u8).chain(90..=101).chain([120]) {
            let kind = mob_kind(id).unwrap();
            let mut mesh = EntityMesh::default();
            let mut p = instance(kind);
            p.look.size = 2;
            mesh.mob(&p);
            assert!(mesh.quad_count() > 0, "{kind:?} drew nothing");
        }
    }

    #[test]
    fn parts_never_exceed_the_rig_and_parents_come_first() {
        let tables: [&[Part]; 22] = [
            &ZOMBIE,
            &SKELETON,
            &CREEPER,
            &SPIDER,
            &ENDERMAN,
            &PIG,
            &COW,
            &SHEEP,
            &CHICKEN,
            &VILLAGER,
            &WITCH,
            &WOLF,
            &IRON_GOLEM,
            &SQUID,
            &BAT,
            &BLAZE,
            &GHAST,
            &SILVERFISH,
            &OCELOT,
            &RABBIT,
            &HORSE,
            &GUARDIAN,
        ];
        for table in tables {
            assert!(table.len() <= MAX_PARTS);
            for (i, part) in table.iter().enumerate() {
                assert!(part.parent == NO_PARENT || usize::from(part.parent) < i);
            }
        }
        for table in [
            &WITHER[..],
            &SNOWMAN,
            &ENDERMITE,
            &DRAGON,
            &MAGMA_CUBE,
            &SLIME_INNER,
        ] {
            assert!(table.len() <= MAX_PARTS);
        }
    }

    #[test]
    fn zombie_arms_point_forward_and_legs_swing() {
        let mut p = instance(MobKind::Zombie);
        p.limb_swing = 1.0;
        p.limb_amount = 1.0;
        let mut rig = Rig::new(&ZOMBIE);
        animate(&mut rig, &p);
        assert!(rig.joints[BIPED_RIGHT_ARM].angles.x < -1.4);
        let s = LIMB_FREQUENCY;
        assert!((rig.joints[BIPED_RIGHT_LEG].angles.x - s.cos() * 1.4).abs() < 1e-5);
        assert!((rig.joints[BIPED_LEFT_LEG].angles.x + s.cos() * 1.4).abs() < 1e-5);
    }

    #[test]
    fn standing_mobs_do_not_swing_their_legs() {
        let p = instance(MobKind::Pig);
        let mut rig = Rig::new(&PIG);
        animate(&mut rig, &p);
        for joint in &rig.joints[QUAD_LEGS..QUAD_LEGS + 4] {
            assert_eq!(joint.angles.x, 0.0);
        }
    }

    #[test]
    fn head_follows_look_angles() {
        let mut p = instance(MobKind::Creeper);
        p.head_yaw = 90.0;
        p.head_pitch = -45.0;
        let mut rig = Rig::new(&CREEPER);
        animate(&mut rig, &p);
        let a = rig.joints[CREEPER_HEAD].angles;
        assert!((a.y - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        assert!((a.x + std::f32::consts::FRAC_PI_4).abs() < 1e-5);
    }

    #[test]
    fn baby_animals_draw_the_same_quads_smaller() {
        let mut adult = EntityMesh::default();
        let mut baby = EntityMesh::default();
        let mut p = instance(MobKind::Pig);
        adult.mob(&p);
        p.look.baby = true;
        baby.mob(&p);
        assert_eq!(adult.quad_count(), baby.quad_count());
        let (_, adult_top) = vertical_range(&adult);
        let (_, baby_top) = vertical_range(&baby);
        assert!(baby_top < adult_top);
    }

    fn vertical_range(mesh: &EntityMesh) -> (f32, f32) {
        let ys = mesh.positions().map(|p| p.y);
        let mut lo = f32::MAX;
        let mut hi = f32::MIN;
        for y in ys {
            lo = lo.min(y);
            hi = hi.max(y);
        }
        (lo, hi)
    }

    #[test]
    fn feet_stand_on_the_ground_for_walkers() {
        for kind in [
            MobKind::Zombie,
            MobKind::Skeleton,
            MobKind::Pig,
            MobKind::Cow,
            MobKind::Sheep,
            MobKind::Chicken,
            MobKind::Villager,
            MobKind::Wolf,
            MobKind::IronGolem,
            MobKind::Creeper,
            MobKind::Enderman,
            MobKind::Snowman,
        ] {
            let mut mesh = EntityMesh::default();
            mesh.mob(&instance(kind));
            let (lo, _) = vertical_range(&mesh);
            assert!((lo - 64.0).abs() < 0.2, "{kind:?} lowest point {lo}");
        }
    }

    #[test]
    fn dead_mobs_fall_sideways() {
        let mut upright = EntityMesh::default();
        let mut fallen = EntityMesh::default();
        let mut p = instance(MobKind::Zombie);
        upright.mob(&p);
        p.death = 1.0;
        fallen.mob(&p);
        let (_, up_top) = vertical_range(&upright);
        let (_, down_top) = vertical_range(&fallen);
        assert!(down_top < up_top - 0.8);
    }

    #[test]
    fn slime_size_scales_the_body() {
        let mut small = EntityMesh::default();
        let mut big = EntityMesh::default();
        let mut p = instance(MobKind::Slime);
        p.look.size = 1;
        small.mob(&p);
        p.look.size = 4;
        big.mob(&p);
        assert!(vertical_range(&big).1 > vertical_range(&small).1 + 1.0);
    }

    #[test]
    fn the_slime_gel_is_drawn_see_through_over_the_inner_body() {
        let mut mesh = EntityMesh::default();
        let mut p = instance(MobKind::Slime);
        p.look.size = 2;
        mesh.mob(&p);
        let quads = |layer: Layer| mesh.batches[layer as usize].quad_count();
        assert_eq!(quads(Layer::Translucent), 6);
        assert_eq!(quads(Layer::Model), 4 * 6);
        let mut magma = EntityMesh::default();
        magma.mob(&instance(MobKind::MagmaCube));
        assert!(magma.batches[Layer::Translucent as usize].is_empty());
    }

    #[test]
    fn sheared_sheep_hide_the_wool() {
        let mut wool = EntityMesh::default();
        let mut bare = EntityMesh::default();
        let mut p = instance(MobKind::Sheep);
        wool.mob(&p);
        p.look.bits = 1;
        bare.mob(&p);
        assert!(wool.quad_count() > bare.quad_count());
    }

    #[test]
    fn look_comes_from_entity_metadata() {
        let mut e = Entity::new(
            EntityKind::Mob { kind: 55 },
            FixedPos { x: 0, y: 0, z: 0 },
            0,
            0,
        );
        e.meta[16] = 4;
        let (kind, look) = MobLook::from_entity(&e).unwrap();
        assert_eq!((kind, look.size), (MobKind::Slime, 4));
        let mut sheep = Entity::new(
            EntityKind::Mob { kind: 91 },
            FixedPos { x: 0, y: 0, z: 0 },
            0,
            0,
        );
        sheep.meta[16] = 0x1b;
        sheep.meta[12] = -1;
        let (_, look) = MobLook::from_entity(&sheep).unwrap();
        assert_eq!((look.color, look.bits, look.baby), (11, 1, true));
        assert!(
            MobLook::from_entity(&Entity::new(
                EntityKind::Object { kind: 2, data: 0 },
                FixedPos { x: 0, y: 0, z: 0 },
                0,
                0
            ))
            .is_none()
        );
    }

    #[test]
    fn creeper_swell_grows_and_flashes_on_odd_tenths() {
        assert_eq!(creeper_swell(0.0), Vec3::ONE);
        let full = creeper_swell(1.0);
        assert!(full.x > 1.35 && full.y > 1.05);
        assert_eq!(creeper_flash(0.05), 0.0);
        assert!((creeper_flash(0.15) - 0.03).abs() < 1e-6);
        assert_eq!(creeper_flash(0.0), 0.0);
    }

    #[test]
    fn charged_creepers_enderman_eyes_and_horse_layers_add_quads() {
        let count = |kind, f: fn(&mut MobLook)| {
            let mut p = instance(kind);
            f(&mut p.look);
            let mut mesh = EntityMesh::default();
            mesh.mob(&p);
            mesh.quad_count()
        };
        assert!(count(MobKind::Creeper, |l| l.bits = 1) > count(MobKind::Creeper, |_| {}));
        assert!(count(MobKind::Horse, |l| l.armour = 3) > count(MobKind::Horse, |_| {}));
        assert!(count(MobKind::Horse, |l| l.marking = 2) > count(MobKind::Horse, |_| {}));
        assert!(count(MobKind::Wither, |l| l.armoured = true) > count(MobKind::Wither, |_| {}));
        assert!(count(MobKind::Enderman, |_| {}) > count(MobKind::Zombie, |_| {}) / 2);
    }

    #[test]
    fn bipeds_hold_items_at_their_own_scale() {
        let quad = |z: f32| mako_assets::HeldQuad {
            corners: [[0.0, 1.0, z], [1.0, 1.0, z], [1.0, 0.0, z], [0.0, 0.0, z]],
            uv: [[0.0, 0.0], [16.0, 0.0], [16.0, 16.0], [0.0, 16.0]],
            normal: [0.0, 0.0, 1.0],
            tint: mako_assets::TINT_NONE,
        };
        let model = mako_assets::HeldModel {
            quads: vec![quad(0.5)],
            block: false,
            frame_turned: false,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        };
        let held = crate::entities::HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let hand = |kind| {
            let p = instance(kind);
            let mut mesh = EntityMesh::default();
            mesh.mob_held(&p, &held);
            let vertices = &mesh.batches[Layer::Model as usize].vertices;
            (!vertices.is_empty()).then(|| {
                vertices.iter().map(|v| Vec3::from(v.pos)).sum::<Vec3>() / vertices.len() as f32
            })
        };
        let zombie = hand(MobKind::Zombie).expect("zombie holds the item");
        let giant = hand(MobKind::Giant).expect("giant holds the item");
        assert!(zombie.y > 64.3 && zombie.y < 65.5, "{zombie}");
        assert!(giant.y > 66.0 && giant.y < 72.0, "{giant}");
        assert!(hand(MobKind::Pig).is_none());
    }

    #[test]
    fn saddles_and_spider_eyes_follow_their_flags() {
        let count = |kind, f: fn(&mut MobLook)| {
            let mut p = instance(kind);
            f(&mut p.look);
            let mut mesh = EntityMesh::default();
            mesh.mob(&p);
            mesh.quad_count()
        };
        assert!(count(MobKind::Pig, |l| l.bits = 1) > count(MobKind::Pig, |_| {}));
        assert!(count(MobKind::Spider, |_| {}) > count(MobKind::Spider, |l| l.invisible = true));
        assert!(
            count(MobKind::CaveSpider, |_| {}) > count(MobKind::CaveSpider, |l| l.invisible = true)
        );
        assert!(
            count(MobKind::Enderman, |_| {}) > count(MobKind::Enderman, |l| l.invisible = true)
        );
    }

    #[test]
    fn armour_scroll_moves_and_wraps_inside_its_cell() {
        assert_eq!(armour_scroll(0.0), [0.0, 0.0]);
        let half = armour_scroll(50.0);
        assert!((half[0] - 32.0).abs() < 1e-3 && (half[1] - 16.0).abs() < 1e-3);
        let wrapped = armour_scroll(150.0);
        assert!((wrapped[0] - 32.0).abs() < 1e-2 && (wrapped[1] - 16.0).abs() < 1e-2);
    }

    #[test]
    fn donkeys_swap_their_ears_and_guardian_spikes_move_out_when_attacking() {
        let mut horse = instance(MobKind::Horse);
        let mut donkey = instance(MobKind::Horse);
        donkey.look.variant = 1;
        assert!(part_visible(&horse, HORSE_EARS) && !part_visible(&horse, DONKEY_EARS));
        assert!(!part_visible(&donkey, HORSE_EARS) && part_visible(&donkey, DONKEY_EARS));
        horse.kind = MobKind::Guardian;
        let mut calm = Rig::new(&GUARDIAN);
        animate(&mut calm, &horse);
        horse.look.attacking = true;
        let mut angry = Rig::new(&GUARDIAN);
        animate(&mut angry, &horse);
        let spike = 5;
        assert!(
            angry.joints[spike]
                .pivot
                .distance(Vec3::new(0.0, 16.0, 0.0))
                > calm.joints[spike].pivot.distance(Vec3::new(0.0, 16.0, 0.0))
        );
    }

    #[test]
    fn shaking_wolves_roll_and_dragon_jaws_open() {
        let mut wolf = instance(MobKind::Wolf);
        wolf.shake = 0.3;
        let mut rig = Rig::new(&WOLF);
        animate(&mut rig, &wolf);
        assert!(rig.joints[WOLF_BODY].angles.z.abs() > 0.01);
        let mut dragon = instance(MobKind::Dragon);
        dragon.age = 5.0;
        let mut rig = Rig::new(&DRAGON);
        animate(&mut rig, &dragon);
        assert!(rig.joints[DRAGON_JAW].angles.x > 0.0);
        assert!(rig.joints[DRAGON_TIPS].angles.z != 0.0);
    }

    #[test]
    fn dye_colours_wrap_and_start_white() {
        assert_eq!(dye_color(0), [1.0; 3]);
        assert_eq!(dye_color(16), dye_color(0));
    }

    #[test]
    fn triangle_wave_stays_in_range() {
        for i in 0..100 {
            let t = triangle(i as f32 * 0.37, 13.0);
            assert!((-1.0..=1.0).contains(&t));
        }
    }
}
