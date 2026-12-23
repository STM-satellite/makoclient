use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_8, PI, TAU};

use glam::{Mat4, Vec3};
use mako_assets::{Image, VersionJar};

use super::swim_stroke;
pub use crate::mob_parts::MAX_PARTS;
use crate::mob_parts::{Cube, NO_PARENT, c};
use crate::player_model::{Joint, PIXEL, PartKind, SkinBox, box_faces};

const HALF_PI: f32 = FRAC_PI_2;
const FRAC_PI_9: f32 = PI / 9.0;
const LIMB_FREQUENCY: f32 = 0.6662;
/// How far above the feet a model's origin sits, before the entity's scale
/// (`1.21.11-model-pose`; 1.8.9 lifts by a little more).
const MODEL_LIFT: f32 = 1.501;
const LEG_SWING: f32 = 1.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Baby {
    None,
    Biped,
    Quad,
    /// A quadruped whose baby head shrinks less than its body (polar bear).
    Bear,
    Chicken,
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PartAnim {
    Static,
    /// A cape (bit 0 of `MobPose::accessories`) or a wing of an elytra (bit 1): not drawn unless
    /// the bit is set.
    Accessory {
        bit: u8,
        side: f32,
    },
    Look,
    Limb {
        phase: f32,
        gain: f32,
        clamp: f32,
    },
    Arm {
        phase: f32,
    },
    RaisedArm {
        side: f32,
    },
    /// Swinging like a walker's; while the mob is aggressive both arms come forward and level,
    /// or take the bow aim when a bow is held.
    SkeletonArm {
        side: f32,
    },
    /// An illager's arm: swinging like a walker's, but both arms come forward and level
    /// when a crossbow is held (fitted to real frames of a pillager).
    CrossbowArm {
        side: f32,
    },
    SpiderLeg {
        index: u8,
    },
    Wing {
        side: f32,
    },
    /// A vex's wing: flaps all the time (also when the server says on ground), `side` is +1
    /// for the right wing and -1 for the left.
    VexWing {
        side: f32,
    },
    GolemLeg {
        side: f32,
    },
    GolemArm {
        side: f32,
    },
    Tail,
    /// A guardian's tail segment wagging about the vertical axis with this amplitude (radians).
    GuardianTail {
        amp: f32,
    },
    Stand {
        slot: u8,
    },
    Hostile(HostileAnim),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobPart {
    pub name: &'static str,
    pub cubes: &'static [Cube],
    pub pivot: [f32; 3],
    pub angles: [f32; 3],
    pub parent: u8,
    pub head: bool,
    pub overlay: bool,
    pub translucent: bool,
    pub anim: PartAnim,
}

const fn part(name: &'static str, cubes: &'static [Cube], pivot: [f32; 3]) -> MobPart {
    MobPart {
        name,
        cubes,
        pivot,
        angles: [0.0; 3],
        parent: NO_PARENT,
        head: false,
        overlay: false,
        translucent: false,
        anim: PartAnim::Static,
    }
}

impl MobPart {
    pub const fn rot(mut self, x: f32, y: f32, z: f32) -> Self {
        self.angles = [x, y, z];
        self
    }

    pub const fn of(mut self, parent: u8) -> Self {
        self.parent = parent;
        self
    }

    pub const fn head(mut self) -> Self {
        self.head = true;
        self
    }

    pub const fn over(mut self) -> Self {
        self.overlay = true;
        self
    }

    pub const fn translucent(mut self) -> Self {
        self.translucent = true;
        self
    }

    pub const fn anim(mut self, anim: PartAnim) -> Self {
        self.anim = anim;
        self
    }

    pub const fn look(mut self) -> Self {
        self.head = true;
        self.anim = PartAnim::Look;
        self
    }

    pub const fn limb(mut self, phase: f32, gain: f32) -> Self {
        self.anim = PartAnim::Limb {
            phase,
            gain,
            clamp: 0.0,
        };
        self
    }

    pub const fn clamped_limb(mut self, phase: f32, gain: f32, clamp: f32) -> Self {
        self.anim = PartAnim::Limb { phase, gain, clamp };
        self
    }

    pub const fn arm(mut self, phase: f32) -> Self {
        self.anim = PartAnim::Arm { phase };
        self
    }
}

/// How a glowing layer's opacity behaves over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlowKind {
    /// Always fully drawn (the texture's own alpha shapes it).
    Steady,
    /// One of the two pulsating spot layers (0 or 1).
    Spots(u8),
    /// The beating heart.
    Heart,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glow {
    pub texture: &'static str,
    pub kind: GlowKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobModel {
    pub name: &'static str,
    pub texture: &'static str,
    pub tex_size: [u32; 2],
    pub overlay_texture: Option<&'static str>,
    /// The glowing eyes texture, drawn over the whole model at full brightness.
    pub eyes_texture: Option<&'static str>,
    /// More full brightness layers over the base quads (the warden's glowing ribs, spots and
    /// heart), each in its own texture cell after the eyes.
    pub glow: &'static [Glow],
    pub scale: f32,
    pub baby: Baby,
    pub parts: &'static [MobPart],
}

const fn model(
    name: &'static str,
    texture: &'static str,
    tex_size: [u32; 2],
    scale: f32,
    parts: &'static [MobPart],
) -> MobModel {
    MobModel {
        name,
        texture,
        tex_size,
        overlay_texture: None,
        eyes_texture: None,
        glow: &[],
        scale,
        baby: Baby::None,
        parts,
    }
}

impl MobModel {
    const fn with_baby(mut self, baby: Baby) -> Self {
        self.baby = baby;
        self
    }

    const fn with_overlay(mut self, texture: &'static str) -> Self {
        self.overlay_texture = Some(texture);
        self
    }

    const fn with_eyes(mut self, texture: &'static str) -> Self {
        self.eyes_texture = Some(texture);
        self
    }

    const fn with_glow(mut self, glow: &'static [Glow]) -> Self {
        self.glow = glow;
        self
    }
}

const WARDEN_GLOW: [Glow; 4] = [
    Glow {
        texture: "assets/minecraft/textures/entity/warden/warden_bioluminescent_layer.png",
        kind: GlowKind::Steady,
    },
    Glow {
        texture: "assets/minecraft/textures/entity/warden/warden_pulsating_spots_1.png",
        kind: GlowKind::Spots(0),
    },
    Glow {
        texture: "assets/minecraft/textures/entity/warden/warden_pulsating_spots_2.png",
        kind: GlowKind::Spots(1),
    },
    Glow {
        texture: "assets/minecraft/textures/entity/warden/warden_heart.png",
        kind: GlowKind::Heart,
    },
];

const BIPED_HEAD: u8 = 0;

const BIPED_ARM_R: [Cube; 1] = [c([40.0, 16.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0])];
const BIPED_ARM_L: [Cube; 1] = [c([40.0, 16.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]).flip()];
const BIPED_LEG_R: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])];
const BIPED_LEG_L: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).flip()];

const ZOMBIE_HEAD: [Cube; 1] = [c([0.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0])];
const ZOMBIE_BODY: Cube = c([16.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]);

static ZOMBIE_PARTS: [MobPart; 6] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &BIPED_ARM_R, [-5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: 1.0 }),
    part("left_arm", &BIPED_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: -1.0 }),
    part("right_leg", &BIPED_LEG_R, [-1.9, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &BIPED_LEG_L, [1.9, 12.0, 0.0]).limb(PI, LEG_SWING),
];

const SKELETON_ARM: [Cube; 1] = [c([40.0, 16.0], [-1.0, -2.0, -1.0], [2.0, 12.0, 2.0])];
const SKELETON_ARM_L: [Cube; 1] = [c([40.0, 16.0], [-1.0, -2.0, -1.0], [2.0, 12.0, 2.0]).flip()];
const SKELETON_LEG: [Cube; 1] = [c([0.0, 16.0], [-1.0, 0.0, -1.0], [2.0, 12.0, 2.0])];
const SKELETON_LEG_L: [Cube; 1] = [c([0.0, 16.0], [-1.0, 0.0, -1.0], [2.0, 12.0, 2.0]).flip()];

static SKELETON_PARTS: [MobPart; 6] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &SKELETON_ARM, [-5.0, 2.0, 0.0]).anim(PartAnim::SkeletonArm { side: 1.0 }),
    part("left_arm", &SKELETON_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::SkeletonArm { side: -1.0 }),
    part("right_leg", &SKELETON_LEG, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &SKELETON_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING),
];

/// Skeletons with nothing in the hand let the arms swing like a player's.
static WITHER_PARTS: [MobPart; 6] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &SKELETON_ARM, [-5.0, 2.0, 0.0]).anim(PartAnim::SkeletonArm { side: 1.0 }),
    part("left_arm", &SKELETON_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::SkeletonArm { side: -1.0 }),
    part("right_leg", &SKELETON_LEG, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &SKELETON_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING),
];

const OUTER: f32 = 0.25;
const STRAY_HEAD_OUT: [Cube; 1] = [ZOMBIE_HEAD[0].grow(OUTER)];
const STRAY_BODY_OUT: [Cube; 1] = [ZOMBIE_BODY.grow(OUTER)];
// The clothes are cut for a player's four wide limbs, not the bones' two; the leg offsets put
// a player's hip at 1.9 pixels under the skeleton's leg at 2.
const STRAY_ARM_OUT: [Cube; 1] = [BIPED_ARM_R[0].grow(OUTER)];
const STRAY_ARM_L_OUT: [Cube; 1] = [BIPED_ARM_L[0].grow(OUTER)];
const STRAY_LEG_OUT: [Cube; 1] = [c([0.0, 16.0], [-1.9, 0.0, -2.0], [4.0, 12.0, 4.0]).grow(OUTER)];
const STRAY_LEG_L_OUT: [Cube; 1] = [c([0.0, 16.0], [-2.1, 0.0, -2.0], [4.0, 12.0, 4.0])
    .flip()
    .grow(OUTER)];

/// The stray: a skeleton with a clothing layer in its own texture, inflated by a quarter pixel.
static STRAY_PARTS: [MobPart; 12] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &SKELETON_ARM, [-5.0, 2.0, 0.0]).anim(PartAnim::SkeletonArm { side: 1.0 }),
    part("left_arm", &SKELETON_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::SkeletonArm { side: -1.0 }),
    part("right_leg", &SKELETON_LEG, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &SKELETON_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("head_layer", &STRAY_HEAD_OUT, [0.0, 0.0, 0.0])
        .of(0)
        .over(),
    part("body_layer", &STRAY_BODY_OUT, [0.0, 0.0, 0.0])
        .of(1)
        .over(),
    part("right_arm_layer", &STRAY_ARM_OUT, [0.0, 0.0, 0.0])
        .of(2)
        .over(),
    part("left_arm_layer", &STRAY_ARM_L_OUT, [0.0, 0.0, 0.0])
        .of(3)
        .over(),
    part("right_leg_layer", &STRAY_LEG_OUT, [0.0, 0.0, 0.0])
        .of(4)
        .over(),
    part("left_leg_layer", &STRAY_LEG_L_OUT, [0.0, 0.0, 0.0])
        .of(5)
        .over(),
];

// The drowned keeps its left limbs at their own texture offsets (32, 48) and (16, 48) instead of
// mirroring the right ones (read off its texture: the zombie's lower left quarter is empty).
const DROWNED_ARM_L: [Cube; 1] = [c([32.0, 48.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0])];
const DROWNED_LEG_L: [Cube; 1] = [c([16.0, 48.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])];
const DROWNED_HEAD_OUT: [Cube; 1] = [ZOMBIE_HEAD[0].grow(OUTER)];
const DROWNED_BODY_OUT: [Cube; 1] = [ZOMBIE_BODY.grow(OUTER)];
const DROWNED_ARM_R_OUT: [Cube; 1] = [BIPED_ARM_R[0].grow(OUTER)];
const DROWNED_ARM_L_OUT: [Cube; 1] = [DROWNED_ARM_L[0].grow(OUTER)];
const DROWNED_LEG_R_OUT: [Cube; 1] = [BIPED_LEG_R[0].grow(OUTER)];
const DROWNED_LEG_L_OUT: [Cube; 1] = [DROWNED_LEG_L[0].grow(OUTER)];

static DROWNED_PARTS: [MobPart; 12] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &BIPED_ARM_R, [-5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: 1.0 }),
    part("left_arm", &DROWNED_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: -1.0 }),
    part("right_leg", &BIPED_LEG_R, [-1.9, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &DROWNED_LEG_L, [1.9, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("head_layer", &DROWNED_HEAD_OUT, [0.0, 0.0, 0.0])
        .of(0)
        .over(),
    part("body_layer", &DROWNED_BODY_OUT, [0.0, 0.0, 0.0])
        .of(1)
        .over(),
    part("right_arm_layer", &DROWNED_ARM_R_OUT, [0.0, 0.0, 0.0])
        .of(2)
        .over(),
    part("left_arm_layer", &DROWNED_ARM_L_OUT, [0.0, 0.0, 0.0])
        .of(3)
        .over(),
    part("right_leg_layer", &DROWNED_LEG_R_OUT, [0.0, 0.0, 0.0])
        .of(4)
        .over(),
    part("left_leg_layer", &DROWNED_LEG_L_OUT, [0.0, 0.0, 0.0])
        .of(5)
        .over(),
];

const CREEPER_LEG: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 6.0, 4.0])];

static CREEPER_PARTS: [MobPart; 6] = [
    part("head", &ZOMBIE_HEAD, [0.0, 6.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 6.0, 0.0]),
    part("leg_back_right", &CREEPER_LEG, [-2.0, 18.0, 4.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &CREEPER_LEG, [2.0, 18.0, 4.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &CREEPER_LEG, [-2.0, 18.0, -4.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &CREEPER_LEG, [2.0, 18.0, -4.0]).limb(0.0, LEG_SWING),
];

const SPIDER_NECK: [Cube; 1] = [c([0.0, 0.0], [-3.0, -3.0, -3.0], [6.0, 6.0, 6.0])];
const SPIDER_HEAD: [Cube; 1] = [c([32.0, 4.0], [-4.0, -4.0, -8.0], [8.0, 8.0, 8.0])];
const SPIDER_BODY: [Cube; 1] = [c([0.0, 12.0], [-5.0, -4.0, -6.0], [10.0, 8.0, 12.0])];
const SPIDER_LEG_RIGHT: [Cube; 1] = [c([18.0, 0.0], [-15.0, -1.0, -1.0], [16.0, 2.0, 2.0])];
const SPIDER_LEG_LEFT: [Cube; 1] = [c([18.0, 0.0], [-1.0, -1.0, -1.0], [16.0, 2.0, 2.0])];

static SPIDER_PARTS: [MobPart; 11] = [
    part("head", &SPIDER_HEAD, [0.0, 15.0, -3.0]).look(),
    part("neck", &SPIDER_NECK, [0.0, 15.0, 0.0]),
    part("body", &SPIDER_BODY, [0.0, 15.0, 9.0]),
    part("leg_right_0", &SPIDER_LEG_RIGHT, [-4.0, 15.0, 2.0])
        .anim(PartAnim::SpiderLeg { index: 0 }),
    part("leg_left_0", &SPIDER_LEG_LEFT, [4.0, 15.0, 2.0]).anim(PartAnim::SpiderLeg { index: 1 }),
    part("leg_right_1", &SPIDER_LEG_RIGHT, [-4.0, 15.0, 1.0])
        .anim(PartAnim::SpiderLeg { index: 2 }),
    part("leg_left_1", &SPIDER_LEG_LEFT, [4.0, 15.0, 1.0]).anim(PartAnim::SpiderLeg { index: 3 }),
    part("leg_right_2", &SPIDER_LEG_RIGHT, [-4.0, 15.0, 0.0])
        .anim(PartAnim::SpiderLeg { index: 4 }),
    part("leg_left_2", &SPIDER_LEG_LEFT, [4.0, 15.0, 0.0]).anim(PartAnim::SpiderLeg { index: 5 }),
    part("leg_right_3", &SPIDER_LEG_RIGHT, [-4.0, 15.0, -1.0])
        .anim(PartAnim::SpiderLeg { index: 6 }),
    part("leg_left_3", &SPIDER_LEG_LEFT, [4.0, 15.0, -1.0]).anim(PartAnim::SpiderLeg { index: 7 }),
];

const ENDERMAN_HAT: [Cube; 1] = [c([0.0, 16.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0]).grow(-0.5)];
const ENDERMAN_BODY: [Cube; 1] = [c([32.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0])];
const ENDERMAN_LIMB: [Cube; 1] = [c([56.0, 0.0], [-1.0, -2.0, -1.0], [2.0, 30.0, 2.0])];
const ENDERMAN_LIMB_L: [Cube; 1] = [c([56.0, 0.0], [-1.0, -2.0, -1.0], [2.0, 30.0, 2.0]).flip()];
const ENDERMAN_LEG: [Cube; 1] = [c([56.0, 0.0], [-1.0, 0.0, -1.0], [2.0, 30.0, 2.0])];
const ENDERMAN_LEG_L: [Cube; 1] = [c([56.0, 0.0], [-1.0, 0.0, -1.0], [2.0, 30.0, 2.0]).flip()];

static ENDERMAN_PARTS: [MobPart; 7] = [
    part("head", &ZOMBIE_HEAD, [0.0, -14.0, 0.0]).look(),
    part("hat", &ENDERMAN_HAT, [0.0, 0.0, 0.0]).of(BIPED_HEAD),
    part("body", &ENDERMAN_BODY, [0.0, -14.0, 0.0]),
    part("right_arm", &ENDERMAN_LIMB, [-5.0, -12.0, 0.0]).clamped_limb(PI, 0.5, 0.4),
    part("left_arm", &ENDERMAN_LIMB_L, [5.0, -12.0, 0.0]).clamped_limb(0.0, 0.5, 0.4),
    part("right_leg", &ENDERMAN_LEG, [-2.0, -6.0, 0.0]).clamped_limb(0.0, LEG_SWING * 0.5, 0.4),
    part("left_leg", &ENDERMAN_LEG_L, [2.0, -6.0, 0.0]).clamped_limb(PI, LEG_SWING * 0.5, 0.4),
];

const QUAD_LEG_SHORT: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 6.0, 4.0])];
const QUAD_LEG_LONG: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])];

const PIG_HEAD: [Cube; 2] = [
    c([0.0, 0.0], [-4.0, -4.0, -8.0], [8.0, 8.0, 8.0]),
    c([16.0, 16.0], [-2.0, 0.0, -9.0], [4.0, 3.0, 1.0]),
];
const PIG_BODY: [Cube; 1] = [c([28.0, 8.0], [-5.0, -10.0, -7.0], [10.0, 16.0, 8.0])];

static PIG_PARTS: [MobPart; 6] = [
    part("head", &PIG_HEAD, [0.0, 12.0, -6.0]).look(),
    part("body", &PIG_BODY, [0.0, 11.0, 2.0]).rot(HALF_PI, 0.0, 0.0),
    part("leg_back_right", &QUAD_LEG_SHORT, [-3.0, 18.0, 7.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &QUAD_LEG_SHORT, [3.0, 18.0, 7.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &QUAD_LEG_SHORT, [-3.0, 18.0, -5.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &QUAD_LEG_SHORT, [3.0, 18.0, -5.0]).limb(0.0, LEG_SWING),
];

const COW_HEAD: [Cube; 4] = [
    c([0.0, 0.0], [-4.0, -4.0, -6.0], [8.0, 8.0, 6.0]),
    c([22.0, 0.0], [-5.0, -5.0, -4.0], [1.0, 3.0, 1.0]),
    c([22.0, 0.0], [4.0, -5.0, -4.0], [1.0, 3.0, 1.0]),
    c([0.0, 32.0], [-3.0, -1.0, -7.0], [6.0, 3.0, 2.0]),
];
const COW_BODY: [Cube; 2] = [
    c([18.0, 4.0], [-6.0, -10.0, -7.0], [12.0, 18.0, 10.0]),
    c([52.0, 0.0], [-2.0, 2.0, -8.0], [4.0, 6.0, 1.0]),
];

static COW_PARTS: [MobPart; 6] = [
    part("head", &COW_HEAD, [0.0, 4.0, -8.0]).look(),
    part("body", &COW_BODY, [0.0, 5.0, 2.0]).rot(HALF_PI, 0.0, 0.0),
    part("leg_back_right", &QUAD_LEG_LONG, [-4.0, 12.0, 7.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &QUAD_LEG_LONG, [4.0, 12.0, 7.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &QUAD_LEG_LONG, [-4.0, 12.0, -6.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &QUAD_LEG_LONG, [4.0, 12.0, -6.0]).limb(0.0, LEG_SWING),
];

const SHEEP_HEAD: [Cube; 1] = [c([0.0, 0.0], [-3.0, -4.0, -6.0], [6.0, 6.0, 8.0])];
const SHEEP_BODY: [Cube; 1] = [c([28.0, 8.0], [-4.0, -10.0, -7.0], [8.0, 16.0, 6.0])];
const SHEEP_WOOL_HEAD: [Cube; 1] = [c([0.0, 0.0], [-3.0, -4.0, -4.0], [6.0, 6.0, 6.0]).grow(0.6)];
const SHEEP_WOOL_BODY: [Cube; 1] =
    [c([28.0, 8.0], [-4.0, -10.0, -7.0], [8.0, 16.0, 6.0]).grow(1.75)];
const SHEEP_WOOL_LEG: [Cube; 1] = [c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 6.0, 4.0]).grow(0.5)];

static SHEEP_PARTS: [MobPart; 12] = [
    part("head", &SHEEP_HEAD, [0.0, 6.0, -8.0]).look(),
    part("body", &SHEEP_BODY, [0.0, 5.0, 2.0]).rot(HALF_PI, 0.0, 0.0),
    part("leg_back_right", &QUAD_LEG_LONG, [-3.0, 12.0, 7.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &QUAD_LEG_LONG, [3.0, 12.0, 7.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &QUAD_LEG_LONG, [-3.0, 12.0, -5.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &QUAD_LEG_LONG, [3.0, 12.0, -5.0]).limb(0.0, LEG_SWING),
    part("wool_head", &SHEEP_WOOL_HEAD, [0.0, 6.0, -8.0])
        .look()
        .over(),
    part("wool_body", &SHEEP_WOOL_BODY, [0.0, 5.0, 2.0])
        .rot(HALF_PI, 0.0, 0.0)
        .over(),
    part("wool_leg_back_right", &SHEEP_WOOL_LEG, [-3.0, 12.0, 7.0])
        .limb(0.0, LEG_SWING)
        .over(),
    part("wool_leg_back_left", &SHEEP_WOOL_LEG, [3.0, 12.0, 7.0])
        .limb(PI, LEG_SWING)
        .over(),
    part("wool_leg_front_right", &SHEEP_WOOL_LEG, [-3.0, 12.0, -5.0])
        .limb(PI, LEG_SWING)
        .over(),
    part("wool_leg_front_left", &SHEEP_WOOL_LEG, [3.0, 12.0, -5.0])
        .limb(0.0, LEG_SWING)
        .over(),
];

const CHICKEN_HEAD: [Cube; 1] = [c([0.0, 0.0], [-2.0, -6.0, -2.0], [4.0, 6.0, 3.0])];
const CHICKEN_BEAK: [Cube; 1] = [c([14.0, 0.0], [-2.0, -4.0, -4.0], [4.0, 2.0, 2.0])];
const CHICKEN_WATTLE: [Cube; 1] = [c([14.0, 4.0], [-1.0, -2.0, -3.0], [2.0, 2.0, 2.0])];
const CHICKEN_BODY: [Cube; 1] = [c([0.0, 9.0], [-3.0, -4.0, -3.0], [6.0, 8.0, 6.0])];
const CHICKEN_LEG: [Cube; 1] = [c([26.0, 0.0], [-1.0, 0.0, -3.0], [3.0, 5.0, 3.0])];
const CHICKEN_WING_R: [Cube; 1] = [c([24.0, 13.0], [0.0, 0.0, -3.0], [1.0, 4.0, 6.0])];
const CHICKEN_WING_L: [Cube; 1] = [c([24.0, 13.0], [-1.0, 0.0, -3.0], [1.0, 4.0, 6.0])];

static CHICKEN_PARTS: [MobPart; 8] = [
    part("head", &CHICKEN_HEAD, [0.0, 15.0, -4.0]).look(),
    part("beak", &CHICKEN_BEAK, [0.0, 15.0, -4.0]).look(),
    part("wattle", &CHICKEN_WATTLE, [0.0, 15.0, -4.0]).look(),
    part("body", &CHICKEN_BODY, [0.0, 16.0, 0.0]).rot(HALF_PI, 0.0, 0.0),
    part("right_leg", &CHICKEN_LEG, [-2.0, 19.0, 1.0]).limb(0.0, LEG_SWING),
    part("left_leg", &CHICKEN_LEG, [1.0, 19.0, 1.0]).limb(PI, LEG_SWING),
    part("right_wing", &CHICKEN_WING_R, [-4.0, 13.0, 0.0]).anim(PartAnim::Wing { side: 1.0 }),
    part("left_wing", &CHICKEN_WING_L, [4.0, 13.0, 0.0]).anim(PartAnim::Wing { side: -1.0 }),
];

const VILLAGER_HEAD: [Cube; 1] = [c([0.0, 0.0], [-4.0, -10.0, -4.0], [8.0, 10.0, 8.0])];
const VILLAGER_NOSE: [Cube; 1] = [c([24.0, 0.0], [-1.0, -1.0, -6.0], [2.0, 4.0, 2.0])];
const VILLAGER_BODY: [Cube; 2] = [
    c([16.0, 20.0], [-4.0, 0.0, -3.0], [8.0, 12.0, 6.0]),
    c([0.0, 38.0], [-4.0, 0.0, -3.0], [8.0, 18.0, 6.0]).grow(0.5),
];
const VILLAGER_ARMS: [Cube; 3] = [
    c([44.0, 22.0], [-8.0, -2.0, -2.0], [4.0, 8.0, 4.0]),
    c([44.0, 22.0], [4.0, -2.0, -2.0], [4.0, 8.0, 4.0]).flip(),
    c([40.0, 38.0], [-4.0, 2.0, -2.0], [8.0, 4.0, 4.0]),
];
const VILLAGER_LEG_R: [Cube; 1] = [c([0.0, 22.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])];
const VILLAGER_LEG_L: [Cube; 1] = [c([0.0, 22.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).flip()];

static VILLAGER_PARTS: [MobPart; 6] = [
    part("head", &VILLAGER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("nose", &VILLAGER_NOSE, [0.0, -2.0, 0.0]).of(BIPED_HEAD),
    part("body", &VILLAGER_BODY, [0.0, 0.0, 0.0]),
    part("arms", &VILLAGER_ARMS, [0.0, 3.0, -1.0]).rot(-0.75, 0.0, 0.0),
    part("right_leg", &VILLAGER_LEG_R, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING * 0.5),
    part("left_leg", &VILLAGER_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING * 0.5),
];

const WITCH_BRIM: [Cube; 1] = [c([0.0, 64.0], [0.0, 0.0, 0.0], [10.0, 2.0, 10.0])];
const WITCH_HAT_LOW: [Cube; 1] = [c([0.0, 76.0], [0.0, 0.0, 0.0], [7.0, 4.0, 7.0])];
const WITCH_HAT_HIGH: [Cube; 1] = [c([0.0, 87.0], [0.0, 0.0, 0.0], [4.0, 4.0, 4.0])];
const WITCH_HAT_TIP: [Cube; 1] = [c([0.0, 95.0], [0.0, 0.0, 0.0], [1.0, 2.0, 1.0]).grow(0.25)];
const WITCH_MOLE: Cube = c([0.0, 0.0], [0.0, -3.0, -6.5], [1.0, 1.0, 1.0]).grow(0.25);
const WITCH_NOSE: [Cube; 2] = [
    c([24.0, 0.0], [-1.0, -1.0, -6.0], [2.0, 4.0, 2.0]),
    WITCH_MOLE,
];

static WITCH_PARTS: [MobPart; 10] = [
    part("head", &VILLAGER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("nose", &WITCH_NOSE, [0.0, -2.0, 0.0]).of(BIPED_HEAD),
    part("body", &VILLAGER_BODY, [0.0, 0.0, 0.0]),
    part("arms", &VILLAGER_ARMS, [0.0, 3.0, -1.0]).rot(-0.75, 0.0, 0.0),
    part("right_leg", &VILLAGER_LEG_R, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING * 0.5),
    part("left_leg", &VILLAGER_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING * 0.5),
    part("hat_brim", &WITCH_BRIM, [-5.0, -10.03125, -5.0]).of(BIPED_HEAD),
    part("hat_low", &WITCH_HAT_LOW, [1.75, -4.0, 2.0])
        .rot(-0.05235988, 0.0, 0.02617994)
        .of(6),
    part("hat_high", &WITCH_HAT_HIGH, [1.75, -4.0, 2.0])
        .rot(-0.10471976, 0.0, 0.05235988)
        .of(7),
    part("hat_tip", &WITCH_HAT_TIP, [1.75, -2.0, 2.0])
        .rot(-0.20943952, 0.0, 0.10471976)
        .of(8),
];

const WOLF_HEAD: [Cube; 4] = [
    c([0.0, 0.0], [-3.0, -3.0, -3.0], [6.0, 6.0, 4.0]),
    c([16.0, 14.0], [-3.0, -5.0, 0.0], [2.0, 2.0, 1.0]),
    c([16.0, 14.0], [1.0, -5.0, 0.0], [2.0, 2.0, 1.0]),
    c([0.0, 10.0], [-1.5, 0.0, -3.0], [3.0, 3.0, 4.0]),
];
const WOLF_BODY: [Cube; 1] = [c([18.0, 14.0], [-4.0, -2.0, -3.0], [6.0, 9.0, 6.0])];
const WOLF_MANE: [Cube; 1] = [c([21.0, 0.0], [-4.0, -3.0, -3.0], [8.0, 6.0, 7.0])];
const WOLF_LEG: [Cube; 1] = [c([0.0, 18.0], [-1.0, 0.0, -1.0], [2.0, 8.0, 2.0])];
const WOLF_TAIL: [Cube; 1] = [c([9.0, 18.0], [-1.0, 0.0, -1.0], [2.0, 8.0, 2.0])];

static WOLF_PARTS: [MobPart; 8] = [
    part("head", &WOLF_HEAD, [-1.0, 13.5, -7.0]).look(),
    part("body", &WOLF_BODY, [0.0, 14.0, 2.0]).rot(HALF_PI, 0.0, 0.0),
    part("mane", &WOLF_MANE, [-1.0, 14.0, -3.0]).rot(HALF_PI, 0.0, 0.0),
    part("leg_back_right", &WOLF_LEG, [-2.5, 16.0, 7.0]).limb(0.0, LEG_SWING),
    part("leg_back_left", &WOLF_LEG, [0.5, 16.0, 7.0]).limb(PI, LEG_SWING),
    part("leg_front_right", &WOLF_LEG, [-2.5, 16.0, -4.0]).limb(PI, LEG_SWING),
    part("leg_front_left", &WOLF_LEG, [0.5, 16.0, -4.0]).limb(0.0, LEG_SWING),
    part("tail", &WOLF_TAIL, [-1.0, 12.0, 8.0]).anim(PartAnim::Tail),
];

const GOLEM_HEAD: [Cube; 2] = [
    c([0.0, 0.0], [-4.0, -12.0, -5.5], [8.0, 10.0, 8.0]),
    c([24.0, 0.0], [-1.0, -5.0, -7.5], [2.0, 4.0, 2.0]),
];
const GOLEM_BODY: [Cube; 1] = [c([0.0, 40.0], [-9.0, -2.0, -6.0], [18.0, 12.0, 11.0])];
const GOLEM_WAIST: [Cube; 1] = [c([0.0, 70.0], [-4.5, 10.0, -3.0], [9.0, 5.0, 6.0]).grow(0.5)];
const GOLEM_ARM_R: [Cube; 1] = [c([60.0, 21.0], [-13.0, -2.5, -3.0], [4.0, 30.0, 6.0])];
const GOLEM_ARM_L: [Cube; 1] = [c([60.0, 58.0], [9.0, -2.5, -3.0], [4.0, 30.0, 6.0])];
const GOLEM_LEG_L: [Cube; 1] = [c([37.0, 0.0], [-3.5, -3.0, -3.0], [6.0, 16.0, 5.0])];
const GOLEM_LEG_R: [Cube; 1] = [c([60.0, 0.0], [-3.5, -3.0, -3.0], [6.0, 16.0, 5.0]).flip()];

static GOLEM_PARTS: [MobPart; 7] = [
    part("head", &GOLEM_HEAD, [0.0, -7.0, -2.0]).look(),
    part("body", &GOLEM_BODY, [0.0, -7.0, 0.0]),
    part("waist", &GOLEM_WAIST, [0.0, -7.0, 0.0]),
    part("right_arm", &GOLEM_ARM_R, [0.0, -7.0, 0.0]).anim(PartAnim::GolemArm { side: 1.0 }),
    part("left_arm", &GOLEM_ARM_L, [0.0, -7.0, 0.0]).anim(PartAnim::GolemArm { side: -1.0 }),
    part("left_leg", &GOLEM_LEG_L, [-4.0, 11.0, 0.0]).anim(PartAnim::GolemLeg { side: -1.0 }),
    part("right_leg", &GOLEM_LEG_R, [5.0, 11.0, 0.0]).anim(PartAnim::GolemLeg { side: 1.0 }),
];

const PLAYER_HEAD: [Cube; 2] = [
    c([0.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0]),
    c([32.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0]).grow(0.5),
];
const PLAYER_BODY: [Cube; 2] = [
    c([16.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]),
    c([16.0, 32.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_ARM_R: [Cube; 2] = [
    c([40.0, 16.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0]),
    c([40.0, 32.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_ARM_L: [Cube; 2] = [
    c([32.0, 48.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]),
    c([48.0, 48.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_LEG_R: [Cube; 2] = [
    c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]),
    c([0.0, 32.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_LEG_L: [Cube; 2] = [
    c([16.0, 48.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]),
    c([0.0, 48.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).grow(0.25),
];

static PLAYER_PARTS: [MobPart; 9] = [
    part("head", &PLAYER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &PLAYER_BODY, [0.0, 0.0, 0.0]),
    part("right_arm", &PLAYER_ARM_R, [-5.0, 2.0, 0.0]).arm(PI),
    part("left_arm", &PLAYER_ARM_L, [5.0, 2.0, 0.0]).arm(0.0),
    part("right_leg", &PLAYER_LEG_R, [-1.9, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &PLAYER_LEG_L, [1.9, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("cloak", &CAPE_CUBE, [0.0, 0.0, 2.0])
        .of(1)
        .rot(0.0, PI, 0.0)
        .anim(PartAnim::Accessory { bit: 0, side: 0.0 }),
    part("left_wing", &WING_L, [5.0, 0.0, 2.0]).anim(PartAnim::Accessory { bit: 1, side: 1.0 }),
    part("right_wing", &WING_R, [-5.0, 0.0, 2.0]).anim(PartAnim::Accessory { bit: 1, side: -1.0 }),
];

// Cape and elytra (a 64x32 texture each, addressed in its own texels): hung on the body, drawn
// only when `MobPose::accessories` asks for them. Rest angles are fitted to real frames.
const CAPE_REST: f32 = 0.1;
// The wings hang from the model's root, not from the body: these are their own offsets and turns,
// read from the real client's elytra model (model recorder, oracle run 51050258324).
const WING_SNEAK_DROP: f32 = 3.0;
/// How far forward a player holds a spear's arm: 43 to 47 degrees in real frames (oracle run
/// 51038635567, `hold_side`), where any other item's arm is at 18.
const SPEAR_ARM: f32 = FRAC_PI_4;
const WING_REST_X: f32 = 0.2618;
const WING_REST_Z: f32 = 0.2618;
/// What a glider in level flight tends to: 20 degrees back and straight out.
const WING_GLIDE_X: f32 = FRAC_PI_9;
const WING_GLIDE_Z: f32 = HALF_PI;
const WING_SNEAK_X: f32 = 0.6981;
const WING_SNEAK_Y: f32 = 0.0873;
const WING_SNEAK_Z: f32 = FRAC_PI_4;
const CAPE_CUBE: [Cube; 1] = [c([0.0, 0.0], [-5.0, 0.0, -1.0], [10.0, 16.0, 1.0])];
// The art's long slope lies on each wing's outer side (real frames, run 50960564122), so it is the
// right wing that takes the mirrored copy.
const WING_L: [Cube; 1] = [c([22.0, 0.0], [-10.0, 0.0, 0.0], [10.0, 20.0, 2.0]).grow(1.0)];
const WING_R: [Cube; 1] = [c([22.0, 0.0], [0.0, 0.0, 0.0], [10.0, 20.0, 2.0])
    .grow(1.0)
    .flip()];

/// The elytra's own texture cell holds the picture only; the wings are parts of the players.
static ELYTRA_PARTS: [MobPart; 0] = [];

// The slim player: arms three pixels wide, same texture cells as the wide model.
const PLAYER_SLIM_ARM_R: [Cube; 2] = [
    c([40.0, 16.0], [-2.0, -2.0, -2.0], [3.0, 12.0, 4.0]),
    c([40.0, 32.0], [-2.0, -2.0, -2.0], [3.0, 12.0, 4.0]).grow(0.25),
];
const PLAYER_SLIM_ARM_L: [Cube; 2] = [
    c([32.0, 48.0], [-1.0, -2.0, -2.0], [3.0, 12.0, 4.0]),
    c([48.0, 48.0], [-1.0, -2.0, -2.0], [3.0, 12.0, 4.0]).grow(0.25),
];

static PLAYER_SLIM_PARTS: [MobPart; 9] = [
    part("head", &PLAYER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &PLAYER_BODY, [0.0, 0.0, 0.0]),
    part("right_arm", &PLAYER_SLIM_ARM_R, [-5.0, 2.0, 0.0]).arm(PI),
    part("left_arm", &PLAYER_SLIM_ARM_L, [5.0, 2.0, 0.0]).arm(0.0),
    part("right_leg", &PLAYER_LEG_R, [-1.9, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &PLAYER_LEG_L, [1.9, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("cloak", &CAPE_CUBE, [0.0, 0.0, 2.0])
        .of(1)
        .rot(0.0, PI, 0.0)
        .anim(PartAnim::Accessory { bit: 0, side: 0.0 }),
    part("left_wing", &WING_L, [5.0, 0.0, 2.0]).anim(PartAnim::Accessory { bit: 1, side: 1.0 }),
    part("right_wing", &WING_R, [-5.0, 0.0, 2.0]).anim(PartAnim::Accessory { bit: 1, side: -1.0 }),
];

const SLIME_CUBE: [Cube; 1] = [c([0.0, 16.0], [-3.0, 17.0, -3.0], [6.0, 6.0, 6.0])];
const SLIME_EYE_R: [Cube; 1] = [c([32.0, 0.0], [-3.25, 18.0, -3.5], [2.0, 2.0, 2.0])];
const SLIME_EYE_L: [Cube; 1] = [c([32.0, 4.0], [1.25, 18.0, -3.5], [2.0, 2.0, 2.0])];
const SLIME_MOUTH: [Cube; 1] = [c([32.0, 8.0], [0.0, 21.0, -3.5], [1.0, 1.0, 1.0])];
const SLIME_OUTER: [Cube; 1] = [c([0.0, 0.0], [-4.0, 16.0, -4.0], [8.0, 8.0, 8.0])];

static SLIME_PARTS: [MobPart; 5] = [
    part("cube", &SLIME_CUBE, [0.0, 0.0, 0.0]),
    part("right_eye", &SLIME_EYE_R, [0.0, 0.0, 0.0]),
    part("left_eye", &SLIME_EYE_L, [0.0, 0.0, 0.0]),
    part("mouth", &SLIME_MOUTH, [0.0, 0.0, 0.0]),
    part("outer", &SLIME_OUTER, [0.0, 0.0, 0.0]).translucent(),
];

const STAND_HEAD: [Cube; 1] = [c([0.0, 0.0], [-1.0, -7.0, -1.0], [2.0, 7.0, 2.0])];
const STAND_BODY: [Cube; 1] = [c([0.0, 26.0], [-6.0, 0.0, -1.5], [12.0, 3.0, 3.0])];
const STAND_ARM_R: [Cube; 1] = [c([24.0, 0.0], [-2.0, -2.0, -1.0], [2.0, 12.0, 2.0])];
const STAND_ARM_L: [Cube; 1] = [c([32.0, 16.0], [0.0, -2.0, -1.0], [2.0, 12.0, 2.0]).flip()];
const STAND_LEG_R: [Cube; 1] = [c([8.0, 0.0], [-1.0, 0.0, -1.0], [2.0, 11.0, 2.0])];
const STAND_LEG_L: [Cube; 1] = [c([40.0, 16.0], [-1.0, 0.0, -1.0], [2.0, 11.0, 2.0]).flip()];
const STAND_STICK_R: [Cube; 1] = [c([16.0, 0.0], [-3.0, 3.0, -1.0], [2.0, 7.0, 2.0])];
const STAND_STICK_L: [Cube; 1] = [c([48.0, 16.0], [1.0, 3.0, -1.0], [2.0, 7.0, 2.0])];
const STAND_WAIST: [Cube; 1] = [c([0.0, 48.0], [-4.0, 10.0, -1.0], [8.0, 2.0, 2.0])];
const STAND_BASE: [Cube; 1] = [c([0.0, 32.0], [-6.0, 11.0, -6.0], [12.0, 1.0, 12.0])];

static ARMOR_STAND_PARTS: [MobPart; 10] = [
    part("head", &STAND_HEAD, [0.0, 1.0, 0.0]).anim(PartAnim::Stand { slot: 0 }),
    part("body", &STAND_BODY, [0.0, 0.0, 0.0]).anim(PartAnim::Stand { slot: 1 }),
    part("right_arm", &STAND_ARM_R, [-5.0, 2.0, 0.0]).anim(PartAnim::Stand { slot: 3 }),
    part("left_arm", &STAND_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::Stand { slot: 2 }),
    part("right_leg", &STAND_LEG_R, [-1.9, 12.0, 0.0]).anim(PartAnim::Stand { slot: 5 }),
    part("left_leg", &STAND_LEG_L, [1.9, 12.0, 0.0]).anim(PartAnim::Stand { slot: 4 }),
    part("right_body_stick", &STAND_STICK_R, [0.0, 0.0, 0.0]).anim(PartAnim::Stand { slot: 1 }),
    part("left_body_stick", &STAND_STICK_L, [0.0, 0.0, 0.0]).anim(PartAnim::Stand { slot: 1 }),
    part("shoulder_stick", &STAND_WAIST, [0.0, 0.0, 0.0]).anim(PartAnim::Stand { slot: 1 }),
    part("base_plate", &STAND_BASE, [0.0, 12.0, 0.0]),
];

pub const DEFAULT_STAND_POSES: [[f32; 3]; 6] = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
    [-10.0, 0.0, -10.0],
    [-15.0, 0.0, 10.0],
    [-1.0, 0.0, -1.0],
    [1.0, 0.0, 1.0],
];

pub const MOB_MODELS: [MobModel; 51] = [
    model(
        "minecraft:zombie",
        "assets/minecraft/textures/entity/zombie/zombie.png",
        [64, 64],
        1.0,
        &ZOMBIE_PARTS,
    )
    .with_baby(Baby::Biped),
    model(
        "minecraft:skeleton",
        "assets/minecraft/textures/entity/skeleton/skeleton.png",
        [64, 32],
        1.0,
        &SKELETON_PARTS,
    ),
    model(
        "minecraft:creeper",
        "assets/minecraft/textures/entity/creeper/creeper.png",
        [64, 32],
        1.0,
        &CREEPER_PARTS,
    ),
    model(
        "minecraft:spider",
        "assets/minecraft/textures/entity/spider/spider.png",
        [64, 32],
        1.0,
        &SPIDER_PARTS,
    )
    .with_eyes("assets/minecraft/textures/entity/spider_eyes.png"),
    model(
        "minecraft:cave_spider",
        "assets/minecraft/textures/entity/spider/cave_spider.png",
        [64, 32],
        0.7,
        &SPIDER_PARTS,
    )
    .with_eyes("assets/minecraft/textures/entity/spider_eyes.png"),
    model(
        "minecraft:enderman",
        "assets/minecraft/textures/entity/enderman/enderman.png",
        [64, 32],
        1.0,
        &ENDERMAN_PARTS,
    )
    .with_eyes("assets/minecraft/textures/entity/enderman/enderman_eyes.png"),
    model(
        "minecraft:witch",
        "assets/minecraft/textures/entity/witch.png",
        [64, 128],
        0.9375,
        &WITCH_PARTS,
    ),
    model(
        "minecraft:pig",
        "assets/minecraft/textures/entity/pig/temperate_pig.png",
        [64, 64],
        1.0,
        &PIG_PARTS,
    )
    .with_baby(Baby::Quad),
    model(
        "minecraft:cow",
        "assets/minecraft/textures/entity/cow/temperate_cow.png",
        [64, 64],
        1.0,
        &COW_PARTS,
    )
    .with_baby(Baby::Quad),
    MobModel {
        name: "minecraft:sheep",
        texture: "assets/minecraft/textures/entity/sheep/sheep.png",
        tex_size: [64, 32],
        overlay_texture: Some("assets/minecraft/textures/entity/sheep/sheep_wool.png"),
        eyes_texture: None,
        glow: &[],
        scale: 1.0,
        baby: Baby::Quad,
        parts: &SHEEP_PARTS,
    },
    model(
        "minecraft:chicken",
        "assets/minecraft/textures/entity/chicken/temperate_chicken.png",
        [64, 32],
        1.0,
        &CHICKEN_PARTS,
    )
    .with_baby(Baby::Chicken),
    model(
        "minecraft:wolf",
        "assets/minecraft/textures/entity/wolf/wolf.png",
        [64, 32],
        1.0,
        &WOLF_PARTS,
    )
    .with_baby(Baby::Quad),
    model(
        "minecraft:villager",
        "assets/minecraft/textures/entity/villager/villager.png",
        [64, 64],
        0.9375,
        &VILLAGER_PARTS,
    )
    .with_baby(Baby::Whole),
    model(
        "minecraft:iron_golem",
        "assets/minecraft/textures/entity/iron_golem/iron_golem.png",
        [128, 128],
        1.0,
        &GOLEM_PARTS,
    ),
    model(
        "minecraft:husk",
        "assets/minecraft/textures/entity/zombie/husk.png",
        [64, 64],
        1.0625,
        &ZOMBIE_PARTS,
    )
    .with_baby(Baby::Biped),
    model(
        "minecraft:wither_skeleton",
        "assets/minecraft/textures/entity/skeleton/wither_skeleton.png",
        [64, 32],
        1.2,
        &WITHER_PARTS,
    ),
    model(
        "minecraft:stray",
        "assets/minecraft/textures/entity/skeleton/stray.png",
        [64, 32],
        1.0,
        &STRAY_PARTS,
    )
    .with_overlay("assets/minecraft/textures/entity/skeleton/stray_overlay.png"),
    model(
        "minecraft:drowned",
        "assets/minecraft/textures/entity/zombie/drowned.png",
        [64, 64],
        1.0,
        &DROWNED_PARTS,
    )
    .with_baby(Baby::Biped)
    .with_overlay("assets/minecraft/textures/entity/zombie/drowned_outer_layer.png"),
    model(
        "minecraft:slime",
        "assets/minecraft/textures/entity/slime/slime.png",
        [64, 32],
        1.0,
        &SLIME_PARTS,
    ),
    model(
        "minecraft:armor_stand",
        "assets/minecraft/textures/entity/armorstand/wood.png",
        [64, 64],
        1.0,
        &ARMOR_STAND_PARTS,
    ),
    model(
        "minecraft:mannequin",
        "assets/minecraft/textures/entity/player/slim/alex.png",
        [64, 64],
        0.9375,
        &PLAYER_PARTS,
    ),
    model(
        "minecraft:player",
        "assets/minecraft/textures/entity/player/wide/steve.png",
        [64, 64],
        0.9375,
        &PLAYER_PARTS,
    ),
    model(
        "minecraft:elytra",
        "assets/minecraft/textures/entity/equipment/wings/elytra.png",
        [64, 32],
        1.0,
        &ELYTRA_PARTS,
    ),
    model(
        "minecraft:player_slim",
        "assets/minecraft/textures/entity/player/slim/alex.png",
        [64, 64],
        0.9375,
        &PLAYER_SLIM_PARTS,
    ),
    model(
        "minecraft:zombified_piglin",
        "assets/minecraft/textures/entity/piglin/zombified_piglin.png",
        [64, 64],
        1.0,
        &ZOMBIFIED_PIGLIN_PARTS,
    )
    .with_baby(Baby::Biped),
    model(
        "minecraft:piglin",
        "assets/minecraft/textures/entity/piglin/piglin.png",
        [64, 64],
        1.0,
        &PIGLIN_PARTS,
    ),
    model(
        "minecraft:piglin_brute",
        "assets/minecraft/textures/entity/piglin/piglin_brute.png",
        [64, 64],
        1.0,
        &PIGLIN_PARTS,
    ),
    model(
        "minecraft:zombie_villager",
        "assets/minecraft/textures/entity/zombie_villager/zombie_villager.png",
        [64, 64],
        0.9375,
        &ZOMBIE_VILLAGER_PARTS,
    )
    .with_baby(Baby::Biped)
    .with_overlay("assets/minecraft/textures/entity/zombie_villager/type/plains.png"),
    model(
        "minecraft:pillager",
        "assets/minecraft/textures/entity/illager/pillager.png",
        [64, 64],
        0.9375,
        &PILLAGER_PARTS,
    ),
    model(
        "minecraft:vindicator",
        "assets/minecraft/textures/entity/illager/vindicator.png",
        [64, 64],
        0.9375,
        &VILLAGER_PARTS,
    ),
    model(
        "minecraft:evoker",
        "assets/minecraft/textures/entity/illager/evoker.png",
        [64, 64],
        0.9375,
        &VILLAGER_PARTS,
    ),
    model(
        "minecraft:illusioner",
        "assets/minecraft/textures/entity/illager/illusioner.png",
        [64, 64],
        0.9375,
        &ILLUSIONER_PARTS,
    ),
    model(
        "minecraft:hoglin",
        "assets/minecraft/textures/entity/hoglin/hoglin.png",
        [128, 64],
        1.0,
        &HOGLIN_PARTS,
    ),
    model(
        "minecraft:zoglin",
        "assets/minecraft/textures/entity/hoglin/zoglin.png",
        [128, 64],
        1.0,
        &HOGLIN_PARTS,
    ),
    model(
        "minecraft:silverfish",
        "assets/minecraft/textures/entity/silverfish.png",
        [64, 32],
        1.0,
        &SILVERFISH_PARTS,
    ),
    model(
        "minecraft:endermite",
        "assets/minecraft/textures/entity/endermite.png",
        [64, 32],
        1.0,
        &ENDERMITE_PARTS,
    ),
    model(
        "minecraft:phantom",
        "assets/minecraft/textures/entity/phantom.png",
        [64, 64],
        1.0,
        &PHANTOM_PARTS,
    )
    .with_eyes("assets/minecraft/textures/entity/phantom_eyes.png"),
    model(
        "minecraft:blaze",
        "assets/minecraft/textures/entity/blaze.png",
        [64, 32],
        1.0,
        &BLAZE_PARTS,
    ),
    model(
        "minecraft:ghast",
        "assets/minecraft/textures/entity/ghast/ghast.png",
        [64, 32],
        4.5,
        &GHAST_PARTS,
    ),
    model(
        "minecraft:guardian",
        "assets/minecraft/textures/entity/guardian.png",
        [64, 64],
        1.2,
        &GUARDIAN_PARTS,
    ),
    model(
        "minecraft:elder_guardian",
        "assets/minecraft/textures/entity/guardian_elder.png",
        [64, 64],
        2.7,
        &GUARDIAN_PARTS,
    ),
    model(
        "minecraft:shulker",
        "assets/minecraft/textures/entity/shulker/shulker.png",
        [64, 64],
        1.0,
        &SHULKER_PARTS,
    ),
    model(
        "minecraft:vex",
        "assets/minecraft/textures/entity/illager/vex.png",
        [32, 32],
        1.0,
        &VEX_PARTS,
    ),
    model(
        "minecraft:bogged",
        "assets/minecraft/textures/entity/skeleton/bogged.png",
        [64, 32],
        1.0,
        &BOGGED_PARTS,
    )
    .with_overlay("assets/minecraft/textures/entity/skeleton/bogged_overlay.png"),
    model(
        "minecraft:parched",
        "assets/minecraft/textures/entity/skeleton/parched.png",
        [64, 64],
        1.0,
        &PARCHED_PARTS,
    ),
    model(
        "minecraft:magma_cube",
        "assets/minecraft/textures/entity/slime/magmacube.png",
        [64, 64],
        1.0,
        &MAGMA_PARTS,
    ),
    model(
        "minecraft:ravager",
        "assets/minecraft/textures/entity/illager/ravager.png",
        [128, 128],
        1.0,
        &RAVAGER_PARTS,
    ),
    model(
        "minecraft:wither",
        "assets/minecraft/textures/entity/wither/wither.png",
        [64, 64],
        2.0,
        &WITHER_BOSS_PARTS,
    ),
    model(
        "minecraft:warden",
        "assets/minecraft/textures/entity/warden/warden.png",
        [128, 128],
        1.0,
        &WARDEN_PARTS,
    )
    .with_glow(&WARDEN_GLOW),
    model(
        "minecraft:breeze",
        "assets/minecraft/textures/entity/breeze/breeze.png",
        [32, 32],
        1.0,
        &BREEZE_PARTS,
    )
    .with_eyes("assets/minecraft/textures/entity/breeze/breeze_eyes.png")
    .with_overlay("assets/minecraft/textures/entity/breeze/breeze_wind.png"),
    model(
        "minecraft:creaking",
        "assets/minecraft/textures/entity/creaking/creaking.png",
        [64, 64],
        1.0,
        &CREAKING_PARTS,
    )
    .with_eyes("assets/minecraft/textures/entity/creaking/creaking_eyes.png"),
    // ---- hostile table end ----
];

pub(crate) fn push_cube(
    out: &mut Vec<MobQuad>,
    m: Mat4,
    cube: &Cube,
    [u_inv, v_inv]: [f32; 2],
    name: &'static str,
    overlay: bool,
    translucent: bool,
) {
    if cube.size == [0.0; 3] {
        return;
    }
    for face in box_faces(&cube_box(cube)) {
        let corners = face
            .corners
            .map(|corner| m.transform_point3(corner * PIXEL));
        let [u0, mut v0, u1, mut v1] = face.uv;
        // A box's underside runs the same way up as its top: the cow's net has a pink row in
        // the underside's square next to the udder, and the real client shows it there
        // (`1.21.11-shots-crystal/53_cow_top`).
        if face.normal == Vec3::Y {
            std::mem::swap(&mut v0, &mut v1);
        }
        out.push(MobQuad {
            corners,
            uvs: [
                [u0 * u_inv, v0 * v_inv],
                [u1 * u_inv, v0 * v_inv],
                [u1 * u_inv, v1 * v_inv],
                [u0 * u_inv, v1 * v_inv],
            ],
            normal: m.transform_vector3(face.normal).normalize_or_zero(),
            part: name,
            overlay,
            translucent,
        });
    }
}

/// The four armour slots of Set Equipment, in slot order 2 to 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmourPiece {
    Feet,
    Legs,
    Chest,
    Head,
}

impl ArmourPiece {
    pub const ALL: [Self; 4] = [Self::Feet, Self::Legs, Self::Chest, Self::Head];

    /// Leggings use the second texture (`humanoid_leggings`), the rest the first.
    pub const fn leggings_layer(self) -> bool {
        matches!(self, Self::Legs)
    }
}

/// Size of the armour textures (`textures/entity/equipment/humanoid*/`).
pub const ARMOUR_TEX_SIZE: [u32; 2] = [64, 32];
/// Inflation of helmet, chestplate and boots, and of leggings (same numbers
/// as the 1.8.9 armour in `player_model`, which match the real client).
const ARMOUR_OUTER: f32 = 1.0;
const ARMOUR_LEGGINGS: f32 = 0.5;

static HELMET_CUBES: [(&str, Cube); 1] = [(
    "head",
    c([0.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0]).grow(ARMOUR_OUTER),
)];
static CHEST_CUBES: [(&str, Cube); 3] = [
    (
        "body",
        c([16.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]).grow(ARMOUR_OUTER),
    ),
    (
        "right_arm",
        c([40.0, 16.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0]).grow(ARMOUR_OUTER),
    ),
    (
        "left_arm",
        c([40.0, 16.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0])
            .grow(ARMOUR_OUTER)
            .flip(),
    ),
];
static LEGS_CUBES: [(&str, Cube); 3] = [
    (
        "body",
        c([16.0, 16.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]).grow(ARMOUR_LEGGINGS),
    ),
    (
        "right_leg",
        c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).grow(ARMOUR_LEGGINGS),
    ),
    (
        "left_leg",
        c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])
            .grow(ARMOUR_LEGGINGS)
            .flip(),
    ),
];
static FEET_CUBES: [(&str, Cube); 2] = [
    (
        "right_leg",
        c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0]).grow(ARMOUR_OUTER),
    ),
    (
        "left_leg",
        c([0.0, 16.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])
            .grow(ARMOUR_OUTER)
            .flip(),
    ),
];

fn armour_cubes(piece: ArmourPiece) -> &'static [(&'static str, Cube)] {
    match piece {
        ArmourPiece::Feet => &FEET_CUBES,
        ArmourPiece::Legs => &LEGS_CUBES,
        ArmourPiece::Chest => &CHEST_CUBES,
        ArmourPiece::Head => &HELMET_CUBES,
    }
}

pub fn mob_model(name: &str) -> Option<&'static MobModel> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    MOB_MODELS
        .iter()
        .find(|m| m.name.strip_prefix("minecraft:") == Some(short))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobPose {
    pub position: Vec3,
    pub body_yaw: f32,
    pub head_yaw: f32,
    pub head_pitch: f32,
    pub limb_swing: f32,
    pub limb_amount: f32,
    pub age: f32,
    pub swing: f32,
    /// The swing uses the off hand (Animate action 3): the left arm swings and the body twists
    /// the other way.
    pub swing_off_hand: bool,
    pub on_ground: bool,
    /// An item in the right and left hand: the arm is raised a little
    /// (vanilla `ArmPose.ITEM`).
    pub holding: [bool; 2],
    /// The item in the right or left hand is a spear: a player holds that arm further out.
    pub spear: [bool; 2],
    /// A player's arm that holds a spyglass to the eye: right, left.
    pub spyglass: [bool; 2],
    /// The mob is attacking someone: zombies lift their arms higher, skeletons raise them or
    /// aim the bow.
    pub aggressive: bool,
    /// The item in the right hand is a bow.
    pub bow: bool,
    /// The yaw of the bed a sleeper lies in: the body is on its back, head towards it.
    pub lying: Option<f32>,
    /// A player crouching: the body leans, the arms and legs follow.
    pub sneaking: bool,
    /// A rider on a mount: the legs are bent forward and spread, the arms follow a little.
    pub riding: bool,
    /// The swim lean, 0 (upright) to 1, and whether the pose is swimming now (the body is
    /// also shifted while it is) and whether the player is in water (it then leans along the
    /// look direction instead of lying flat).
    pub swim: f32,
    pub swimming: bool,
    pub swim_in_water: bool,
    pub baby: bool,
    pub scale: f32,
    pub show_arms: bool,
    pub show_base_plate: bool,
    pub stand_poses: Option<[[f32; 3]; 6]>,
    /// An entity named Dinnerbone or Grumm is drawn upside down: this is its box height plus
    /// 0.1 (the body is turned half way round about the Z axis, then lifted by it). 0 is upright.
    pub upside_down: f32,
    /// Bit 0: a cape hangs on the back; bit 1: an elytra is worn (folded wings).
    pub accessories: u8,
    /// How far the cape swings back and to the side beyond its rest, in radians.
    pub cape: [f32; 2],
    /// Flying with an elytra: the body lies along the look direction.
    pub gliding: bool,
    /// How far a glider has leant over, 0 to 1.
    pub glide_lean: f32,
    /// A glider's roll about its own axis, radians.
    pub glide_roll: f32,
    /// How far the elytra wings are spread, 0 to 1.
    pub wing_spread: f32,
}

impl Default for MobPose {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            body_yaw: 0.0,
            head_yaw: 0.0,
            head_pitch: 0.0,
            limb_swing: 0.0,
            limb_amount: 0.0,
            aggressive: false,
            bow: false,
            lying: None,
            age: 0.0,
            swing: 0.0,
            swing_off_hand: false,
            on_ground: false,
            holding: [false; 2],
            spear: [false; 2],
            spyglass: [false; 2],
            sneaking: false,
            riding: false,
            swim: 0.0,
            swimming: false,
            swim_in_water: false,
            baby: false,
            scale: 1.0,
            show_arms: false,
            show_base_plate: true,
            stand_poses: None,
            upside_down: 0.0,
            accessories: 0,
            cape: [0.0; 2],
            gliding: false,
            glide_lean: 0.0,
            glide_roll: 0.0,
            wing_spread: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MobQuad {
    pub corners: [Vec3; 4],
    pub uvs: [[f32; 2]; 4],
    pub normal: Vec3,
    pub part: &'static str,
    pub overlay: bool,
    pub translucent: bool,
}

/// Shot harness: pins the vex wing angle (radians from the body) so frames can be matched
/// against real ones; NaN (the default) leaves the flap on.
pub static VEX_WING_YAW_PIN: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x7fc0_0000);
pub static VEX_WING_PIN: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x7fc0_0000);
/// Vex wing flap, measured on 24 real frames one tick apart: period 7.85 ticks.
const VEX_WING_RATE: f32 = 0.8;
const VEX_WING_BASE: f32 = 0.7;
const VEX_WING_SWING: f32 = 0.35;
const VEX_WING_PHASE: f32 = 0.6;
/// How far the wing plane is turned from the body (fitted at 1.2 against 1.57 and 0.9).
const VEX_WING_YAW: f32 = 1.2;

/// Guardian tail wag: 2.0 rad per tick fitted to the tail's centroid in 24 real frames one tick
/// apart (explains 65 % of its variance).
const GUARDIAN_TAIL_RATE: f32 = 2.0;
const GUARDIAN_TAIL_PHASE: f32 = 0.0;

fn triangle(p: f32, q: f32) -> f32 {
    ((p % q - q * 0.5).abs() - q * 0.25) / (q * 0.25)
}

/// A rider's thigh pitch and spread, and the arm pitch added, fitted against the real frames of
/// `1.21.11-shots-passive2/p2_rider*`.
const RIDING_LEG: (f32, f32) = (-1.4137, 0.3142);
const RIDING_ARM: f32 = -0.343;
/// The arm of an attacking piglin that holds a melee weapon (`1.21.11-model-pose`).
const PIGLIN_WEAPON_ARM: f32 = -1.8;

/// A player's legs are turned and rolled out by this much at all times (`1.21.11-model-pose`).
const LEG_TURN: f32 = 0.005;

fn animate(joints: &mut [Joint], parts: &[MobPart], pose: &MobPose) {
    let stride = pose.limb_swing * LIMB_FREQUENCY;
    let amount = pose.limb_amount;
    let flap = if pose.on_ground {
        0.0
    } else {
        (pose.age * 0.9).sin() + 1.0
    };
    let f = (pose.swing * PI).sin();
    let f1 = ((1.0 - (1.0 - pose.swing) * (1.0 - pose.swing)) * PI).sin();
    let sway = (pose.age * 0.09).cos() * 0.05 + 0.05;
    let bob = (pose.age * 0.067).sin() * 0.05;
    // Measured on the real client (`1.21.11-shots-swing`, run 50550152530): held-out zombie arms
    // drop during a swing, about 45 degrees one tick in and 60 at the middle.
    // The arm angles by state are read off the recorded models (`1.21.11-model-pose`, `swing_mobs`
    // and `undead_arms`).
    let strike = f * 1.2 - f1 * 0.4;
    let raise = -PI / if pose.aggressive { 1.5 } else { 2.25 } + strike;
    let golem_t = triangle(pose.limb_swing, 13.0);
    const SPIDER_Z: [f32; 8] = [
        -PI / 4.0,
        PI / 4.0,
        -PI / 4.0 * 0.74,
        PI / 4.0 * 0.74,
        -PI / 4.0 * 0.74,
        PI / 4.0 * 0.74,
        -PI / 4.0,
        PI / 4.0,
    ];
    const SPIDER_Y: [f32; 8] = [
        FRAC_PI_8 * 2.0,
        -FRAC_PI_8 * 2.0,
        FRAC_PI_8,
        -FRAC_PI_8,
        -FRAC_PI_8,
        FRAC_PI_8,
        -FRAC_PI_8 * 2.0,
        FRAC_PI_8 * 2.0,
    ];
    let spider_d = [
        -((stride * 2.0).cos() * 0.4) * amount,
        -((stride * 2.0 + PI).cos() * 0.4) * amount,
        -((stride * 2.0 + PI / 2.0).cos() * 0.4) * amount,
        -((stride * 2.0 + PI * 1.5).cos() * 0.4) * amount,
    ];
    let spider_l = [
        (stride.sin() * 0.4).abs() * amount,
        ((stride + PI).sin() * 0.4).abs() * amount,
        ((stride + PI / 2.0).sin() * 0.4).abs() * amount,
        ((stride + PI * 1.5).sin() * 0.4).abs() * amount,
    ];
    let swim_amount = pose.swim.clamp(0.0, 1.0);
    // Only the player models carry a cape and folded wings.
    let player = parts
        .iter()
        .any(|p| matches!(p.anim, PartAnim::Accessory { .. }));
    let undead = parts.iter().any(|p| {
        matches!(
            p.anim,
            PartAnim::RaisedArm { .. } | PartAnim::SkeletonArm { .. }
        )
    });
    let piglin = ["left_ear", "right_arm"]
        .iter()
        .all(|name| parts.iter().any(|p| p.name == *name));
    for (i, part) in parts.iter().enumerate() {
        let a = &mut joints[i].angles;
        match part.anim {
            PartAnim::Static => {}
            PartAnim::Look => {
                a.y = pose.head_yaw.to_radians();
                a.x = pose.head_pitch.to_radians();
            }
            PartAnim::Limb { phase, gain, clamp } => {
                a.x = (stride + phase).cos() * gain * amount;
                if clamp > 0.0 {
                    a.x = a.x.clamp(-clamp, clamp);
                }
            }
            PartAnim::Arm { phase } => {
                a.x = (stride + phase).cos() * amount;
                let side = match part.name {
                    "right_arm" => Some(0),
                    "left_arm" => Some(1),
                    _ => None,
                };
                if let Some(side) = side.filter(|&side| pose.holding[side]) {
                    let raise = if player && pose.spear[side] {
                        SPEAR_ARM
                    } else {
                        PI / 10.0
                    };
                    a.x = a.x * 0.5 - raise;
                }
                if (player || piglin)
                    && let Some(side) = side
                {
                    let mirror = if side == 0 { 1.0 } else { -1.0 };
                    a.x += mirror * bob;
                    a.z += mirror * sway;
                    // A piglin that attacks lifts the arm with its weapon.
                    if piglin && pose.aggressive && side == 0 && pose.holding[0] {
                        a.x = PIGLIN_WEAPON_ARM;
                    }
                }
            }
            PartAnim::RaisedArm { side } => {
                if side > 0.0 {
                    *a = Vec3::new(raise + bob, -(0.1 - f * 0.6), sway);
                } else {
                    *a = Vec3::new(raise - bob, 0.1 - f * 0.6, -sway);
                }
            }
            PartAnim::SkeletonArm { side } => {
                if pose.aggressive && pose.bow {
                    let off = if side > 0.0 { -0.1 } else { 0.5 };
                    a.x = pose.head_pitch.to_radians() - FRAC_PI_2;
                    a.y = pose.head_yaw.to_radians() + off;
                } else if pose.aggressive {
                    a.x = -FRAC_PI_2 - strike;
                    a.y = -side * (0.1 - f * 0.6);
                } else {
                    // A skeleton's held item does not lift its arm.
                    let phase = if side > 0.0 { PI } else { 0.0 };
                    a.x = (stride + phase).cos() * amount;
                }
                a.x += side * bob;
                a.z = side * sway;
            }
            PartAnim::CrossbowArm { side } => {
                let phase = if side > 0.0 { PI } else { 0.0 };
                if pose.holding[0] || pose.holding[1] {
                    *a = Vec3::new(-1.45, -side * 0.3, 0.0);
                } else {
                    a.x = (stride + phase).cos() * amount;
                }
            }
            PartAnim::SpiderLeg { index } => {
                let i = usize::from(index.min(7));
                let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
                a.z = SPIDER_Z[i] + sign * spider_l[i / 2];
                a.y = SPIDER_Y[i] + sign * spider_d[i / 2];
            }
            PartAnim::VexWing { side } => {
                let pin = f32::from_bits(VEX_WING_PIN.load(std::sync::atomic::Ordering::Relaxed));
                let angle = if pin.is_nan() {
                    VEX_WING_BASE
                        + VEX_WING_SWING * (pose.age * VEX_WING_RATE + VEX_WING_PHASE).sin()
                } else {
                    pin
                };
                a.z = side * angle;
                let yaw =
                    f32::from_bits(VEX_WING_YAW_PIN.load(std::sync::atomic::Ordering::Relaxed));
                if !yaw.is_nan() {
                    a.y = -side * yaw;
                }
            }
            PartAnim::Wing { side } => {
                a.z = side * flap;
            }
            PartAnim::GolemLeg { side } => {
                a.x = side * 1.5 * golem_t * amount;
            }
            PartAnim::GolemArm { side } => {
                a.x = (-0.2 + side * 1.5 * golem_t) * amount;
            }
            PartAnim::GuardianTail { amp } => {
                a.y = amp * (pose.age * GUARDIAN_TAIL_RATE + GUARDIAN_TAIL_PHASE).sin();
            }
            PartAnim::Accessory { bit, side } => {
                if bit == 0 {
                    // Turned half round, so the hem goes back on a negative pitch.
                    a.x = -(CAPE_REST + pose.cape[0]);
                    a.z = -pose.cape[1];
                } else if pose.sneaking {
                    a.x = WING_SNEAK_X;
                    a.y = side * WING_SNEAK_Y;
                    a.z = -side * WING_SNEAK_Z;
                } else {
                    let spread = pose.wing_spread;
                    a.x = WING_REST_X + spread * (WING_GLIDE_X - WING_REST_X);
                    a.z = -side * (WING_REST_Z + spread * (WING_GLIDE_Z - WING_REST_Z));
                }
            }
            PartAnim::Tail => {
                a.x = PI / 5.0 + (pose.age * 0.1).sin() * 0.1;
            }
            PartAnim::Hostile(kind) => hostile_anim(kind, &mut joints[i], pose),
            PartAnim::Stand { slot } => {
                let deg = pose.stand_poses.unwrap_or(DEFAULT_STAND_POSES)[usize::from(slot)];
                *a = Vec3::new(
                    deg[0].to_radians(),
                    deg[1].to_radians(),
                    deg[2].to_radians(),
                );
            }
        }
        if (player || undead || piglin)
            && let PartAnim::Limb { .. } = part.anim
        {
            let mirror = match part.name {
                "right_leg" => 1.0,
                "left_leg" => -1.0,
                _ => 0.0,
            };
            joints[i].angles.y = mirror * LEG_TURN;
            joints[i].angles.z = mirror * LEG_TURN;
        }
        if swim_amount > 0.0 && part.name == "head" && part.anim == PartAnim::Look {
            joints[i].angles.x = swim_stroke::head_pitch(pose.head_pitch, swim_amount);
        }
        if pose.gliding && part.name == "head" {
            joints[i].angles.x = -FRAC_PI_4;
        }
        if pose.riding && !pose.sneaking {
            let joint = &mut joints[i];
            match part.name {
                "right_leg" => joint.angles = Vec3::new(RIDING_LEG.0, -RIDING_LEG.1, 0.0),
                "left_leg" => joint.angles = Vec3::new(RIDING_LEG.0, RIDING_LEG.1, 0.0),
                "right_arm" | "left_arm" if matches!(part.anim, PartAnim::Arm { .. }) => {
                    joint.angles.x += RIDING_ARM;
                }
                _ => {}
            }
        }
        if pose.sneaking {
            let joint = &mut joints[i];
            match part.name {
                "head" => joint.pivot.y = part.pivot[1] + 4.2,
                "body" => {
                    joint.pivot.y = part.pivot[1] + 3.2;
                    joint.angles.x = 0.5;
                }
                "right_arm" | "left_arm" => {
                    joint.pivot.y = part.pivot[1] + 3.2;
                    joint.angles.x += 0.4;
                }
                "right_leg" | "left_leg" => {
                    joint.pivot.z = part.pivot[2] + 4.0;
                }
                "right_wing" | "left_wing" if matches!(part.anim, PartAnim::Accessory { .. }) => {
                    joint.pivot.y = part.pivot[1] + WING_SNEAK_DROP;
                }
                _ => {}
            }
        }
        // The raised arm follows the head, so the glass stays at the eye. The angles are fitted
        // to the real client's frame (`1.21.11-shots-overlays` `spyglass_views-front`).
        let side = match part.name {
            "right_arm" => 0,
            "left_arm" => 1,
            _ => continue,
        };
        if pose.spyglass[side] && matches!(part.anim, PartAnim::Arm { .. }) {
            let mirror = if side == 0 { 1.0 } else { -1.0 };
            joints[i].angles = Vec3::new(
                pose.head_pitch.to_radians() - SPYGLASS_ARM_RAISE,
                pose.head_yaw.to_radians() - mirror * SPYGLASS_ARM_TURN,
                0.0,
            );
        }
    }
}

const SPYGLASS_ARM_RAISE: f32 = PI * 2.0 / 3.0;
const SPYGLASS_ARM_TURN: f32 = PI / 9.0;

/// Blends a swimmer's arms and legs into the stroke. It comes after the attack swing, and the
/// swinging arm keeps the swing (`1.21.11-model-pose`).
fn swim_limbs(joints: &mut [Joint], parts: &[MobPart], pose: &MobPose) {
    let amount = pose.swim.clamp(0.0, 1.0);
    if amount <= 0.0 {
        return;
    }
    let stroke = swim_stroke::stroke(pose.limb_swing);
    let swinging = (pose.swing > 0.0).then_some(if pose.swing_off_hand {
        "left_arm"
    } else {
        "right_arm"
    });
    for (joint, part) in joints.iter_mut().zip(parts) {
        let angles = &mut joint.angles;
        let target = match (part.name, part.anim) {
            (name, PartAnim::Arm { .. }) if swinging == Some(name) => continue,
            ("right_arm", PartAnim::Arm { .. }) => stroke.right_arm,
            ("left_arm", PartAnim::Arm { .. }) => stroke.left_arm,
            ("right_leg", PartAnim::Limb { .. }) => Vec3::new(stroke.right_leg, angles.y, angles.z),
            ("left_leg", PartAnim::Limb { .. }) => Vec3::new(stroke.left_leg, angles.y, angles.z),
            _ => continue,
        };
        *angles = swim_stroke::blend(*angles, target, amount);
    }
}

/// The joints of a model in one state: the walk and idle motion, the attack, then the stroke.
fn pose_joints(joints: &mut [Joint], parts: &[MobPart], walk: &MobPose, pose: &MobPose) {
    animate(joints, parts, walk);
    attack_swing(joints, parts, pose);
    swim_limbs(joints, parts, pose);
}

/// The attack swing of the humanoid models (players, mannequins, zombies, skeletons and the
/// like): the body twists, the arms move out from the shoulders and the swinging arm sweeps
/// down and across. A model counts as humanoid when it has a head, a body and both arms driven
/// by `Arm` or `RaisedArm` (a raised zombie arm keeps its own angles, the swing only twists
/// the body and shifts the shoulders).
fn attack_swing(joints: &mut [Joint], parts: &[MobPart], pose: &MobPose) {
    if pose.swing <= 0.0 {
        return;
    }
    let find = |name: &str| parts.iter().position(|p| p.name == name);
    let (Some(body), Some(right), Some(left)) = (find("body"), find("right_arm"), find("left_arm"))
    else {
        return;
    };
    let raised = |i: usize| match parts[i].anim {
        PartAnim::RaisedArm { .. } => true,
        PartAnim::SkeletonArm { .. } => pose.aggressive,
        _ => false,
    };
    let swings = |i: usize| {
        matches!(
            parts[i].anim,
            PartAnim::Arm { .. } | PartAnim::RaisedArm { .. } | PartAnim::SkeletonArm { .. }
        )
    };
    if !swings(right) || !swings(left) {
        return;
    }
    let progress = pose.swing.min(1.0);
    let mut twist = (progress.sqrt() * TAU).sin() * 0.2;
    if pose.swing_off_hand {
        twist = -twist;
    }
    joints[body].angles.y = twist;
    let (sin, cos) = twist.sin_cos();
    joints[right].pivot.z = sin * 5.0;
    joints[right].pivot.x = -cos * 5.0;
    joints[left].pivot.z = -sin * 5.0;
    joints[left].pivot.x = cos * 5.0;
    let arm = if pose.swing_off_hand { left } else { right };
    if !raised(right) {
        joints[right].angles.y += twist;
    }
    if !raised(left) {
        joints[left].angles.y += twist;
        joints[left].angles.x += twist;
    }
    if raised(arm) {
        return;
    }
    let rest = 1.0 - progress;
    let eased = 1.0 - rest * rest * rest * rest;
    let lift = (eased * PI).sin();
    let arc = (progress * PI).sin();
    let head = find("head").map_or(pose.head_pitch.to_radians(), |head| joints[head].angles.x);
    let follow = arc * -(head - 0.7) * 0.75;
    let a = &mut joints[arm].angles;
    a.x -= lift * 1.2 + follow;
    a.y += twist * 2.0;
    a.z += arc * -0.4;
}

/// Where the body stands, swims or lies, before the model is scaled and lifted onto it.
fn body_frame(pose: &MobPose) -> Mat4 {
    let Some(bed) = pose.lying else {
        return Mat4::from_translation(pose.position)
            * Mat4::from_rotation_y((180.0 - pose.body_yaw).to_radians())
            * swim_lean(pose);
    };
    let (sin, cos) = bed.to_radians().sin_cos();
    let towards_head = Vec3::new(-sin, 0.0, cos);
    Mat4::from_translation(pose.position - towards_head * SLEEPER_SLIDE)
        * Mat4::from_rotation_y((-bed).to_radians())
        * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)
}

/// How far a sleeper's feet are from its position, away from the head of the bed: read off the
/// recorded model matrices (`1.21.11-model-pose`, `sleep_south` and `sleep_east`, Oracle run
/// 50989534113).
const SLEEPER_SLIDE: f32 = 1.52;

/// The lean of a swimming or crawling player, applied on the entity before the model is flipped:
/// the body turns from upright toward lying along the ground (crawling) or along the look
/// direction (in water) by the swim amount.
fn swim_lean(pose: &MobPose) -> Mat4 {
    // A glider turns about its feet, without the swimmer's shift, over its first ten ticks
    // (real-client model matrices).
    if pose.gliding {
        let full = SWIM_LEAN_DEGREES - pose.head_pitch;
        return Mat4::from_rotation_x((pose.glide_lean * full).to_radians())
            * Mat4::from_rotation_y(pose.glide_roll);
    }
    if pose.swim <= 0.0 {
        return Mat4::IDENTITY;
    }
    let target = if pose.swim_in_water {
        SWIM_LEAN_DEGREES - pose.head_pitch
    } else {
        SWIM_LEAN_DEGREES
    };
    let lean = Mat4::from_rotation_x((pose.swim * target).to_radians());
    if pose.swimming {
        lean * Mat4::from_translation(Vec3::new(0.0, SWIM_SHIFT[0], SWIM_SHIFT[1]))
    } else {
        lean
    }
}

/// The angle (degrees) of a fully leaning body, and the shift (up, forward in blocks) of a body
/// in the swimming pose; from real-client frames (see the checklist row).
const SWIM_LEAN_DEGREES: f32 = -90.0;
const SWIM_SHIFT: [f32; 2] = [-1.0, 0.3];

fn cube_box(cube: &Cube) -> SkinBox {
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

pub(super) fn baby_matrices(style: Baby) -> Option<(Mat4, Mat4)> {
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
        Baby::Bear => Some((
            Mat4::from_scale(Vec3::splat(1.5 / 2.25)) * shift(0.0, 16.0, 4.0),
            Mat4::from_scale(Vec3::splat(0.5)) * shift(0.0, 24.0, 0.0),
        )),
        Baby::Chicken => Some((
            shift(0.0, 5.0, 2.0),
            Mat4::from_scale(Vec3::splat(0.5)) * shift(0.0, 24.0, 0.0),
        )),
        Baby::Whole | Baby::None => None,
    }
}

pub const VILLAGER_TEX_SIZE: [u32; 2] = [64, 64];

/// Clothing overlay quads (biome type, profession, level badge) on a villager's
/// part matrices from [`MobModel::quads_and_parts`].
pub fn villager_layer_quads(mats: &[Mat4; MAX_PARTS], grow: f32, out: &mut Vec<MobQuad>) {
    out.clear();
    let inv = [
        1.0 / VILLAGER_TEX_SIZE[0] as f32,
        1.0 / VILLAGER_TEX_SIZE[1] as f32,
    ];
    let head = mats[0];
    push_cube(
        out,
        head,
        &c([0.0, 0.0], [-4.0, -10.0, -4.0], [8.0, 10.0, 8.0]).grow(grow),
        inv,
        "head",
        false,
        false,
    );
    push_cube(
        out,
        head,
        &c([32.0, 0.0], [-4.0, -10.0, -4.0], [8.0, 10.0, 8.0]).grow(0.5 + grow),
        inv,
        "head",
        false,
        false,
    );
    push_cube(
        out,
        head * Mat4::from_rotation_x(-FRAC_PI_2),
        &c([30.0, 47.0], [-8.0, -8.0, -6.0], [16.0, 16.0, 1.0]).grow(grow),
        inv,
        "head",
        false,
        false,
    );
    for (part_index, name, cube) in [
        (2usize, "body", VILLAGER_BODY[0].grow(grow)),
        (
            2,
            "body",
            c([0.0, 38.0], [-4.0, 0.0, -3.0], [8.0, 18.0, 6.0]).grow(0.5 + grow),
        ),
        (3, "arms", VILLAGER_ARMS[0].grow(grow)),
        (3, "arms", VILLAGER_ARMS[1].grow(grow)),
        (3, "arms", VILLAGER_ARMS[2].grow(grow)),
        (4, "right_leg", VILLAGER_LEG_R[0].grow(grow)),
        (5, "left_leg", VILLAGER_LEG_L[0].grow(grow)),
    ] {
        push_cube(out, mats[part_index], &cube, inv, name, false, false);
    }
}

impl MobModel {
    pub fn load_textures(&self, jar: &mut VersionJar) -> Option<(Image, Option<Image>)> {
        let [width, height] = self.tex_size;
        let base = jar.entity_texture(self.texture, width, height)?;
        let overlay = self
            .overlay_texture
            .and_then(|path| jar.entity_texture(path, width, height));
        Some((base, overlay))
    }

    pub fn quads(&self, pose: &MobPose) -> Vec<MobQuad> {
        let mut out = Vec::new();
        self.quads_into(pose, &mut out);
        out
    }

    pub fn quads_into(&self, pose: &MobPose, out: &mut Vec<MobQuad>) {
        self.quads_and_parts(pose, out, &mut [Mat4::IDENTITY; MAX_PARTS]);
    }

    /// The index of the part called `name`, for [`Self::quads_and_parts`].
    pub fn part_index(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|part| part.name == name)
    }

    /// Like [`Self::quads_into`], also writing each part's model matrix
    /// (block units, entity-relative like the quads) into `mats`.
    pub fn quads_and_parts(
        &self,
        pose: &MobPose,
        out: &mut Vec<MobQuad>,
        mats: &mut [Mat4; MAX_PARTS],
    ) {
        out.clear();
        let mut joints = [Joint {
            pivot: Vec3::ZERO,
            angles: Vec3::ZERO,
        }; MAX_PARTS];
        for (joint, part) in joints.iter_mut().zip(self.parts) {
            joint.pivot = Vec3::from(part.pivot);
            joint.angles = Vec3::from(part.angles);
        }
        // A villager and a witch sit with their legs hanging: the model has no riding leg pose (real
        // frames of villager riders on 2026-12-20: legs straight down 6.78 against 8.13 mean region
        // diff with the legs forward).
        let hanging_legs =
            pose.riding && matches!(self.name, "minecraft:villager" | "minecraft:witch");
        // Getting into bed moves a sleeper, which is no step: the recorded legs are at rest.
        let walk_pose = MobPose {
            riding: pose.riding && !hanging_legs,
            limb_amount: if pose.lying.is_some() {
                0.0
            } else {
                pose.limb_amount
            },
            ..*pose
        };
        pose_joints(&mut joints, self.parts, &walk_pose, pose);
        #[cfg(any(debug_assertions, feature = "dev"))]
        {
            let names = self.parts.iter().map(|p| p.name);
            let short = self.name.strip_prefix("minecraft:").unwrap_or(self.name);
            super::dev_pose::apply(
                short,
                if pose.riding { "ride" } else { "none" },
                &mut joints,
                names,
            );
        }
        let whole_baby = if pose.baby && self.baby == Baby::Whole {
            0.5
        } else {
            1.0
        };
        let scale = self.scale * pose.scale * whole_baby;
        let flip = if pose.upside_down > 0.0 {
            Mat4::from_translation(Vec3::new(0.0, pose.upside_down, 0.0))
                * Mat4::from_rotation_z(std::f32::consts::PI)
        } else {
            Mat4::IDENTITY
        };
        let root = body_frame(pose)
            * flip
            * Mat4::from_scale(Vec3::new(-scale, -scale, scale))
            * Mat4::from_translation(Vec3::new(0.0, -MODEL_LIFT, 0.0));
        let babied = if pose.baby {
            baby_matrices(self.baby)
        } else {
            None
        };
        let u_inv = 1.0 / self.tex_size[0] as f32;
        let v_inv = 1.0 / self.tex_size[1] as f32;
        let armor_stand = self.name == "minecraft:armor_stand";
        for (i, part) in self.parts.iter().enumerate().take(MAX_PARTS) {
            let group = if part.parent == NO_PARENT {
                match (babied, part.head) {
                    (Some((head, _)), true) => root * head,
                    (Some((_, body)), false) => root * body,
                    (None, _) => root,
                }
            } else {
                mats[usize::from(part.parent)]
            };
            let m = group * joints[i].matrix();
            mats[i] = m;
            let hidden = matches!(part.anim, PartAnim::Accessory { bit, .. } if pose.accessories & (1 << bit) == 0);
            let skip = hidden
                || armor_stand
                    && ((!pose.show_arms && matches!(part.name, "right_arm" | "left_arm"))
                        || (!pose.show_base_plate && part.name == "base_plate"));
            if skip {
                continue;
            }
            for cube in part.cubes {
                push_cube(
                    out,
                    m,
                    cube,
                    [u_inv, v_inv],
                    part.name,
                    part.overlay,
                    part.translucent,
                );
            }
        }
    }

    /// Armour on a humanoid (player, zombie, skeleton...): the cubes of one
    /// piece on the part matrices from [`Self::quads_and_parts`], with UVs on
    /// a 64 x 32 armour texture. `grow` adds to the inflation (a dye overlay
    /// sits a hair above its base layer). Returns false when the model lacks
    /// one of the parts, so it cannot wear the piece.
    pub fn armour_quads(
        &self,
        mats: &[Mat4; MAX_PARTS],
        piece: ArmourPiece,
        grow: f32,
        out: &mut Vec<MobQuad>,
    ) -> bool {
        out.clear();
        let cubes = armour_cubes(piece);
        if cubes
            .iter()
            .any(|(name, _)| self.part_index(name).is_none())
        {
            return false;
        }
        let inv = [
            1.0 / ARMOUR_TEX_SIZE[0] as f32,
            1.0 / ARMOUR_TEX_SIZE[1] as f32,
        ];
        for (name, cube) in cubes {
            let Some(index) = self.part_index(name) else {
                continue;
            };
            let mut cube = *cube;
            cube.inflate += grow;
            push_cube(out, mats[index], &cube, inv, name, false, false);
        }
        true
    }

    pub fn quad_count(&self) -> usize {
        self.parts
            .iter()
            .filter(|p| !matches!(p.anim, PartAnim::Accessory { .. }))
            .flat_map(|p| p.cubes.iter())
            .filter(|cb| cb.size != [0.0; 3])
            .count()
            * 6
    }
}

pub fn build_quads(name: &str, pose: &MobPose) -> Option<Vec<MobQuad>> {
    mob_model(name).map(|m| m.quads(pose))
}

// ---- hostile block begin ----
// ---------------------------------------------------------------------------------------------
// Hostile and nether mobs. Sizes of every box were checked against the net of its texture in the
// player's own jar (each box's six faces lie on opaque texels and the texture holds no opaque texel
// outside the boxes); pivots, rest poses and scales are fitted to real 1.21.11 frames (see the
// checklist row).
// ---------------------------------------------------------------------------------------------

/// Extra animations of the hostile mobs, on [`PartAnim::Hostile`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HostileAnim {
    /// A head that looks around from a rest pitch (radians) instead of from level.
    LookFrom(f32),
    /// One of the blaze's twelve rods, circling the head.
    BlazeRod(u8),
}

fn hostile_anim(kind: HostileAnim, joint: &mut Joint, pose: &MobPose) {
    match kind {
        HostileAnim::LookFrom(base) => {
            joint.angles.y = pose.head_yaw.to_radians();
            joint.angles.x = base + pose.head_pitch.to_radians();
        }
        HostileAnim::BlazeRod(index) => blaze_rod(index, joint, pose.age),
    }
}

const PIGLIN_HEAD: [Cube; 4] = [
    c([0.0, 0.0], [-5.0, -8.0, -4.0], [10.0, 8.0, 8.0]),
    c([31.0, 1.0], [-2.0, -4.0, -5.0], [4.0, 4.0, 1.0]),
    c([2.0, 4.0], [2.0, -2.0, -5.0], [1.0, 2.0, 1.0]),
    c([2.0, 0.0], [-3.0, -2.0, -5.0], [1.0, 2.0, 1.0]),
];
const PIGLIN_EAR_L: [Cube; 1] = [c([51.0, 6.0], [0.0, 0.0, -2.0], [1.0, 5.0, 4.0])];
const PIGLIN_EAR_R: [Cube; 1] = [c([39.0, 6.0], [-1.0, 0.0, -2.0], [1.0, 5.0, 4.0])];
const PIGLIN_ARM_L: [Cube; 1] = [c([32.0, 48.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0])];
const PIGLIN_LEG_L: [Cube; 1] = [c([16.0, 48.0], [-2.0, 0.0, -2.0], [4.0, 12.0, 4.0])];

static PIGLIN_PARTS: [MobPart; 8] = [
    part("head", &PIGLIN_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &BIPED_ARM_R, [-5.0, 2.0, 0.0]).arm(PI),
    part("left_arm", &PIGLIN_ARM_L, [5.0, 2.0, 0.0]).arm(0.0),
    part("right_leg", &BIPED_LEG_R, [-1.9, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &PIGLIN_LEG_L, [1.9, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("left_ear", &PIGLIN_EAR_L, [4.5, -6.0, 0.0])
        .rot(0.0, 0.0, -std::f32::consts::FRAC_PI_6)
        .of(0),
    part("right_ear", &PIGLIN_EAR_R, [-4.5, -6.0, 0.0])
        .rot(0.0, 0.0, std::f32::consts::FRAC_PI_6)
        .of(0),
];

static ZOMBIFIED_PIGLIN_PARTS: [MobPart; 8] = [
    part("head", &PIGLIN_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &BIPED_ARM_R, [-5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: 1.0 }),
    part("left_arm", &PIGLIN_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: -1.0 }),
    part("right_leg", &BIPED_LEG_R, [-1.9, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &PIGLIN_LEG_L, [1.9, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("left_ear", &PIGLIN_EAR_L, [4.5, -6.0, 0.0])
        .rot(0.0, 0.0, -std::f32::consts::FRAC_PI_6)
        .of(0),
    part("right_ear", &PIGLIN_EAR_R, [-4.5, -6.0, 0.0])
        .rot(0.0, 0.0, std::f32::consts::FRAC_PI_6)
        .of(0),
];

const ZV_ARM_L: [Cube; 1] = [c([44.0, 22.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]).flip()];
const ZV_ARM_R: [Cube; 1] = [c([44.0, 22.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0])];

const ZV_BODY_LAYER: [Cube; 1] = [c([16.0, 22.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]).grow(0.1)];
const ZV_JACKET: [Cube; 1] = [c([0.0, 38.0], [-4.0, 0.0, -3.0], [8.0, 18.0, 6.0]).grow(0.5)];
const ZV_ARM_R_LAYER: [Cube; 1] = [c([44.0, 22.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0]).grow(0.1)];
const ZV_ARM_L_LAYER: [Cube; 1] = [c([44.0, 22.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0])
    .grow(0.1)
    .flip()];

const ZV_HEAD_LAYER: [Cube; 1] = [c([0.0, 0.0], [-4.0, -10.0, -4.0], [8.0, 10.0, 8.0]).grow(0.01)];
const ZV_HAT_LAYER: [Cube; 1] = [c([32.0, 0.0], [-4.0, -10.0, -4.0], [8.0, 10.0, 8.0]).grow(0.51)];
const ZV_BRIM_LAYER: [Cube; 1] = [c([30.0, 47.0], [-8.0, -8.0, -6.0], [16.0, 16.0, 1.0])];

static ZOMBIE_VILLAGER_PARTS: [MobPart; 14] = [
    part("head", &VILLAGER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("nose", &VILLAGER_NOSE, [0.0, -2.0, 0.0]).of(BIPED_HEAD),
    part("body", &[VILLAGER_BODY[0]], [0.0, 0.0, 0.0]),
    part("right_arm", &ZV_ARM_R, [-5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: 1.0 }),
    part("left_arm", &ZV_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::RaisedArm { side: -1.0 }),
    part("right_leg", &VILLAGER_LEG_R, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &VILLAGER_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("body_layer", &ZV_BODY_LAYER, [0.0, 0.0, 0.0])
        .of(2)
        .over(),
    part("jacket_layer", &ZV_JACKET, [0.0, 0.0, 0.0])
        .of(2)
        .over(),
    part("right_arm_layer", &ZV_ARM_R_LAYER, [0.0, 0.0, 0.0])
        .of(3)
        .over(),
    part("left_arm_layer", &ZV_ARM_L_LAYER, [0.0, 0.0, 0.0])
        .of(4)
        .over(),
    part("head_layer", &ZV_HEAD_LAYER, [0.0, 0.0, 0.0])
        .of(BIPED_HEAD)
        .over(),
    part("hat_layer", &ZV_HAT_LAYER, [0.0, 0.0, 0.0])
        .of(BIPED_HEAD)
        .over(),
    part("brim_layer", &ZV_BRIM_LAYER, [0.0, 0.0, 0.0])
        .rot(-std::f32::consts::FRAC_PI_2, 0.0, 0.0)
        .of(BIPED_HEAD)
        .over(),
];

/// Illagers share the villager's body plan (crossed arms, long robe layer) in their own textures.
const ILLUSIONER_HEAD: [Cube; 2] = [
    VILLAGER_HEAD[0],
    c([32.0, 0.0], [-4.0, -10.0, -4.0], [8.0, 12.0, 8.0]).grow(0.45),
];
static ILLUSIONER_PARTS: [MobPart; 6] = [
    part("head", &ILLUSIONER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("nose", &VILLAGER_NOSE, [0.0, -2.0, 0.0]).of(BIPED_HEAD),
    part("body", &VILLAGER_BODY, [0.0, 0.0, 0.0]),
    part("arms", &VILLAGER_ARMS, [0.0, 3.0, -1.0]).rot(-0.75, 0.0, 0.0),
    part("right_leg", &VILLAGER_LEG_R, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING * 0.5),
    part("left_leg", &VILLAGER_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING * 0.5),
];

const ILLAGER_ARM_R: [Cube; 1] = [c([40.0, 46.0], [-3.0, -2.0, -2.0], [4.0, 12.0, 4.0])];
const ILLAGER_ARM_L: [Cube; 1] = [c([40.0, 46.0], [-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]).flip()];
static PILLAGER_PARTS: [MobPart; 7] = [
    part("head", &VILLAGER_HEAD, [0.0, 0.0, 0.0]).look(),
    part("nose", &VILLAGER_NOSE, [0.0, -2.0, 0.0]).of(BIPED_HEAD),
    part("body", &VILLAGER_BODY, [0.0, 0.0, 0.0]),
    part("right_leg", &VILLAGER_LEG_R, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING * 0.5),
    part("left_leg", &VILLAGER_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING * 0.5),
    part("right_arm", &ILLAGER_ARM_R, [-5.0, 2.0, 0.0]).anim(PartAnim::CrossbowArm { side: 1.0 }),
    part("left_arm", &ILLAGER_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::CrossbowArm { side: -1.0 }),
];

const HOGLIN_BODY: [Cube; 1] = [c([1.0, 1.0], [-8.0, -7.0, -13.0], [16.0, 14.0, 26.0])];
const HOGLIN_MANE: [Cube; 1] = [c([90.0, 33.0], [0.0, 0.0, 0.0], [0.0, 10.0, 19.0]).grow(0.001)];
const HOGLIN_HEAD: [Cube; 1] = [c([61.0, 1.0], [-7.0, -3.0, -19.0], [14.0, 6.0, 19.0])];
const HOGLIN_EAR_R: [Cube; 1] = [c([1.0, 1.0], [-6.0, -1.0, -2.0], [6.0, 1.0, 4.0])];
const HOGLIN_EAR_L: [Cube; 1] = [c([1.0, 6.0], [0.0, -1.0, -2.0], [6.0, 1.0, 4.0])];
const HOGLIN_HORN_R: [Cube; 1] = [c([10.0, 13.0], [-1.0, -11.0, -1.0], [2.0, 11.0, 2.0])];
const HOGLIN_HORN_L: [Cube; 1] = [c([1.0, 13.0], [-1.0, -11.0, -1.0], [2.0, 11.0, 2.0])];
const HOGLIN_LEG_FR: [Cube; 1] = [c([66.0, 42.0], [-3.0, 0.0, -3.0], [6.0, 14.0, 6.0])];
const HOGLIN_LEG_FL: [Cube; 1] = [c([41.0, 42.0], [-3.0, 0.0, -3.0], [6.0, 14.0, 6.0])];
const HOGLIN_LEG_HR: [Cube; 1] = [c([21.0, 45.0], [-2.5, 0.0, -2.5], [5.0, 11.0, 5.0])];
const HOGLIN_LEG_HL: [Cube; 1] = [c([0.0, 45.0], [-2.5, 0.0, -2.5], [5.0, 11.0, 5.0])];

static HOGLIN_PARTS: [MobPart; 11] = [
    part("body", &HOGLIN_BODY, [0.0, 7.0, 0.0]),
    part("mane", &HOGLIN_MANE, [0.0, -14.0, -7.0]).of(0),
    part("head", &HOGLIN_HEAD, [0.0, 2.0, -12.0])
        .rot(0.872_664_6, 0.0, 0.0)
        .anim(PartAnim::Hostile(HostileAnim::LookFrom(0.872_664_6))),
    part("right_ear", &HOGLIN_EAR_R, [-6.0, -2.0, -3.0])
        .rot(0.0, 0.0, -0.698_131_7)
        .of(2),
    part("left_ear", &HOGLIN_EAR_L, [6.0, -2.0, -3.0])
        .rot(0.0, 0.0, 0.698_131_7)
        .of(2),
    part("right_horn", &HOGLIN_HORN_R, [-7.0, 2.0, -12.0]).of(2),
    part("left_horn", &HOGLIN_HORN_L, [7.0, 2.0, -12.0]).of(2),
    part("right_front_leg", &HOGLIN_LEG_FR, [-4.0, 10.0, -8.5]).limb(0.0, 1.2),
    part("left_front_leg", &HOGLIN_LEG_FL, [4.0, 10.0, -8.5]).limb(PI, 1.2),
    part("right_hind_leg", &HOGLIN_LEG_HR, [-5.0, 13.0, 10.0]).limb(PI, 1.2),
    part("left_hind_leg", &HOGLIN_LEG_HL, [5.0, 13.0, 10.0]).limb(0.0, 1.2),
];

// ---- Silverfish and endermite: stacked segments --------------------------------------------

const SILVERFISH_SEGMENTS: [([f32; 2], [f32; 3], f32); 7] = [
    ([0.0, 0.0], [3.0, 2.0, 2.0], -3.5),
    ([0.0, 4.0], [4.0, 3.0, 2.0], -1.5),
    ([0.0, 9.0], [6.0, 4.0, 3.0], 1.0),
    ([0.0, 16.0], [3.0, 3.0, 3.0], 4.0),
    ([0.0, 22.0], [2.0, 2.0, 3.0], 7.0),
    ([11.0, 0.0], [2.0, 1.0, 2.0], 9.5),
    ([13.0, 4.0], [1.0, 1.0, 2.0], 11.5),
];
const fn seg_cube(seg: ([f32; 2], [f32; 3], f32)) -> [Cube; 1] {
    let (uv, size, _) = seg;
    [c(uv, [size[0] / -2.0, 0.0, size[2] / -2.0], size)]
}
const SF0: [Cube; 1] = seg_cube(SILVERFISH_SEGMENTS[0]);
const SF1: [Cube; 1] = seg_cube(SILVERFISH_SEGMENTS[1]);
const SF2: [Cube; 1] = seg_cube(SILVERFISH_SEGMENTS[2]);
const SF3: [Cube; 1] = seg_cube(SILVERFISH_SEGMENTS[3]);
const SF4: [Cube; 1] = seg_cube(SILVERFISH_SEGMENTS[4]);
const SF5: [Cube; 1] = seg_cube(SILVERFISH_SEGMENTS[5]);
const SF6: [Cube; 1] = seg_cube(SILVERFISH_SEGMENTS[6]);
const SF_LAYER0: [Cube; 1] = [c([20.0, 0.0], [-5.0, 0.0, -1.5], [10.0, 8.0, 3.0])];
const SF_LAYER1: [Cube; 1] = [c([20.0, 11.0], [-3.0, 0.0, -1.5], [6.0, 4.0, 3.0])];
const SF_LAYER2: [Cube; 1] = [c([20.0, 18.0], [-3.0, 0.0, -1.0], [6.0, 5.0, 2.0])];

static SILVERFISH_PARTS: [MobPart; 10] = [
    part("seg0", &SF0, [0.0, 22.0, -3.5]),
    part("seg1", &SF1, [0.0, 21.0, -1.5]),
    part("seg2", &SF2, [0.0, 20.0, 1.0]),
    part("seg3", &SF3, [0.0, 21.0, 4.0]),
    part("seg4", &SF4, [0.0, 22.0, 7.0]),
    part("seg5", &SF5, [0.0, 23.0, 9.5]),
    part("seg6", &SF6, [0.0, 23.0, 11.5]),
    part("layer0", &SF_LAYER0, [0.0, 16.0, 1.0]),
    part("layer1", &SF_LAYER1, [0.0, 20.0, 7.0]),
    part("layer2", &SF_LAYER2, [0.0, 19.0, -1.5]),
];

const ENDERMITE_0: [Cube; 1] = [c([0.0, 0.0], [-2.0, 0.0, -1.0], [4.0, 3.0, 2.0])];
const ENDERMITE_1: [Cube; 1] = [c([0.0, 5.0], [-3.0, 0.0, -2.5], [6.0, 4.0, 5.0])];
const ENDERMITE_2: [Cube; 1] = [c([0.0, 14.0], [-1.5, 0.0, -0.5], [3.0, 3.0, 1.0])];
const ENDERMITE_3: [Cube; 1] = [c([0.0, 18.0], [-0.5, 0.0, -0.5], [1.0, 2.0, 1.0])];

static ENDERMITE_PARTS: [MobPart; 4] = [
    part("seg0", &ENDERMITE_0, [0.0, 21.0, -3.5]),
    part("seg1", &ENDERMITE_1, [0.0, 20.0, 0.0]),
    part("seg2", &ENDERMITE_2, [0.0, 21.0, 3.0]),
    part("seg3", &ENDERMITE_3, [0.0, 22.0, 4.0]),
];

// ---- Phantom -------------------------------------------------------------------------------

const PHANTOM_BODY: [Cube; 1] = [c([0.0, 8.0], [-3.0, -2.0, -8.0], [5.0, 3.0, 9.0])];
const PHANTOM_HEAD: [Cube; 1] = [c([0.0, 0.0], [-4.0, -2.0, -5.0], [7.0, 3.0, 5.0])];
const PHANTOM_WING_L: [Cube; 1] = [c([23.0, 12.0], [0.0, 0.0, 0.0], [6.0, 2.0, 9.0])];
const PHANTOM_TIP_L: [Cube; 1] = [c([16.0, 24.0], [0.0, 0.0, 0.0], [13.0, 1.0, 9.0])];
const PHANTOM_WING_R: [Cube; 1] = [c([23.0, 12.0], [-6.0, 0.0, 0.0], [6.0, 2.0, 9.0]).flip()];
const PHANTOM_TIP_R: [Cube; 1] = [c([16.0, 24.0], [-13.0, 0.0, 0.0], [13.0, 1.0, 9.0]).flip()];
const PHANTOM_TAIL: [Cube; 1] = [c([3.0, 20.0], [-2.0, 0.0, 0.0], [3.0, 2.0, 6.0])];
const PHANTOM_TAIL_TIP: [Cube; 1] = [c([4.0, 29.0], [-1.0, 0.0, 0.0], [1.0, 1.0, 6.0])];

static PHANTOM_PARTS: [MobPart; 8] = [
    part("body", &PHANTOM_BODY, [0.0, 22.0, 0.0]).rot(-0.1, 0.0, 0.0),
    part("head", &PHANTOM_HEAD, [0.0, 1.0, -7.0])
        .rot(0.2, 0.0, 0.0)
        .of(0),
    part("left_wing", &PHANTOM_WING_L, [2.0, -2.0, -8.0])
        .rot(0.0, 0.0, 0.174_532_9)
        .of(0),
    part("left_wing_tip", &PHANTOM_TIP_L, [6.0, 0.0, 0.0])
        .rot(0.0, 0.0, 0.174_532_9)
        .of(2),
    part("right_wing", &PHANTOM_WING_R, [-3.0, -2.0, -8.0])
        .rot(0.0, 0.0, -0.174_532_9)
        .of(0),
    part("right_wing_tip", &PHANTOM_TIP_R, [-6.0, 0.0, 0.0])
        .rot(0.0, 0.0, -0.174_532_9)
        .of(4),
    part("tail", &PHANTOM_TAIL, [0.0, -2.0, 1.0]).of(0),
    part("tail_tip", &PHANTOM_TAIL_TIP, [0.0, 0.5, 6.0]).of(6),
];

// ---- Blaze ---------------------------------------------------------------------------------

const BLAZE_HEAD: [Cube; 1] = [c([0.0, 0.0], [-4.0, -4.0, -4.0], [8.0, 8.0, 8.0])];
const BLAZE_ROD: [Cube; 1] = [c([0.0, 16.0], [0.0, 0.0, 0.0], [2.0, 8.0, 2.0])];

static BLAZE_PARTS: [MobPart; 13] = [
    part("head", &BLAZE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("rod0", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(0))),
    part("rod1", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(1))),
    part("rod2", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(2))),
    part("rod3", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(3))),
    part("rod4", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(4))),
    part("rod5", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(5))),
    part("rod6", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(6))),
    part("rod7", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(7))),
    part("rod8", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(8))),
    part("rod9", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(9))),
    part("rod10", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(10))),
    part("rod11", &BLAZE_ROD, [0.0; 3]).anim(PartAnim::Hostile(HostileAnim::BlazeRod(11))),
];

fn blaze_rod(index: u8, joint: &mut Joint, age: f32) {
    let i = f32::from(index);
    let quarter = PI / 2.0;
    let (ring, radius, y, angle) = if index < 4 {
        (
            i,
            10.5,
            -2.0 + (i * 2.0 + age * 0.25).cos(),
            age * PI * -0.1,
        )
    } else if index < 8 {
        (
            i - 4.0,
            8.5,
            2.0 + (i * 2.0 + age * 0.25).cos(),
            PI / 4.0 + age * PI * 0.03,
        )
    } else {
        (
            i - 8.0,
            6.0,
            8.0 + (i * 1.5 + age * 0.5).cos(),
            0.471_238_9 + age * PI * -0.05,
        )
    };
    let a = angle + ring * quarter;
    joint.pivot = Vec3::new(a.cos() * radius, y, a.sin() * radius);
}

// ---- Ghast ---------------------------------------------------------------------------------

const GHAST_BODY: [Cube; 1] = [c([0.0, 0.0], [-8.0, -8.0, -8.0], [16.0, 16.0, 16.0])];
const GHAST_T0: [Cube; 1] = [c([0.0, 0.0], [-1.0, 0.0, -1.0], [2.0, 9.0, 2.0])];
const GHAST_T1: [Cube; 1] = [c([0.0, 0.0], [-1.0, 0.0, -1.0], [2.0, 11.0, 2.0])];
const GHAST_T2: [Cube; 1] = [c([0.0, 0.0], [-1.0, 0.0, -1.0], [2.0, 13.0, 2.0])];

static GHAST_PARTS: [MobPart; 10] = [
    part("body", &GHAST_BODY, [0.0, 17.6, 0.0]),
    part("t0", &GHAST_T0, [-5.0, 25.6, -5.0]),
    part("t1", &GHAST_T1, [0.0, 25.6, -5.0]),
    part("t2", &GHAST_T2, [5.0, 25.6, -5.0]),
    part("t3", &GHAST_T1, [-2.5, 25.6, 0.0]),
    part("t4", &GHAST_T2, [2.5, 25.6, 0.0]),
    part("t5", &GHAST_T0, [-7.5, 25.6, 0.0]),
    part("t6", &GHAST_T2, [-5.0, 25.6, 5.0]),
    part("t7", &GHAST_T0, [0.0, 25.6, 5.0]),
    part("t8", &GHAST_T1, [5.0, 25.6, 5.0]),
];

// ---- Guardians: the head is six 12x12 panels (the 1.21.11 texture has no classic net) ----------

const GUARDIAN_PANEL_FRONT: [Cube; 1] = [c([16.0, 16.0], [-6.0, -6.0, 0.0], [12.0, 12.0, 0.0])];
const GUARDIAN_PANEL_BACK: [Cube; 1] = [c([30.0, 16.0], [-6.0, -6.0, 0.0], [12.0, 12.0, 0.0])];
const GUARDIAN_PANEL_SIDE: [Cube; 1] = [c([26.0, 40.0], [-6.0, -6.0, 0.0], [12.0, 12.0, 0.0])];
const GUARDIAN_PANEL_TOP: [Cube; 1] = [c([28.0, 40.0], [-6.0, -6.0, 0.0], [12.0, 12.0, 0.0])];
const GUARDIAN_PANEL_BOTTOM: [Cube; 1] = [c([40.0, 40.0], [-6.0, -6.0, 0.0], [12.0, 12.0, 0.0])];
const GUARDIAN_EYE: [Cube; 1] = [c([8.0, 0.0], [-1.0, -1.0, 0.0], [2.0, 2.0, 1.0])];
// The real spikes extend and retract at random; the span across the mid spikes in 24 real
// frames averaged 112 px against 96 px with the cube centred on the surface, so the mean sits
// 1.5 units further out.
const GUARDIAN_SPIKE: [Cube; 1] = [c([0.0, 0.0], [-1.0, -4.5, -1.0], [2.0, 6.0, 2.0])];
const GUARDIAN_TAIL0: [Cube; 1] = [c([40.0, 0.0], [-2.0, -2.0, 0.0], [4.0, 4.0, 8.0])];
const GUARDIAN_TAIL1: [Cube; 1] = [c([0.0, 54.0], [-1.5, -1.5, 0.0], [3.0, 3.0, 7.0])];
const GUARDIAN_TAIL2: [Cube; 1] = [c([41.0, 32.0], [-1.0, -1.0, 0.0], [2.0, 2.0, 6.0])];
const GUARDIAN_FIN: [Cube; 1] = [c([25.0, 19.0], [-0.5, -4.5, 0.0], [1.0, 9.0, 9.0])];

const QUARTER: f32 = std::f32::consts::FRAC_PI_2;
const EIGHTH: f32 = std::f32::consts::FRAC_PI_4;

static GUARDIAN_PARTS: [MobPart; 22] = [
    part("front", &GUARDIAN_PANEL_FRONT, [0.0, 17.9, -6.0]),
    part("back", &GUARDIAN_PANEL_BACK, [0.0, 17.9, 6.0]),
    part("left", &GUARDIAN_PANEL_SIDE, [6.0, 17.9, 0.0]).rot(0.0, -QUARTER, 0.0),
    part("right", &GUARDIAN_PANEL_SIDE, [-6.0, 17.9, 0.0]).rot(0.0, QUARTER, 0.0),
    part("top", &GUARDIAN_PANEL_TOP, [0.0, 11.9, 0.0]).rot(QUARTER, 0.0, 0.0),
    part("bottom", &GUARDIAN_PANEL_BOTTOM, [0.0, 23.9, 0.0]).rot(-QUARTER, 0.0, 0.0),
    part("eye", &GUARDIAN_EYE, [0.0, 17.9, -6.5]),
    part("tail0", &GUARDIAN_TAIL0, [0.0, 17.9, 6.0]).anim(PartAnim::GuardianTail { amp: 0.15 }),
    part("tail1", &GUARDIAN_TAIL1, [0.0, 0.0, 8.0])
        .of(7)
        .anim(PartAnim::GuardianTail { amp: 0.2 }),
    part("tail2", &GUARDIAN_TAIL2, [0.0, 0.0, 7.0])
        .of(8)
        .anim(PartAnim::GuardianTail { amp: 0.2 }),
    part("fin", &GUARDIAN_FIN, [0.0, 0.0, 6.0]).of(9),
    part("spike0", &GUARDIAN_SPIKE, [6.0, 11.9, 0.0]).rot(0.0, 0.0, -EIGHTH),
    part("spike1", &GUARDIAN_SPIKE, [-6.0, 11.9, 0.0]).rot(0.0, 0.0, EIGHTH),
    part("spike2", &GUARDIAN_SPIKE, [6.0, 23.9, 0.0]).rot(0.0, 0.0, -3.0 * EIGHTH),
    part("spike3", &GUARDIAN_SPIKE, [-6.0, 23.9, 0.0]).rot(0.0, 0.0, 3.0 * EIGHTH),
    part("spike4", &GUARDIAN_SPIKE, [0.0, 11.9, -6.0]).rot(-EIGHTH, 0.0, 0.0),
    part("spike5", &GUARDIAN_SPIKE, [0.0, 11.9, 6.0]).rot(EIGHTH, 0.0, 0.0),
    part("spike6", &GUARDIAN_SPIKE, [0.0, 23.9, -6.0]).rot(-3.0 * EIGHTH, 0.0, 0.0),
    part("spike7", &GUARDIAN_SPIKE, [0.0, 23.9, 6.0]).rot(3.0 * EIGHTH, 0.0, 0.0),
    part("spike8", &GUARDIAN_SPIKE, [6.0, 17.9, -6.0]).rot(-QUARTER / 2.0, 0.0, -QUARTER),
    part("spike9", &GUARDIAN_SPIKE, [-6.0, 17.9, -6.0]).rot(-QUARTER / 2.0, 0.0, QUARTER),
    part("spike10", &GUARDIAN_SPIKE, [6.0, 17.9, 6.0]).rot(QUARTER / 2.0, 0.0, -QUARTER),
];

// ---- Shulker -------------------------------------------------------------------------------

const SHULKER_LID: [Cube; 1] = [c([0.0, 0.0], [-8.0, -16.0, -8.0], [16.0, 12.0, 16.0])];
const SHULKER_BASE: [Cube; 1] = [c([0.0, 28.0], [-8.0, -8.0, -8.0], [16.0, 8.0, 16.0])];
const SHULKER_HEAD: [Cube; 1] = [c([0.0, 52.0], [-3.0, 0.0, -3.0], [6.0, 6.0, 6.0])];

static SHULKER_PARTS: [MobPart; 3] = [
    part("base", &SHULKER_BASE, [0.0, 24.0, 0.0]),
    part("lid", &SHULKER_LID, [0.0, 24.0, 0.0]),
    part("head", &SHULKER_HEAD, [0.0, 12.0, 0.0]).look(),
];

// ---- Vex -----------------------------------------------------------------------------------

const VEX_BODY: [Cube; 2] = [
    c([0.0, 10.0], [-1.5, 0.0, -1.0], [3.0, 4.0, 2.0]).grow(-0.2),
    c([0.0, 16.0], [-1.5, 1.0, -1.0], [3.0, 5.0, 2.0]).grow(-0.2),
];
const VEX_HEAD: [Cube; 1] = [c([0.0, 0.0], [-2.5, -5.0, -2.5], [5.0, 5.0, 5.0])];
const VEX_ARM_R: [Cube; 1] = [c([23.0, 0.0], [-1.25, -0.5, -1.0], [2.0, 4.0, 2.0]).grow(-0.1)];
const VEX_ARM_L: [Cube; 1] = [c([23.0, 6.0], [-0.75, -0.5, -1.0], [2.0, 4.0, 2.0]).grow(-0.1)];
// The wing texture sits on one face of a flat box (u 16 to 24, v 22 to 27); a mirrored copy
// puts it on the other face, so the wing shows from both sides and nothing else is drawn.
const VEX_WING_L: [Cube; 2] = [
    c([16.0, 14.0], [0.0, 0.0, 0.0], [0.0, 5.0, 8.0]),
    c([16.0, 14.0], [0.02, 0.0, 0.0], [0.0, 5.0, 8.0]).flip(),
];
const VEX_WING_R: [Cube; 2] = [
    c([16.0, 14.0], [0.02, 0.0, 0.0], [0.0, 5.0, 8.0]).flip(),
    c([16.0, 14.0], [0.0, 0.0, 0.0], [0.0, 5.0, 8.0]),
];

static VEX_PARTS: [MobPart; 6] = [
    part("body", &VEX_BODY, [0.0, 17.8, 0.0]).rot(0.2, 0.0, 0.0),
    part("head", &VEX_HEAD, [0.0, 17.8, 0.0]).look(),
    part("right_arm", &VEX_ARM_R, [-1.75, 0.25, 0.0]).of(0),
    part("left_arm", &VEX_ARM_L, [1.75, 0.25, 0.0]).of(0),
    part("left_wing", &VEX_WING_L, [0.5, 1.0, 1.0])
        .rot(0.0, VEX_WING_YAW, -0.8)
        .anim(PartAnim::VexWing { side: -1.0 })
        .of(0),
    part("right_wing", &VEX_WING_R, [-0.5, 1.0, 1.0])
        .rot(0.0, -VEX_WING_YAW, 0.8)
        .anim(PartAnim::VexWing { side: 1.0 })
        .of(0),
];

// ---- Bogged and parched: skeletons with their own layers ------------------------------------

const BOGGED_MUSHROOM_RED: [Cube; 2] = [
    c([50.0, 16.0], [-3.0, -4.0, 0.0], [6.0, 4.0, 0.0]),
    c([50.0, 16.0], [0.0, -4.0, -3.0], [0.0, 4.0, 6.0]),
];
const BOGGED_MUSHROOM_BROWN: [Cube; 2] = [
    c([52.0, 22.0], [-2.0, -3.0, 0.0], [3.0, 3.0, 0.0]),
    c([52.0, 22.0], [0.0, -3.0, -2.0], [0.0, 3.0, 3.0]),
];

static BOGGED_PARTS: [MobPart; 14] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &SKELETON_ARM, [-5.0, 2.0, 0.0]).anim(PartAnim::SkeletonArm { side: 1.0 }),
    part("left_arm", &SKELETON_ARM_L, [5.0, 2.0, 0.0]).anim(PartAnim::SkeletonArm { side: -1.0 }),
    part("right_leg", &SKELETON_LEG, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &SKELETON_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("head_layer", &STRAY_HEAD_OUT, [0.0, 0.0, 0.0])
        .of(0)
        .over(),
    part("body_layer", &STRAY_BODY_OUT, [0.0, 0.0, 0.0])
        .of(1)
        .over(),
    part("right_arm_layer", &STRAY_ARM_OUT, [0.0, 0.0, 0.0])
        .of(2)
        .over(),
    part("left_arm_layer", &STRAY_ARM_L_OUT, [0.0, 0.0, 0.0])
        .of(3)
        .over(),
    part("right_leg_layer", &STRAY_LEG_OUT, [0.0, 0.0, 0.0])
        .of(4)
        .over(),
    part("left_leg_layer", &STRAY_LEG_L_OUT, [0.0, 0.0, 0.0])
        .of(5)
        .over(),
    part("red_mushroom", &BOGGED_MUSHROOM_RED, [3.0, -8.0, 3.0]).of(0),
    part("brown_mushroom", &BOGGED_MUSHROOM_BROWN, [-3.0, -8.0, 2.0]).of(0),
];

const PARCHED_ARM_L: [Cube; 1] = [c([56.0, 16.0], [-1.0, -2.0, -1.0], [2.0, 12.0, 2.0])];
const PARCHED_HEAD_CLOTH: [Cube; 1] =
    [c([0.0, 32.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0]).grow(0.2)];
const PARCHED_BODY_CLOTH: [Cube; 1] =
    [c([16.0, 32.0], [-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]).grow(0.2)];
const PARCHED_ARM_CLOTH: [Cube; 1] =
    [c([40.0, 32.0], [-1.0, -2.0, -1.0], [2.0, 12.0, 2.0]).grow(0.2)];
const PARCHED_ARM_L_CLOTH: [Cube; 1] =
    [c([48.0, 48.0], [-1.0, -2.0, -1.0], [2.0, 12.0, 2.0]).grow(0.2)];
const PARCHED_LEG_CLOTH: [Cube; 1] =
    [c([0.0, 48.0], [-1.0, 0.0, -1.0], [2.0, 12.0, 2.0]).grow(0.2)];
const PARCHED_LEG_L_CLOTH: [Cube; 1] = [c([0.0, 48.0], [-1.0, 0.0, -1.0], [2.0, 12.0, 2.0])
    .grow(0.2)
    .flip()];

static PARCHED_PARTS: [MobPart; 12] = [
    part("head", &ZOMBIE_HEAD, [0.0, 0.0, 0.0]).look(),
    part("body", &[ZOMBIE_BODY], [0.0, 0.0, 0.0]),
    part("right_arm", &SKELETON_ARM, [-5.0, 2.0, 0.0]).arm(PI),
    part("left_arm", &PARCHED_ARM_L, [5.0, 2.0, 0.0]).arm(0.0),
    part("right_leg", &SKELETON_LEG, [-2.0, 12.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &SKELETON_LEG_L, [2.0, 12.0, 0.0]).limb(PI, LEG_SWING),
    part("head_cloth", &PARCHED_HEAD_CLOTH, [0.0, 0.0, 0.0]).of(0),
    part("body_cloth", &PARCHED_BODY_CLOTH, [0.0, 0.0, 0.0]).of(1),
    part("right_arm_cloth", &PARCHED_ARM_CLOTH, [0.0, 0.0, 0.0]).of(2),
    part("left_arm_cloth", &PARCHED_ARM_L_CLOTH, [0.0, 0.0, 0.0]).of(3),
    part("right_leg_cloth", &PARCHED_LEG_CLOTH, [0.0, 0.0, 0.0]).of(4),
    part("left_leg_cloth", &PARCHED_LEG_L_CLOTH, [0.0, 0.0, 0.0]).of(5),
];

// ---- Magma cube: eight 8x1x8 slices (nets stacked every 9 rows in two columns) and a 4x4x4 core

const MAGMA_S0: [Cube; 1] = [c([0.0, 0.0], [-4.0, 16.0, -4.0], [8.0, 1.0, 8.0])];
const MAGMA_S1: [Cube; 1] = [c([0.0, 9.0], [-4.0, 17.0, -4.0], [8.0, 1.0, 8.0])];
const MAGMA_S2: [Cube; 1] = [c([0.0, 18.0], [-4.0, 18.0, -4.0], [8.0, 1.0, 8.0])];
const MAGMA_S3: [Cube; 1] = [c([0.0, 27.0], [-4.0, 19.0, -4.0], [8.0, 1.0, 8.0])];
const MAGMA_S4: [Cube; 1] = [c([32.0, 0.0], [-4.0, 20.0, -4.0], [8.0, 1.0, 8.0])];
const MAGMA_S5: [Cube; 1] = [c([32.0, 9.0], [-4.0, 21.0, -4.0], [8.0, 1.0, 8.0])];
const MAGMA_S6: [Cube; 1] = [c([32.0, 18.0], [-4.0, 22.0, -4.0], [8.0, 1.0, 8.0])];
const MAGMA_S7: [Cube; 1] = [c([32.0, 27.0], [-4.0, 23.0, -4.0], [8.0, 1.0, 8.0])];
const MAGMA_CORE: [Cube; 1] = [c([24.0, 40.0], [-2.0, 18.0, -2.0], [4.0, 4.0, 4.0])];

static MAGMA_PARTS: [MobPart; 9] = [
    part("s0", &MAGMA_S0, [0.0; 3]),
    part("s1", &MAGMA_S1, [0.0; 3]),
    part("s2", &MAGMA_S2, [0.0; 3]),
    part("s3", &MAGMA_S3, [0.0; 3]),
    part("s4", &MAGMA_S4, [0.0; 3]),
    part("s5", &MAGMA_S5, [0.0; 3]),
    part("s6", &MAGMA_S6, [0.0; 3]),
    part("s7", &MAGMA_S7, [0.0; 3]),
    part("core", &MAGMA_CORE, [0.0; 3]),
];

// ---- Ravager (texture 128x128; boxes checked against the texture nets) -----------------------

const RAVAGER_BODY: [Cube; 2] = [
    c([0.0, 55.0], [-7.0, -10.0, -7.0], [14.0, 16.0, 20.0]),
    c([0.0, 91.0], [-6.0, 6.0, -7.0], [12.0, 13.0, 18.0]),
];
const RAVAGER_NECK: [Cube; 1] = [c([68.0, 73.0], [-5.0, -1.0, -18.0], [10.0, 10.0, 18.0])];
const RAVAGER_HEAD: [Cube; 1] = [c([0.0, 0.0], [-8.0, -20.0, -14.0], [16.0, 20.0, 16.0])];
const RAVAGER_HORN_R: [Cube; 1] = [c([74.0, 55.0], [-1.0, -7.0, -2.0], [2.0, 7.0, 4.0])];
const RAVAGER_HORN_L: [Cube; 1] = [c([74.0, 55.0], [-1.0, -7.0, -2.0], [2.0, 7.0, 4.0]).flip()];
const RAVAGER_MOUTH: [Cube; 1] = [c([0.0, 36.0], [-8.0, 0.0, -16.0], [16.0, 3.0, 16.0])];
const RAVAGER_LEG_R: [Cube; 1] = [c([96.0, 0.0], [-4.0, 0.0, -4.0], [8.0, 37.0, 8.0])];
const RAVAGER_LEG_L: [Cube; 1] = [c([64.0, 0.0], [-4.0, 0.0, -4.0], [8.0, 37.0, 8.0])];

static RAVAGER_PARTS: [MobPart; 10] = [
    part("body", &RAVAGER_BODY, [0.0, 1.0, 2.0]).rot(1.570_796_4, 0.0, 0.0),
    part("neck", &RAVAGER_NECK, [0.0, -7.0, 5.5]),
    part("head", &RAVAGER_HEAD, [0.0, 16.0, -17.0]).of(1).look(),
    part("right_horn", &RAVAGER_HORN_R, [-7.0, -19.0, -10.0])
        .rot(1.099_557_4, 0.0, 0.0)
        .of(2),
    part("left_horn", &RAVAGER_HORN_L, [7.0, -19.0, -10.0])
        .rot(1.099_557_4, 0.0, 0.0)
        .of(2),
    part("mouth", &RAVAGER_MOUTH, [0.0, -1.0, 2.0]).of(2),
    part("right_hind", &RAVAGER_LEG_R, [-8.0, -13.0, 9.0]).limb(0.0, LEG_SWING),
    part("left_hind", &RAVAGER_LEG_L, [8.0, -13.0, 9.0]).limb(PI, LEG_SWING),
    part("right_front", &RAVAGER_LEG_R, [-8.0, -13.0, -5.0]).limb(PI, LEG_SWING),
    part("left_front", &RAVAGER_LEG_L, [8.0, -13.0, -5.0]).limb(0.0, LEG_SWING),
];

// ---- Wither (texture 64x64; every box 100 % on the texture) ----------------------------------

const WITHER_CENTER: [Cube; 1] = [c([0.0, 0.0], [-4.0, -4.0, -4.0], [8.0, 8.0, 8.0])];
const WITHER_SIDE: [Cube; 1] = [c([32.0, 0.0], [-4.0, -4.0, -4.0], [6.0, 6.0, 6.0])];
const WITHER_SHOULDERS: [Cube; 1] = [c([0.0, 16.0], [-10.0, 3.9, -0.5], [20.0, 3.0, 3.0])];
const WITHER_SPINE: [Cube; 4] = [
    c([0.0, 22.0], [0.0, 0.0, 0.0], [3.0, 10.0, 3.0]),
    c([24.0, 22.0], [-4.0, 1.5, 0.5], [11.0, 2.0, 2.0]),
    c([24.0, 22.0], [-4.0, 4.0, 0.5], [11.0, 2.0, 2.0]),
    c([24.0, 22.0], [-4.0, 6.5, 0.5], [11.0, 2.0, 2.0]),
];
const WITHER_TAIL: [Cube; 1] = [c([12.0, 22.0], [0.0, 0.0, 0.0], [3.0, 6.0, 3.0])];

static WITHER_BOSS_PARTS: [MobPart; 6] = [
    part("shoulders", &WITHER_SHOULDERS, [0.0, 0.0, 0.0]),
    part("spine", &WITHER_SPINE, [-2.0, 6.9, -0.5]).rot(0.204_2, 0.0, 0.0),
    part("tail", &WITHER_TAIL, [-2.0, 16.7, 1.5]).rot(0.83, 0.0, 0.0),
    part("center_head", &WITHER_CENTER, [0.0, 0.0, 0.0]).look(),
    part("right_head", &WITHER_SIDE, [-8.0, 4.0, 0.0]),
    part("left_head", &WITHER_SIDE, [10.0, 4.0, 0.0]),
];

// ---- Warden (texture 128x128; body, head and arms 100 % on the texture) -------------------------

const WARDEN_BODY: [Cube; 1] = [c([0.0, 0.0], [-9.0, -13.0, -4.0], [18.0, 21.0, 11.0])];
const WARDEN_HEAD: [Cube; 1] = [c([0.0, 32.0], [-8.0, -16.0, -5.0], [16.0, 16.0, 10.0])];
const WARDEN_ARM_R: [Cube; 1] = [c([44.0, 50.0], [-4.0, -1.0, -4.0], [8.0, 28.0, 8.0])];
const WARDEN_ARM_L: [Cube; 1] = [c([0.0, 58.0], [-4.0, -1.0, -4.0], [8.0, 28.0, 8.0])];
const WARDEN_LEG_R: [Cube; 1] = [c([76.0, 76.0], [-3.0, 0.0, -3.0], [6.0, 13.0, 6.0])];
const WARDEN_LEG_L: [Cube; 1] = [c([76.0, 48.0], [-3.0, 0.0, -3.0], [6.0, 13.0, 6.0])];

const WARDEN_RIBS_R: [Cube; 1] = [c([90.0, 11.0], [-12.5, -13.0, -4.2], [9.0, 21.0, 0.0])];
const WARDEN_RIBS_L: [Cube; 1] = [c([90.0, 11.0], [3.5, -13.0, -4.2], [9.0, 21.0, 0.0]).flip()];
const WARDEN_TENDRIL_R: [Cube; 1] = [c([52.0, 32.0], [-16.0, -13.0, 0.0], [16.0, 16.0, 0.0])];
const WARDEN_TENDRIL_L: [Cube; 1] = [c([52.0, 0.0], [0.0, -13.0, 0.0], [16.0, 16.0, 0.0])];

static WARDEN_PARTS: [MobPart; 10] = [
    part("body", &WARDEN_BODY, [0.0, 3.0, 0.0]),
    part("head", &WARDEN_HEAD, [0.0, -13.0, 0.0]).of(0),
    part("right_arm", &WARDEN_ARM_R, [-13.0, -13.0, 1.0])
        .of(0)
        .arm(PI),
    part("left_arm", &WARDEN_ARM_L, [13.0, -13.0, 1.0])
        .of(0)
        .arm(0.0),
    part("right_leg", &WARDEN_LEG_R, [-5.9, 11.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &WARDEN_LEG_L, [5.9, 11.0, 0.0]).limb(PI, LEG_SWING),
    part("right_ribs", &WARDEN_RIBS_R, [0.0, 0.0, 0.0]).of(0),
    part("left_ribs", &WARDEN_RIBS_L, [0.0, 0.0, 0.0]).of(0),
    part("right_tendril", &WARDEN_TENDRIL_R, [-8.0, -12.0, 0.0]).of(1),
    part("left_tendril", &WARDEN_TENDRIL_L, [8.0, -12.0, 0.0]).of(1),
];

// ---- Breeze (texture 32x32): head 8x8x8 at (0,0), three rods 2x9x2 at (0,17) --------------------

const BREEZE_HEAD: [Cube; 1] = [c([0.0, 0.0], [-4.0, -8.0, -4.0], [8.0, 8.0, 8.0])];
const BREEZE_ROD: [Cube; 1] = [c([0.0, 17.0], [-1.0, 0.0, -1.0], [2.0, 9.0, 2.0])];

// The wind: five open rings, one per band of breeze_wind.png (128x128, UVs in its own
// texels), drawn translucent; the real wind scrolls, this one stands still.
const BREEZE_WIND_A: [Cube; 1] = [c([0.0, 88.0], [-3.75, -4.0, 0.0], [7.5, 8.0, 0.0])];
const BREEZE_WIND_B: [Cube; 1] = [c([0.0, 76.0], [-6.75, -4.0, 0.0], [13.5, 8.0, 0.0])];
const BREEZE_WIND_C: [Cube; 1] = [c([0.0, 62.0], [-9.50, -4.0, 0.0], [19.0, 8.0, 0.0])];
const BREEZE_WIND_D: [Cube; 1] = [c([0.0, 40.0], [-9.20, -4.0, 0.0], [18.4, 8.0, 0.0])];
const BREEZE_WIND_E: [Cube; 1] = [c([0.0, 18.0], [-7.25, -4.0, 0.0], [14.5, 8.0, 0.0])];

static BREEZE_PARTS: [MobPart; 24] = [
    part("head", &BREEZE_HEAD, [0.0, 3.0, 0.0]).look(),
    part("rod0", &BREEZE_ROD, [0.0, 4.0, 3.0]).rot(-0.35, 0.0, 0.0),
    part("rod1", &BREEZE_ROD, [2.6, 4.0, -1.5]).rot(0.18, 2.094_395, 0.0),
    part("rod2", &BREEZE_ROD, [-2.6, 4.0, -1.5]).rot(0.18, -2.094_395, 0.0),
    part("wind_a_f", &BREEZE_WIND_A, [0.00, 15.2, -3.75])
        .rot(0.0, 0.0, 0.0)
        .over()
        .translucent(),
    part("wind_a_b", &BREEZE_WIND_A, [0.00, 15.2, 3.75])
        .rot(0.0, PI, 0.0)
        .over()
        .translucent(),
    part("wind_a_l", &BREEZE_WIND_A, [3.75, 15.2, 0.00])
        .rot(0.0, -QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_a_r", &BREEZE_WIND_A, [-3.75, 15.2, 0.00])
        .rot(0.0, QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_b_f", &BREEZE_WIND_B, [0.00, 12.7, -6.75])
        .rot(0.0, 0.0, 0.0)
        .over()
        .translucent(),
    part("wind_b_b", &BREEZE_WIND_B, [0.00, 12.7, 6.75])
        .rot(0.0, PI, 0.0)
        .over()
        .translucent(),
    part("wind_b_l", &BREEZE_WIND_B, [6.75, 12.7, 0.00])
        .rot(0.0, -QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_b_r", &BREEZE_WIND_B, [-6.75, 12.7, 0.00])
        .rot(0.0, QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_c_f", &BREEZE_WIND_C, [0.00, 10.2, -9.50])
        .rot(0.0, 0.0, 0.0)
        .over()
        .translucent(),
    part("wind_c_b", &BREEZE_WIND_C, [0.00, 10.2, 9.50])
        .rot(0.0, PI, 0.0)
        .over()
        .translucent(),
    part("wind_c_l", &BREEZE_WIND_C, [9.50, 10.2, 0.00])
        .rot(0.0, -QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_c_r", &BREEZE_WIND_C, [-9.50, 10.2, 0.00])
        .rot(0.0, QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_d_f", &BREEZE_WIND_D, [0.00, 7.7, -9.20])
        .rot(0.0, 0.0, 0.0)
        .over()
        .translucent(),
    part("wind_d_b", &BREEZE_WIND_D, [0.00, 7.7, 9.20])
        .rot(0.0, PI, 0.0)
        .over()
        .translucent(),
    part("wind_d_l", &BREEZE_WIND_D, [9.20, 7.7, 0.00])
        .rot(0.0, -QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_d_r", &BREEZE_WIND_D, [-9.20, 7.7, 0.00])
        .rot(0.0, QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_e_f", &BREEZE_WIND_E, [0.00, 5.2, -7.25])
        .rot(0.0, 0.0, 0.0)
        .over()
        .translucent(),
    part("wind_e_b", &BREEZE_WIND_E, [0.00, 5.2, 7.25])
        .rot(0.0, PI, 0.0)
        .over()
        .translucent(),
    part("wind_e_l", &BREEZE_WIND_E, [7.25, 5.2, 0.00])
        .rot(0.0, -QUARTER, 0.0)
        .over()
        .translucent(),
    part("wind_e_r", &BREEZE_WIND_E, [-7.25, 5.2, 0.00])
        .rot(0.0, QUARTER, 0.0)
        .over()
        .translucent(),
];

// ---- Creaking (texture 64x64): the first fit, to be measured against real frames --------------

// The real head stands 2.8 units taller than the box (77 px against 62 px in the white-background
// frames): a 4 x 3 x 4 crown from the body bark.
const CREAKING_HEAD: [Cube; 2] = [
    c([0.0, 0.0], [-3.0, -10.0, -3.0], [6.0, 10.0, 6.0]),
    c([0.0, 16.0], [-2.0, -12.3, -2.0], [4.0, 2.5, 4.0]),
];
const CREAKING_BODY: [Cube; 1] = [c([0.0, 16.0], [-3.0, -16.0, -3.0], [6.0, 16.0, 6.0])];
const CREAKING_ARM_R: [Cube; 1] = [c([0.0, 36.0], [-3.0, 0.0, 0.0], [6.0, 24.0, 0.0])];
const CREAKING_ARM_L: [Cube; 1] = [c([22.0, 12.0], [-3.0, 0.0, 0.0], [6.0, 24.0, 0.0])];
const CREAKING_LEG: [Cube; 1] = [c([40.0, 38.0], [-1.5, 0.0, -2.0], [3.0, 13.0, 4.0])];

static CREAKING_PARTS: [MobPart; 6] = [
    part("body", &CREAKING_BODY, [0.0, 11.0, 0.0]),
    part("head", &CREAKING_HEAD, [0.0, -16.0, 0.0]).of(0).look(),
    part("right_arm", &CREAKING_ARM_R, [-6.0, -14.0, 0.0]).of(0),
    part("left_arm", &CREAKING_ARM_L, [6.0, -14.0, 0.0]).of(0),
    part("right_leg", &CREAKING_LEG, [-2.0, 11.0, 0.0]).limb(0.0, LEG_SWING),
    part("left_leg", &CREAKING_LEG, [2.0, 11.0, 0.0]).limb(PI, LEG_SWING),
];

// ---- hostile block end ----

#[cfg(test)]
mod tests {
    use super::*;

    fn pose() -> MobPose {
        MobPose {
            position: Vec3::new(1.0, 64.0, -3.0),
            on_ground: true,
            ..MobPose::default()
        }
    }

    /// The real client's `elytraRotZ` is negative on the left wing, so a level glider's wings
    /// reach out past the shoulders instead of crossing behind the back.
    #[test]
    fn a_gliders_wings_reach_outward() {
        for name in ["minecraft:player", "minecraft:player_slim"] {
            let pose = MobPose {
                accessories: 2,
                gliding: true,
                wing_spread: 1.0,
                ..MobPose::default()
            };
            let mut quads = Vec::new();
            let mut parts = [Mat4::IDENTITY; MAX_PARTS];
            mob_model(name)
                .unwrap()
                .quads_and_parts(&pose, &mut quads, &mut parts);
            for (part, outward) in [("left_wing", 1.0), ("right_wing", -1.0)] {
                let xs: Vec<f32> = quads
                    .iter()
                    .filter(|q| q.part == part)
                    .flat_map(|q| q.corners.map(|c| c.x * outward))
                    .collect();
                let far = xs.iter().copied().fold(f32::MIN, f32::max);
                let near = xs.iter().copied().fold(f32::MAX, f32::min);
                assert!(far > 1.4 && near > 0.0, "{name} {part}: {near} to {far}");
            }
        }
    }

    #[test]
    fn folded_and_crouching_wings_sit_where_the_real_clients_model_puts_them() {
        let model = mob_model("minecraft:player").unwrap();
        let left = model.part_index("left_wing").unwrap();
        // Oracle run 51050258324: the left wing's offset (2 behind the back) and x, y, z turns.
        // The crouched z turn was recorded as -0.7854, a quarter of pi.
        let cases: [(bool, [f32; 3], [f32; 3]); 2] = [
            (false, [5.0, 0.0, 2.0], [0.2618, 0.0, -0.2618]),
            (true, [5.0, 3.0, 2.0], [0.6981, 0.0873, -FRAC_PI_4]),
        ];
        for (sneaking, pivot, turns) in cases {
            let mut quads = Vec::new();
            let mut mats = [Mat4::IDENTITY; MAX_PARTS];
            let pose = MobPose {
                sneaking,
                accessories: 2,
                ..pose()
            };
            model.quads_and_parts(&pose, &mut quads, &mut mats);
            let joint = Joint {
                pivot: Vec3::from(pivot),
                angles: Vec3::from(turns),
            };
            // What is left is the model's root, the same for both poses.
            let root = mats[left] * joint.matrix().inverse();
            let up = root.transform_vector3(Vec3::Y).normalize();
            assert!((up + Vec3::Y).length() < 1e-3, "{sneaking} {up}");
            let side = root.transform_vector3(Vec3::X).normalize();
            assert!(
                side.y.abs() < 1e-3 && side.z.abs() < 1e-3,
                "{sneaking} {side}"
            );
        }
    }

    #[test]
    fn a_player_holds_a_spear_further_forward_than_another_item() {
        let model = mob_model("minecraft:player").unwrap();
        let hand = model.part_index("right_arm").unwrap();
        let forward = |spear| {
            let mut quads = Vec::new();
            let mut mats = [Mat4::IDENTITY; MAX_PARTS];
            let pose = MobPose {
                holding: [true, false],
                spear: [spear, false],
                ..pose()
            };
            model.quads_and_parts(&pose, &mut quads, &mut mats);
            mats[hand].transform_vector3(Vec3::Y).normalize()
        };
        let apart = forward(true).angle_between(forward(false));
        assert!((apart - (SPEAR_ARM - PI / 10.0)).abs() < 1e-3, "{apart}");
    }

    #[test]
    fn a_skeleton_swings_its_free_arm() {
        let model = mob_model("minecraft:skeleton").unwrap();
        let arm_x = |swing: f32| {
            let mut quads = Vec::new();
            let mut mats = [Mat4::IDENTITY; MAX_PARTS];
            let pose = MobPose {
                swing,
                swing_off_hand: true,
                ..pose()
            };
            model.quads_and_parts(&pose, &mut quads, &mut mats);
            quads
                .iter()
                .filter(|q| q.part == "left_arm")
                .map(|q| q.corners[0].z)
                .sum::<f32>()
        };
        assert!((arm_x(0.5) - arm_x(0.0)).abs() > 0.05);
    }

    fn swim_joints(pose: &MobPose) -> [Joint; MAX_PARTS] {
        let model = mob_model("minecraft:player").unwrap();
        let mut joints = [Joint {
            pivot: Vec3::ZERO,
            angles: Vec3::ZERO,
        }; MAX_PARTS];
        pose_joints(&mut joints, model.parts, pose, pose);
        joints
    }

    #[test]
    fn a_swimmer_strokes_in_water_and_on_land_and_blends_with_the_amount() {
        let base = MobPose {
            limb_swing: 5.0,
            limb_amount: 0.8,
            ..pose()
        };
        let upright = swim_joints(&base);
        let wet = |swim: f32| {
            swim_joints(&MobPose {
                swim,
                swimming: true,
                swim_in_water: true,
                ..base
            })
        };
        let on_land = swim_joints(&MobPose {
            swim: 1.0,
            swimming: true,
            ..base
        });
        assert_eq!(on_land, wet(1.0));
        assert_eq!(upright, wet(0.0));
        let model = mob_model("minecraft:player").unwrap();
        let arm = model.part_index("right_arm").unwrap();
        let leg = model.part_index("left_leg").unwrap();
        let full = wet(1.0);
        let half = wet(0.5);
        assert_ne!(full[arm].angles, upright[arm].angles);
        assert_ne!(full[leg].angles, upright[leg].angles);
        let middle = (full[arm].angles + upright[arm].angles) * 0.5;
        assert!((half[arm].angles - middle).abs().max_element() < 1e-5);
        let stroke = swim_stroke::stroke(5.0);
        assert!((full[arm].angles - stroke.right_arm).abs().max_element() < 1e-5);
        assert!((full[leg].angles.x - stroke.left_leg).abs() < 1e-5);
    }

    #[test]
    fn a_swimmer_who_attacks_keeps_the_swing_on_top_of_the_stroke() {
        let model = mob_model("minecraft:player").unwrap();
        let arm = model.part_index("right_arm").unwrap();
        let wet = MobPose {
            limb_swing: 5.0,
            limb_amount: 0.8,
            swim: 1.0,
            swimming: true,
            swim_in_water: true,
            ..pose()
        };
        let mut idle = [Joint {
            pivot: Vec3::ZERO,
            angles: Vec3::ZERO,
        }; MAX_PARTS];
        let mut hitting = idle;
        pose_joints(&mut idle, model.parts, &wet, &wet);
        let swinging = MobPose { swing: 0.4, ..wet };
        pose_joints(&mut hitting, model.parts, &swinging, &swinging);
        assert_ne!(idle[arm].angles, hitting[arm].angles);
    }

    /// The swing progress of a record, exact where the recorded one is rounded to 4 decimals:
    /// it moves in sixths of a swing, one a tick, blended by the partial tick.
    fn swing(record: &serde_json::Value) -> f32 {
        let recorded = record["state"]["attackTime"].as_f64().unwrap();
        let partial = record["partial"].as_f64().unwrap();
        if recorded == 0.0 {
            return 0.0;
        }
        let exact = ((recorded * 6.0 - partial).round() + partial) / 6.0;
        assert!((exact - recorded).abs() < 1e-4, "{exact} {recorded}");
        exact as f32
    }

    /// Every part of every player model the real client drew while swimming, crawling and
    /// swinging, against ours for the same state (`1.21.11-model-pose`).
    #[test]
    fn player_parts_match_the_recorded_model_poses() {
        let model = mob_model("minecraft:player").unwrap();
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mako-difftest/traces/1.21.11-model-pose/"
        );
        let camera = Vec3::new(0.5, 5.62, 0.5);
        let mut compared = 0;
        let mut off = Vec::new();
        for name in ["swim", "swim_player", "swing_mobs", "own_walk_sneak"] {
            let text = std::fs::read_to_string(format!("{dir}{name}.json")).unwrap();
            let trace: serde_json::Value = serde_json::from_str(&text).unwrap();
            for tick in trace["ticks"].as_array().unwrap() {
                for record in tick["models"].as_array().unwrap() {
                    if record["model"] != "PlayerModel" {
                        continue;
                    }
                    let state = &record["state"];
                    let number = |key: &str| state[key].as_f64().unwrap() as f32;
                    let flag = |key: &str| state[key].as_bool().unwrap();
                    let pose = MobPose {
                        position: Vec3::new(number("x"), number("y"), number("z")) - camera,
                        body_yaw: number("bodyRot"),
                        head_yaw: number("yRot"),
                        head_pitch: number("xRot"),
                        limb_swing: number("walkAnimationPos"),
                        limb_amount: number("walkAnimationSpeed"),
                        age: number("ageInTicks"),
                        swing: swing(record),
                        swing_off_hand: state["attackArm"] == "LEFT",
                        holding: [
                            state["rightArmPose"] == "ITEM",
                            state["leftArmPose"] == "ITEM",
                        ],
                        sneaking: flag("isCrouching"),
                        swim: number("swimAmount"),
                        swimming: flag("isVisuallySwimming"),
                        swim_in_water: flag("isInWater"),
                        ..pose()
                    };
                    let mut joints = [Joint {
                        pivot: Vec3::ZERO,
                        angles: Vec3::ZERO,
                    }; MAX_PARTS];
                    for (joint, part) in joints.iter_mut().zip(model.parts) {
                        joint.pivot = Vec3::from(part.pivot);
                        joint.angles = Vec3::from(part.angles);
                    }
                    pose_joints(&mut joints, model.parts, &pose, &pose);
                    let at = format!("{name} tick {} id {}", tick["tick"], record["id"]);
                    for part in [
                        "head",
                        "body",
                        "right_arm",
                        "left_arm",
                        "right_leg",
                        "left_leg",
                    ] {
                        let joint = joints[model.part_index(part).unwrap()];
                        // A part the record leaves out is all zeros.
                        let real: Vec<f32> = (0..6)
                            .map(|i| record["parts"][part][i].as_f64().unwrap_or(0.0) as f32)
                            .collect();
                        let pivot = (joint.pivot - Vec3::from_slice(&real[..3])).abs();
                        let angles = (joint.angles - Vec3::from_slice(&real[3..]))
                            .to_array()
                            .map(|a| (a + PI).rem_euclid(TAU) - PI);
                        if pivot.max_element() > 1e-3 || angles.iter().any(|a| a.abs() > 1e-3) {
                            off.push(format!(
                                "{at} {part}: ours {:?} {:?}, real {real:?}",
                                joint.pivot, joint.angles
                            ));
                        }
                    }
                    let mut quads = Vec::new();
                    let mut mats = [Mat4::IDENTITY; MAX_PARTS];
                    model.quads_and_parts(&pose, &mut quads, &mut mats);
                    let body = model.part_index("body").unwrap();
                    let ours = mats[body] * joints[body].matrix().inverse();
                    let real: Vec<f32> = (0..16)
                        .map(|i| record["matrix"][i].as_f64().unwrap() as f32)
                        .collect();
                    // The third person camera moves with the player, so only the turn and scale of
                    // that recording can be checked.
                    let still = |mut m: Mat4| {
                        if name == "own_walk_sneak" {
                            m.w_axis = glam::Vec4::W;
                        }
                        m
                    };
                    if !still(ours).abs_diff_eq(still(Mat4::from_cols_slice(&real)), 1e-3) {
                        off.push(format!("{at} matrix: ours {ours:?}, real {real:?}"));
                    }
                    compared += 1;
                }
            }
        }
        assert!(compared > 500, "{compared}");
        assert!(
            off.is_empty(),
            "{} of {compared} differ: {:#?}",
            off.len(),
            &off[..off.len().min(12)]
        );
    }

    /// The matrix each player model was drawn at while gliding in the real client
    /// (`1.21.11-model-pose`): others at rest from a fixed camera, and the own body in flight,
    /// whose camera moves, so only its turn is compared.
    #[test]
    fn a_glider_leans_and_rolls_like_the_recorded_models() {
        let model = mob_model("minecraft:player").unwrap();
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mako-difftest/traces/1.21.11-model-pose/"
        );
        let load = |name: &str| -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(format!("{dir}{name}.json")).unwrap())
                .unwrap()
        };
        let others = load("glide");
        let own = load("own_glide_records");
        let number = |value: &serde_json::Value| value.as_f64().unwrap() as f32;
        let records = others["ticks"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|tick| tick["models"].as_array().unwrap())
            .filter(|record| record["state"]["isFallFlying"] == true)
            .map(|record| (record, false))
            .chain(own["records"].as_array().unwrap().iter().map(|r| (r, true)));
        let mut compared = 0;
        for (record, own) in records {
            let state = &record["state"];
            let ticks = number(&state["fallFlyingTimeInTicks"]);
            let pose = MobPose {
                position: Vec3::new(
                    number(&state["x"]),
                    number(&state["y"]),
                    number(&state["z"]),
                ) - Vec3::new(0.5, 5.62, 0.5),
                body_yaw: number(&state["bodyRot"]),
                head_pitch: number(&state["xRot"]),
                gliding: true,
                glide_lean: (ticks * ticks / 100.0).min(1.0),
                glide_roll: if own {
                    number(&state["flyingYRot"])
                } else {
                    0.0
                },
                ..MobPose::default()
            };
            let mut quads = Vec::new();
            let mut mats = [Mat4::IDENTITY; MAX_PARTS];
            model.quads_and_parts(&pose, &mut quads, &mut mats);
            let body = model.part_index("body").unwrap();
            let ours = mats[body] * swim_joints(&pose)[body].matrix().inverse();
            let values: [f32; 16] = std::array::from_fn(|i| number(&record["matrix"][i]));
            let real = Mat4::from_cols_array(&values);
            // The first ticks of a flight move too fast between frames to compare.
            if ticks < 10.0 && !own {
                continue;
            }
            let columns = if own { 3 } else { 4 };
            for i in 0..columns {
                assert!(
                    ours.col(i).abs_diff_eq(real.col(i), 2e-2),
                    "{own} {ticks} column {i}: ours {ours:?}, real {real:?}"
                );
            }
            compared += 1;
        }
        assert!(compared > 100, "{compared}");
    }

    /// The arms, legs and head of the undead the real client drew, idle, walking, attacking
    /// and swinging (`1.21.11-model-pose`).
    #[test]
    fn undead_parts_match_the_recorded_model_poses() {
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mako-difftest/traces/1.21.11-model-pose/"
        );
        let mut compared = 0;
        let mut off = Vec::new();
        for name in ["swing_mobs", "undead_arms"] {
            let text = std::fs::read_to_string(format!("{dir}{name}.json")).unwrap();
            let trace: serde_json::Value = serde_json::from_str(&text).unwrap();
            for tick in trace["ticks"].as_array().unwrap() {
                for record in tick["models"].as_array().unwrap() {
                    let Some(model) = mob_model(record["type"].as_str().unwrap()) else {
                        continue;
                    };
                    if record["model"] == "PlayerModel" {
                        continue;
                    }
                    let state = &record["state"];
                    let number = |key: &str| state[key].as_f64().unwrap() as f32;
                    let flag = |key: &str| state[key].as_bool().unwrap_or(false);
                    let camera = Vec3::new(0.5, 5.62, 0.5);
                    let pose = MobPose {
                        position: Vec3::new(number("x"), number("y"), number("z")) - camera,
                        body_yaw: number("bodyRot"),
                        head_yaw: number("yRot"),
                        head_pitch: number("xRot"),
                        limb_swing: number("walkAnimationPos"),
                        limb_amount: number("walkAnimationSpeed"),
                        age: number("ageInTicks"),
                        swing: swing(record),
                        swing_off_hand: state["attackArm"] == "LEFT" && swing(record) > 0.0,
                        holding: [
                            state["rightArmPose"] == "ITEM"
                                || flag("isHoldingBow")
                                || state["armPose"] == "ATTACKING_WITH_MELEE_WEAPON",
                            state["leftArmPose"] == "ITEM",
                        ],
                        aggressive: flag("isAggressive")
                            || state["armPose"] == "ATTACKING_WITH_MELEE_WEAPON",
                        bow: flag("isHoldingBow"),
                        ..pose()
                    };
                    let mut joints = [Joint {
                        pivot: Vec3::ZERO,
                        angles: Vec3::ZERO,
                    }; MAX_PARTS];
                    for (joint, part) in joints.iter_mut().zip(model.parts) {
                        joint.pivot = Vec3::from(part.pivot);
                        joint.angles = Vec3::from(part.angles);
                    }
                    pose_joints(&mut joints, model.parts, &pose, &pose);
                    for part in [
                        "head",
                        "body",
                        "right_arm",
                        "left_arm",
                        "right_leg",
                        "left_leg",
                    ] {
                        let joint = joints[model.part_index(part).unwrap()];
                        let real: Vec<f32> = (0..6)
                            .map(|i| record["parts"][part][i].as_f64().unwrap_or(0.0) as f32)
                            .collect();
                        let present = !record["parts"][part].is_null();
                        let pivot = (joint.pivot - Vec3::from_slice(&real[..3])).abs();
                        let angles = (joint.angles - Vec3::from_slice(&real[3..]))
                            .to_array()
                            .map(|a| (a + PI).rem_euclid(TAU) - PI);
                        if present
                            && (pivot.max_element() > 1e-3 || angles.iter().any(|a| a.abs() > 2e-3))
                        {
                            off.push(format!(
                                "{} tick {} {part}: ours {:?} {:?}, real {real:?}",
                                record["type"], tick["tick"], joint.pivot, joint.angles
                            ));
                        }
                    }
                    let mut quads = Vec::new();
                    let mut mats = [Mat4::IDENTITY; MAX_PARTS];
                    model.quads_and_parts(&pose, &mut quads, &mut mats);
                    let body = model.part_index("body").unwrap();
                    let ours = mats[body] * joints[body].matrix().inverse();
                    let real: Vec<f32> = (0..16)
                        .map(|i| record["matrix"][i].as_f64().unwrap() as f32)
                        .collect();
                    // The real client scales husks and wither skeletons inside the model, about
                    // the feet, so its recorded matrix leaves the scale out.
                    let scale = match record["type"].as_str() {
                        Some("minecraft:husk") => 1.0625,
                        Some("minecraft:zombie_villager") => 0.9375,
                        Some("minecraft:wither_skeleton") => 1.2,
                        _ => 1.0,
                    };
                    let real = Mat4::from_cols_slice(&real)
                        * Mat4::from_translation(Vec3::Y * 1.501 * (1.0 - scale))
                        * Mat4::from_scale(Vec3::splat(scale));
                    // The zombies knock the recording player about, so there the camera is
                    // not where the test takes it to be and the translation says nothing.
                    let still = |mut m: Mat4| {
                        if name == "undead_arms" {
                            m.w_axis = glam::Vec4::W;
                        }
                        m
                    };
                    if !still(ours).abs_diff_eq(still(real), 2e-3) {
                        off.push(format!(
                            "{} tick {} matrix: ours {ours:?}, real {real:?}",
                            record["type"], tick["tick"]
                        ));
                    }
                    compared += 1;
                }
            }
        }
        assert!(compared > 500, "{compared}");
        assert!(
            off.is_empty(),
            "{} of {compared} differ: {:#?}",
            off.len(),
            &off[..off.len().min(20)]
        );
    }

    /// The real client's sleeping player, in beds facing south and east.
    #[test]
    fn a_sleeper_lies_in_the_bed_like_the_recorded_model() {
        let model = mob_model("minecraft:player").unwrap();
        let dir = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../mako-difftest/traces/1.21.11-model-pose/"
        );
        for (name, bed, camera) in [
            ("sleep_south", 0.0, Vec3::new(0.5, 5.0625, 2.5)),
            ("sleep_east", 270.0, Vec3::new(2.5, 5.0625, 0.5)),
        ] {
            let text = std::fs::read_to_string(format!("{dir}{name}.json")).unwrap();
            let trace: serde_json::Value = serde_json::from_str(&text).unwrap();
            let ticks = trace["ticks"].as_array().unwrap();
            assert!(ticks.len() > 10);
            for tick in ticks {
                let record = &tick["models"][0];
                let state = &record["state"];
                let number = |key: &str| state[key].as_f64().unwrap() as f32;
                let pose = MobPose {
                    position: Vec3::new(number("x"), number("y"), number("z")) - camera,
                    lying: Some(bed),
                    ..pose()
                };
                let mut quads = Vec::new();
                let mut mats = [Mat4::IDENTITY; MAX_PARTS];
                model.quads_and_parts(&pose, &mut quads, &mut mats);
                let body = model.part_index("body").unwrap();
                let real: Vec<f32> = (0..16)
                    .map(|i| record["matrix"][i].as_f64().unwrap() as f32)
                    .collect();
                assert!(
                    mats[body].abs_diff_eq(Mat4::from_cols_slice(&real), 1e-3),
                    "{name} {}: {:?} {real:?}",
                    tick["tick"],
                    mats[body]
                );
            }
        }
    }

    #[test]
    fn a_swing_lowers_held_out_zombie_arms() {
        let model = mob_model("minecraft:drowned").unwrap();
        let arm_x = |swing: f32| {
            let mut joints = [Joint {
                pivot: Vec3::ZERO,
                angles: Vec3::ZERO,
            }; MAX_PARTS];
            let pose = MobPose { swing, ..pose() };
            animate(&mut joints, model.parts, &pose);
            joints[model.part_index("right_arm").unwrap()].angles.x
        };
        assert!(arm_x(0.5) > arm_x(0.0) + 0.7);
    }

    #[test]
    fn slim_player_arms_are_three_wide_and_accessories_follow_their_bits() {
        assert_eq!(PLAYER_ARM_R[0].size[0], 4.0);
        assert_eq!(PLAYER_SLIM_ARM_R[0].size[0], 3.0);
        assert_eq!(PLAYER_SLIM_ARM_L[1].size[0], 3.0);
        assert_eq!(
            mob_model("minecraft:player").unwrap().quad_count(),
            mob_model("minecraft:player_slim").unwrap().quad_count()
        );
        let count = |accessories: u8| {
            let model = mob_model("minecraft:player").unwrap();
            let mut quads = Vec::new();
            let mut mats = [Mat4::IDENTITY; MAX_PARTS];
            let pose = MobPose {
                accessories,
                ..pose()
            };
            model.quads_and_parts(&pose, &mut quads, &mut mats);
            let named = |n: &str| quads.iter().filter(|quad| quad.part == n).count();
            (named("cloak"), named("left_wing"))
        };
        assert_eq!(count(0), (0, 0));
        assert!(count(1).0 > 0 && count(1).1 == 0);
        assert!(count(2).0 == 0 && count(2).1 > 0);
    }

    #[test]
    fn a_cape_swung_for_a_step_to_the_right_trails_to_the_left() {
        let pose = MobPose {
            accessories: 1,
            cape: [0.0, 0.3],
            ..pose()
        };
        let mut quads = Vec::new();
        mob_model("minecraft:player")
            .unwrap()
            .quads_into(&pose, &mut quads);
        let cloak = quads.iter().filter(|q| q.part == "cloak");
        let xs: Vec<f32> = cloak
            .flat_map(|q| q.corners)
            .map(|c| c.x - pose.position.x)
            .collect();
        let middle = xs.iter().sum::<f32>() / xs.len() as f32;
        // Yaw 0 faces +Z, so the left side is +X.
        assert!(middle > 0.05, "{middle}");
    }

    #[test]
    fn a_capes_hem_hangs_behind_the_back_and_further_when_crouching() {
        let hem = |sneaking: bool| {
            let pose = MobPose {
                accessories: 1,
                sneaking,
                ..pose()
            };
            let mut quads = Vec::new();
            mob_model("minecraft:player")
                .unwrap()
                .quads_into(&pose, &mut quads);
            let cloak = quads.iter().filter(|q| q.part == "cloak");
            let lowest = cloak
                .flat_map(|q| q.corners)
                .map(|c| c - pose.position)
                .min_by(|a, b| a.y.total_cmp(&b.y))
                .unwrap();
            // Yaw 0 faces +Z, so behind is -Z.
            -lowest.z
        };
        assert!(hem(false) > 0.15, "{}", hem(false));
        assert!(hem(true) > hem(false) + 0.2);
    }

    #[test]
    fn swim_lean_turns_the_body_by_the_amount_toward_flat_or_along_the_look() {
        let lean = |swim: f32, in_water: bool, pitch: f32| {
            let pose = MobPose {
                swim,
                swimming: false,
                swim_in_water: in_water,
                head_pitch: pitch,
                ..MobPose::default()
            };
            swim_lean(&pose).transform_vector3(Vec3::Y)
        };
        // Upright with no lean; crawling on land lies flat; half the amount is half the angle.
        assert!((lean(0.0, false, 30.0) - Vec3::Y).length() < 1e-6);
        assert!((lean(1.0, false, 30.0) - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-6);
        let half = (-45.0f32).to_radians();
        assert!((lean(0.5, false, 0.0) - Vec3::new(0.0, half.cos(), half.sin())).length() < 1e-6);
        // In water the body follows the pitch: 90 + 40 degrees past upright at pitch 40.
        let angle = (-130.0f32).to_radians();
        assert!((lean(1.0, true, 40.0) - Vec3::new(0.0, angle.cos(), angle.sin())).length() < 1e-6);
    }

    #[test]
    fn a_crouching_player_leans_the_body_forward_and_the_legs_back() {
        let player = mob_model("minecraft:player").unwrap();
        let mut quads = Vec::new();
        let mut standing = [Mat4::IDENTITY; MAX_PARTS];
        let mut crouching = [Mat4::IDENTITY; MAX_PARTS];
        player.quads_and_parts(&pose(), &mut quads, &mut standing);
        let mut bent = pose();
        bent.sneaking = true;
        player.quads_and_parts(&bent, &mut quads, &mut crouching);
        let body = player.part_index("body").unwrap();
        let leg = player.part_index("right_leg").unwrap();
        assert_ne!(standing[body], crouching[body]);
        assert_ne!(standing[leg], crouching[leg]);
    }

    #[test]
    fn texture_paths_are_loadable_entity_textures() {
        for model in &MOB_MODELS {
            let paths = std::iter::once(model.texture).chain(model.overlay_texture);
            for path in paths {
                assert!(
                    path.starts_with("assets/minecraft/textures/entity/") && path.ends_with(".png"),
                    "{}: {path}",
                    model.name
                );
            }
            assert!(model.tex_size[0] > 0 && model.tex_size[1] > 0);
        }
    }

    #[test]
    fn a_vex_flaps_its_wings_on_the_ground_with_a_period_of_eight_ticks() {
        let model = mob_model("minecraft:vex").unwrap();
        let at = |age: f32| {
            let pose = MobPose {
                age,
                on_ground: true,
                ..MobPose::default()
            };
            let mut quads = Vec::new();
            model.quads_and_parts(&pose, &mut quads, &mut [Mat4::IDENTITY; MAX_PARTS]);
            quads
                .iter()
                .filter(|q| q.part.ends_with("_wing"))
                .map(|q| q.corners[0])
                .collect::<Vec<_>>()
        };
        assert_ne!(at(0.0), at(2.0));
        let (a, b) = (at(1.0), at(1.0 + std::f32::consts::TAU / VEX_WING_RATE));
        assert!(a.iter().zip(&b).all(|(p, q)| p.distance(*q) < 1e-3));
    }

    #[test]
    fn the_guardian_tail_wags_and_the_creaking_arms_are_long() {
        let guardian = mob_model("minecraft:guardian").unwrap();
        let tip = |age: f32| {
            let pose = MobPose {
                age,
                ..MobPose::default()
            };
            let mut quads = Vec::new();
            guardian.quads_and_parts(&pose, &mut quads, &mut [Mat4::IDENTITY; MAX_PARTS]);
            quads.iter().find(|q| q.part == "fin").unwrap().corners[0].x
        };
        assert!((tip(0.0) - tip(0.8)).abs() > 0.01);
        assert_eq!(CREAKING_ARM_L[0].size[1], 24.0);
        assert_eq!(CREAKING_ARM_R[0].size[1], 24.0);
    }

    #[test]
    fn breeze_wind_is_drawn_as_translucent_overlay_quads() {
        let model = mob_model("minecraft:breeze").unwrap();
        let mut quads = Vec::new();
        model.quads_and_parts(
            &MobPose::default(),
            &mut quads,
            &mut [Mat4::IDENTITY; MAX_PARTS],
        );
        let wind = quads.iter().filter(|q| q.overlay && q.translucent).count();
        assert_eq!(wind, 20 * 6, "twenty flat panels, six faces each");
        assert!(quads.iter().any(|q| !q.overlay));
    }

    #[test]
    fn resolver_hit_and_miss() {
        assert!(mob_model("minecraft:zombie").is_some());
        assert!(mob_model("zombie").is_some());
        assert!(mob_model("minecraft:player").is_some());
        assert_eq!(
            mob_model("minecraft:zombie").unwrap().name,
            "minecraft:zombie"
        );
        assert!(mob_model("minecraft:ender_dragon").is_none());
        assert!(mob_model("ender_dragon").is_none());
        assert!(mob_model("notamod:zombie").is_none());
        assert!(mob_model("").is_none());
    }

    #[test]
    fn armour_hangs_on_humanoid_parts_and_sits_outside_the_body() {
        let player = mob_model("minecraft:player").unwrap();
        let pose = MobPose::default();
        let mut body = Vec::new();
        let mut mats = [Mat4::IDENTITY; MAX_PARTS];
        player.quads_and_parts(&pose, &mut body, &mut mats);
        let mut armour = Vec::new();
        for (piece, cubes) in [
            (ArmourPiece::Feet, 2),
            (ArmourPiece::Legs, 3),
            (ArmourPiece::Chest, 3),
            (ArmourPiece::Head, 1),
        ] {
            assert!(player.armour_quads(&mats, piece, 0.0, &mut armour));
            assert_eq!(armour.len(), cubes * 6, "{piece:?}");
        }
        // The helmet is the 8 pixel head inflated by one pixel on each side
        // (and so half a pixel outside the player's 0.5 hat layer).
        let width = |quads: &[MobQuad]| {
            let xs = quads.iter().flat_map(|q| q.corners.map(|c| c.x));
            let (lo, hi) = xs.fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
            hi - lo
        };
        player.armour_quads(&mats, ArmourPiece::Head, 0.0, &mut armour);
        let helmet = width(&armour);
        assert!(
            (helmet - 10.0 * PIXEL * player.scale).abs() < 1e-4,
            "{helmet}"
        );
        let head: Vec<MobQuad> = body.iter().filter(|q| q.part == "head").copied().collect();
        assert!(helmet > width(&head));
        // A creeper has no arms, so it wears no chestplate.
        let creeper = mob_model("minecraft:creeper").unwrap();
        creeper.quads_and_parts(&pose, &mut body, &mut mats);
        assert!(!creeper.armour_quads(&mats, ArmourPiece::Chest, 0.0, &mut armour));
        assert!(mob_model("minecraft:zombie").unwrap().armour_quads(
            &mats,
            ArmourPiece::Head,
            0.0,
            &mut armour
        ));
    }

    #[test]
    fn enderman_legs_start_at_the_hip_and_arms_above_the_shoulder() {
        let parts = mob_model("minecraft:enderman").unwrap().parts;
        let origin = |name: &str| {
            parts
                .iter()
                .find(|part| part.name == name)
                .map(|part| part.cubes[0].origin)
        };
        for arm in ["right_arm", "left_arm"] {
            assert_eq!(origin(arm), Some([-1.0, -2.0, -1.0]), "{arm}");
        }
        for leg in ["right_leg", "left_leg"] {
            assert_eq!(origin(leg), Some([-1.0, 0.0, -1.0]), "{leg}");
        }
    }

    #[test]
    fn texture_paths() {
        let m = mob_model("minecraft:zombie").unwrap();
        assert_eq!(
            m.texture,
            "assets/minecraft/textures/entity/zombie/zombie.png"
        );
        assert_eq!(m.tex_size, [64, 64]);
        let pig = mob_model("minecraft:pig").unwrap();
        assert!(pig.texture.ends_with("entity/pig/temperate_pig.png"));
        let cow = mob_model("minecraft:cow").unwrap();
        assert!(cow.texture.ends_with("entity/cow/temperate_cow.png"));
        let golem = mob_model("minecraft:iron_golem").unwrap();
        assert!(golem.texture.ends_with("entity/iron_golem/iron_golem.png"));
        assert_eq!(golem.tex_size, [128, 128]);
        let sheep = mob_model("minecraft:sheep").unwrap();
        assert_eq!(
            sheep.overlay_texture,
            Some("assets/minecraft/textures/entity/sheep/sheep_wool.png")
        );
    }

    #[test]
    fn quad_counts() {
        assert_eq!(
            mob_model("minecraft:zombie").unwrap().quads(&pose()).len(),
            36
        );
        assert_eq!(
            mob_model("minecraft:skeleton")
                .unwrap()
                .quads(&pose())
                .len(),
            36
        );
        assert_eq!(
            mob_model("minecraft:creeper").unwrap().quads(&pose()).len(),
            36
        );
        assert_eq!(
            mob_model("minecraft:spider").unwrap().quads(&pose()).len(),
            66
        );
        assert_eq!(
            mob_model("minecraft:enderman")
                .unwrap()
                .quads(&pose())
                .len(),
            42
        );
        assert_eq!(mob_model("minecraft:pig").unwrap().quads(&pose()).len(), 42);
        assert_eq!(mob_model("minecraft:cow").unwrap().quads(&pose()).len(), 60);
        assert_eq!(
            mob_model("minecraft:sheep").unwrap().quads(&pose()).len(),
            72
        );
        assert_eq!(
            mob_model("minecraft:chicken").unwrap().quads(&pose()).len(),
            48
        );
        assert_eq!(
            mob_model("minecraft:wolf").unwrap().quads(&pose()).len(),
            66
        );
        assert_eq!(
            mob_model("minecraft:villager")
                .unwrap()
                .quads(&pose())
                .len(),
            54
        );
        assert_eq!(
            mob_model("minecraft:witch").unwrap().quads(&pose()).len(),
            84
        );
        assert_eq!(
            mob_model("minecraft:iron_golem")
                .unwrap()
                .quads(&pose())
                .len(),
            48
        );
        assert_eq!(
            mob_model("minecraft:player").unwrap().quads(&pose()).len(),
            72
        );
        assert_eq!(
            mob_model("minecraft:mannequin")
                .unwrap()
                .quads(&pose())
                .len(),
            72
        );
        assert_eq!(
            mob_model("minecraft:slime").unwrap().quads(&pose()).len(),
            30
        );
        assert_eq!(
            mob_model("minecraft:armor_stand")
                .unwrap()
                .quads(&pose())
                .len(),
            48
        );
        let mut with_arms = pose();
        with_arms.show_arms = true;
        assert_eq!(
            mob_model("minecraft:armor_stand")
                .unwrap()
                .quads(&with_arms)
                .len(),
            60
        );
        assert_eq!(mob_model("minecraft:zombie").unwrap().quad_count(), 36);
    }

    #[test]
    fn slime_has_opaque_inner_parts_and_translucent_outer_cube_and_scales_by_size() {
        let slime = mob_model("minecraft:slime").unwrap();
        let small = slime.quads(&pose());
        let opaque = small.iter().filter(|q| !q.translucent).count();
        let outer = small.iter().filter(|q| q.translucent).count();
        assert_eq!(opaque, 24);
        assert_eq!(outer, 6);
        let mut big_pose = pose();
        big_pose.scale = 2.0;
        let big = slime.quads(&big_pose);
        let min_y = |quads: &[MobQuad]| {
            quads
                .iter()
                .flat_map(|q| q.corners.map(|c| c.y))
                .fold(f32::MAX, f32::min)
        };
        let max_y = |quads: &[MobQuad]| {
            quads
                .iter()
                .flat_map(|q| q.corners.map(|c| c.y))
                .fold(f32::MIN, f32::max)
        };
        let lift = MODEL_LIFT - 24.0 * PIXEL;
        assert!((min_y(&small) - (64.0 + lift)).abs() < 1e-4);
        assert!((max_y(&small) - (64.0 + lift + 0.5)).abs() < 1e-4);
        assert!((min_y(&big) - (64.0 + lift * 2.0)).abs() < 1e-4);
        assert!((max_y(&big) - (64.0 + (lift + 0.5) * 2.0)).abs() < 1e-4);
    }

    #[test]
    fn baby_husk_scales_body_to_half_and_head_to_three_quarters() {
        let husk = mob_model("minecraft:husk").unwrap();
        let adult = husk.quads(&pose());
        let mut baby_pose = pose();
        baby_pose.baby = true;
        let baby = husk.quads(&baby_pose);
        let height = |quads: &[MobQuad], part: &str| {
            let ys: Vec<f32> = quads
                .iter()
                .filter(|q| q.part == part)
                .flat_map(|q| q.corners.map(|c| c.y))
                .collect();
            let lo = ys.iter().copied().fold(f32::MAX, f32::min);
            let hi = ys.iter().copied().fold(f32::MIN, f32::max);
            (lo, hi, hi - lo)
        };
        let (_, _, adult_head_h) = height(&adult, "head");
        let (baby_head_lo, baby_head_hi, baby_head_h) = height(&baby, "head");
        let (_, baby_body_hi, baby_body_h) = height(&baby, "body");
        let (_, _, adult_body_h) = height(&adult, "body");
        assert!((baby_head_h / adult_head_h - 0.75).abs() < 1e-4);
        assert!((baby_body_h / adult_body_h - 0.5).abs() < 1e-4);
        assert!((baby_head_lo - baby_body_hi).abs() < 1e-4);
        assert!((baby_head_hi - (64.0 + (MODEL_LIFT - 6.0 * PIXEL) * husk.scale)).abs() < 1e-4);
    }

    #[test]
    fn armor_stand_toggles_arms_and_base_plate_and_wears_armour() {
        let stand = mob_model("minecraft:armor_stand").unwrap();
        let mut quads = Vec::new();
        let mut mats = [Mat4::IDENTITY; MAX_PARTS];
        stand.quads_and_parts(&pose(), &mut quads, &mut mats);
        assert!(!quads.iter().any(|q| q.part == "right_arm"));
        assert!(quads.iter().any(|q| q.part == "base_plate"));
        let mut no_plate = pose();
        no_plate.show_base_plate = false;
        no_plate.show_arms = true;
        stand.quads_and_parts(&no_plate, &mut quads, &mut mats);
        assert!(quads.iter().any(|q| q.part == "right_arm"));
        assert!(!quads.iter().any(|q| q.part == "base_plate"));
        let mut armour = Vec::new();
        assert!(stand.armour_quads(&mats, ArmourPiece::Chest, 0.0, &mut armour));
        assert_eq!(armour.len(), 18);
    }

    #[test]
    fn villager_layers_cover_head_hat_brim_body_arms_and_legs() {
        let villager = mob_model("minecraft:villager").unwrap();
        let mut quads = Vec::new();
        let mut mats = [Mat4::IDENTITY; MAX_PARTS];
        villager.quads_and_parts(&pose(), &mut quads, &mut mats);
        let mut layer = Vec::new();
        villager_layer_quads(&mats, 0.02, &mut layer);
        assert_eq!(layer.len(), 10 * 6);
    }

    #[test]
    fn zombie_head_uv_and_size() {
        let m = mob_model("minecraft:zombie").unwrap();
        let head = &m.parts[usize::from(BIPED_HEAD)];
        assert_eq!(head.name, "head");
        assert_eq!(head.cubes[0].origin, [-4.0, -8.0, -4.0]);
        assert_eq!(head.cubes[0].size, [8.0, 8.0, 8.0]);
        assert_eq!(head.cubes[0].uv, [0.0, 0.0]);
        let quads = m.quads(&pose());
        let front = quads[0];
        assert_eq!(front.part, "head");
        assert!((front.normal - Vec3::Z).length() < 1e-4);
        assert_eq!(front.uvs[0], [8.0 / 64.0, 8.0 / 64.0]);
        assert_eq!(front.uvs[2], [16.0 / 64.0, 16.0 / 64.0]);
    }

    #[test]
    fn cow_muzzle_and_udder() {
        let m = mob_model("minecraft:cow").unwrap();
        let head = &m.parts[0];
        // The net in the texture is 16 texels wide: twice the width of 6 and twice the depth.
        assert_eq!(head.cubes[3].size, [6.0, 3.0, 2.0]);
        assert_eq!(head.cubes[3].uv, [0.0, 32.0]);
        let body = &m.parts[1];
        assert_eq!(body.cubes[0].size, [12.0, 18.0, 10.0]);
        assert_eq!(body.cubes[0].uv, [18.0, 4.0]);
        assert_eq!(body.cubes[1].uv, [52.0, 0.0]);
    }

    #[test]
    fn spider_parts_and_legs() {
        let m = mob_model("minecraft:spider").unwrap();
        assert_eq!(m.parts.len(), 11);
        let body = &m.parts[2];
        assert_eq!(body.cubes[0].size, [10.0, 8.0, 12.0]);
        assert_eq!(body.cubes[0].uv, [0.0, 12.0]);
        let leg = &m.parts[3];
        assert_eq!(leg.cubes[0].size, [16.0, 2.0, 2.0]);
        assert_eq!(leg.cubes[0].uv, [18.0, 0.0]);
    }

    #[test]
    fn posed_quads_are_finite_and_hit_world_position() {
        let moving = MobPose {
            limb_swing: 2.5,
            limb_amount: 0.8,
            head_yaw: 30.0,
            head_pitch: -10.0,
            age: 5.0,
            ..pose()
        };
        for m in &MOB_MODELS {
            for q in m.quads(&moving) {
                assert!(q.corners.iter().all(|c| c.is_finite()));
                // The breeze's wind addresses its own 128 x 128 texture in texels.
                if q.part.starts_with("wind_") {
                    continue;
                }
                assert!(
                    q.uvs
                        .iter()
                        .all(|uv| { uv[0] >= 0.0 && uv[0] <= 1.0 && uv[1] >= 0.0 && uv[1] <= 1.0 }),
                    "{} {:?}",
                    m.name,
                    q.uvs
                );
            }
        }
        let z = mob_model("minecraft:zombie").unwrap();
        let quads = z.quads(&pose());
        let near = quads
            .iter()
            .flat_map(|q| q.corners.iter())
            .map(|c| c.distance(moving.position))
            .fold(f32::MAX, f32::min);
        assert!(near < 3.0);
    }

    #[test]
    fn humanoid_attack_swing_lifts_the_swinging_arm_and_twists_the_body() {
        for name in [
            "minecraft:wither_skeleton",
            "minecraft:player",
            "minecraft:mannequin",
        ] {
            let model = mob_model(name).unwrap();
            let arm_pivot = |swing: f32, off: bool, mats: &mut [Mat4; MAX_PARTS]| {
                let pose = MobPose {
                    swing,
                    swing_off_hand: off,
                    ..pose()
                };
                let mut quads = Vec::new();
                model.quads_and_parts(&pose, &mut quads, mats);
                let right = model.part_index("right_arm").unwrap();
                let left = model.part_index("left_arm").unwrap();
                (
                    mats[right].transform_vector3(-Vec3::Y),
                    mats[left].transform_vector3(-Vec3::Y),
                )
            };
            let mut mats = [Mat4::IDENTITY; MAX_PARTS];
            let (rest_r, rest_l) = arm_pivot(0.0, false, &mut mats);
            let (mid_r, mid_l) = arm_pivot(0.5, false, &mut mats);
            assert!((mid_r - rest_r).length() > 0.3, "{name} right arm moves");
            assert!(
                (mid_l - rest_l).length() > 0.01,
                "{name} left arm follows the twist"
            );
            let (off_r, off_l) = arm_pivot(0.5, true, &mut mats);
            assert!(
                (off_l - rest_l).length() > 0.3,
                "{name} off hand swings the left arm"
            );
            assert!((off_r - rest_r).length() < (mid_r - rest_r).length());
            let (end_r, end_l) = arm_pivot(0.0, true, &mut mats);
            assert!((end_r - rest_r).length() < 1e-5 && (end_l - rest_l).length() < 1e-5);
        }
    }

    #[test]
    fn build_quads_by_name() {
        let quads = build_quads("minecraft:creeper", &pose()).unwrap();
        assert_eq!(quads.len(), 36);
        assert!(build_quads("minecraft:ender_dragon", &pose()).is_none());
    }
    #[test]
    fn hostile_models_resolve_and_stay_inside_the_part_limit() {
        for name in [
            "bogged",
            "parched",
            "zombie_villager",
            "zombified_piglin",
            "piglin",
            "piglin_brute",
            "hoglin",
            "zoglin",
            "pillager",
            "vindicator",
            "evoker",
            "illusioner",
            "vex",
            "blaze",
            "ghast",
            "guardian",
            "elder_guardian",
            "shulker",
            "warden",
            "breeze",
            "creaking",
            "endermite",
            "silverfish",
            "phantom",
            "ravager",
            "wither",
            "magma_cube",
        ] {
            let model = mob_model(name).unwrap_or_else(|| panic!("{name} has no model"));
            assert!(model.parts.len() <= MAX_PARTS, "{name}");
            for (i, part) in model.parts.iter().enumerate() {
                assert!(
                    part.parent == NO_PARENT || usize::from(part.parent) < i,
                    "{name} {}",
                    part.name
                );
            }
            assert!(!model.quads(&pose()).is_empty(), "{name}");
        }
    }
}
