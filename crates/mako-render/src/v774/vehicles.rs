//! Boats, chest boats, rafts and minecarts of 1.21.11, in the data-driven passive path of
//! [`super::passive_models`] (a texture per wood, drawn on demand from the jar).
//!
//! Box sizes and UVs follow the texture nets of the jar (`// net:` blocks: the nets were read off
//! the alpha of the textures); pivots, angles and the root offset are fitted to real frames
//! (`1.21.11-shots-vehicles`, see the checklist row).

use std::f32::consts::{FRAC_PI_2, PI};

use glam::{Mat4, Vec3};

use super::passive_models::{Layer, Layers, Look, PModel, PPart, SADDLE, model, pp};
use crate::mob_parts::{Cube, MAX_PARTS, c};
use crate::player_model::Joint;

const HALF_PI: f32 = FRAC_PI_2;

/// The woods of the boats, in the order of [`Look::variant`].
pub const WOODS: [&str; 10] = [
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
    "bamboo",
];

macro_rules! boat_tex {
    ($($w:literal),*) => {
        [$(concat!("assets/minecraft/textures/entity/boat/", $w, ".png")),*]
    };
}
macro_rules! chest_boat_tex {
    ($($w:literal),*) => {
        [$(concat!("assets/minecraft/textures/entity/chest_boat/", $w, ".png")),*]
    };
}

const BOAT_TEXTURES: [&str; 10] = boat_tex!(
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
    "bamboo"
);
const CHEST_BOAT_TEXTURES: [&str; 10] = chest_boat_tex!(
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
    "bamboo"
);
const MINECART_TEXTURE: &str = "assets/minecraft/textures/entity/minecart.png";

// net: boat/oak.png (128 x 64): bottom 62 x 19 at (0, 0), back 40 x 8 at (0, 19), front 36 x 8
// at (0, 27), the two sides 60 x 8 at (0, 35) and (0, 43), the paddle (handle 40 x 20, blade
// 16 x 13) at (62, 0) and at (62, 20).
const BOAT_BOTTOM: [Cube; 1] = [c([0.0, 0.0], [-14.0, -9.0, -3.0], [28.0, 16.0, 3.0])];
const BOAT_BACK: [Cube; 1] = [c([0.0, 19.0], [-13.0, -7.0, -1.0], [18.0, 6.0, 2.0])];
const BOAT_FRONT: [Cube; 1] = [c([0.0, 27.0], [-8.0, -7.0, -1.0], [16.0, 6.0, 2.0])];
const BOAT_RIGHT: [Cube; 1] = [c([0.0, 35.0], [-14.0, -7.0, -1.0], [28.0, 6.0, 2.0])];
const BOAT_LEFT: [Cube; 1] = [c([0.0, 43.0], [-14.0, -7.0, -1.0], [28.0, 6.0, 2.0])];
const PADDLE_LEFT: [Cube; 2] = [
    c([62.0, 0.0], [-1.0, 0.0, -5.0], [2.0, 2.0, 18.0]),
    c([62.0, 0.0], [0.001, -3.0, 8.0], [1.0, 6.0, 7.0]),
];
const PADDLE_RIGHT: [Cube; 2] = [
    c([62.0, 20.0], [-1.0, 0.0, -5.0], [2.0, 2.0, 18.0]),
    c([62.0, 20.0], [0.001, -3.0, 8.0], [1.0, 6.0, 7.0]),
];

// net: chest_boat/oak.png (128 x 128): the boat as above, the lid 48 x 17 at (0, 59), the lock
// 6 x 5 at (0, 59) and the chest body 48 x 20 at (0, 76).
const CHEST_BODY: [Cube; 1] = [c([0.0, 76.0], [0.0, 0.0, 0.0], [12.0, 8.0, 12.0])];
const CHEST_LID: [Cube; 1] = [c([0.0, 59.0], [0.0, 0.0, 0.0], [12.0, 5.0, 12.0])];
const CHEST_LOCK: [Cube; 1] = [c([0.0, 59.0], [0.0, 0.0, 0.0], [2.0, 4.0, 1.0])];

// net: boat/bamboo.png (128 x 64): both rafts layers at (0, 0) (64 x 24, 64 x 20), the paddles at
// (0, 24) and (40, 24).
const RAFT_LOWER: [Cube; 1] = [c([0.0, 0.0], [-14.0, -11.0, -4.0], [28.0, 20.0, 4.0])];
const RAFT_UPPER: [Cube; 1] = [c([0.0, 0.0], [-14.0, -9.0, -8.0], [28.0, 16.0, 4.0])];
const RAFT_PADDLE_LEFT: [Cube; 2] = [
    c([0.0, 24.0], [-1.0, 0.0, -5.0], [2.0, 2.0, 18.0]),
    c([0.0, 24.0], [0.001, -3.0, 8.0], [1.0, 6.0, 7.0]),
];
const RAFT_PADDLE_RIGHT: [Cube; 2] = [
    c([40.0, 24.0], [-1.0, 0.0, -5.0], [2.0, 2.0, 18.0]),
    c([40.0, 24.0], [0.001, -3.0, 8.0], [1.0, 6.0, 7.0]),
];

// net: minecart.png (64 x 32): the floor 44 x 18 at (0, 10), the four walls 36 x 10 at (0, 0).
const CART_FLOOR: [Cube; 1] = [c([0.0, 10.0], [-10.0, -8.0, -1.0], [20.0, 16.0, 2.0])];
const CART_WALL_SIDE: [Cube; 1] = [c([0.0, 0.0], [-8.0, -9.0, -1.0], [16.0, 8.0, 2.0])];

pub const LEFT_PADDLE: usize = 5;
pub const RIGHT_PADDLE: usize = 6;

static BOAT_PARTS: [PPart; 7] = [
    pp("bottom", &BOAT_BOTTOM, [0.0, 3.0, 1.0]).rot(HALF_PI, 0.0, 0.0),
    pp("back", &BOAT_BACK, [-15.0, 4.0, 4.0]).rot(0.0, 3.0 * HALF_PI, 0.0),
    pp("front", &BOAT_FRONT, [15.0, 4.0, 0.0]).rot(0.0, HALF_PI, 0.0),
    pp("right", &BOAT_RIGHT, [0.0, 4.0, -9.0]).rot(0.0, PI, 0.0),
    pp("left", &BOAT_LEFT, [0.0, 4.0, 9.0]),
    pp("left_paddle", &PADDLE_LEFT, [3.0, -5.0, 9.0]).rot(0.0, 0.0, PI / 16.0),
    pp("right_paddle", &PADDLE_RIGHT, [3.0, -5.0, -9.0]).rot(0.0, PI, PI / 16.0),
];

static CHEST_BOAT_PARTS: [PPart; 10] = [
    pp("bottom", &BOAT_BOTTOM, [0.0, 3.0, 1.0]).rot(HALF_PI, 0.0, 0.0),
    pp("back", &BOAT_BACK, [-15.0, 4.0, 4.0]).rot(0.0, 3.0 * HALF_PI, 0.0),
    pp("front", &BOAT_FRONT, [15.0, 4.0, 0.0]).rot(0.0, HALF_PI, 0.0),
    pp("right", &BOAT_RIGHT, [0.0, 4.0, -9.0]).rot(0.0, PI, 0.0),
    pp("left", &BOAT_LEFT, [0.0, 4.0, 9.0]),
    pp("left_paddle", &PADDLE_LEFT, [3.0, -5.0, 9.0]).rot(0.0, 0.0, PI / 16.0),
    pp("right_paddle", &PADDLE_RIGHT, [3.0, -5.0, -9.0]).rot(0.0, PI, PI / 16.0),
    pp("chest_body", &CHEST_BODY, [-2.0, -5.0, -6.0]).rot(0.0, -HALF_PI, 0.0),
    pp("chest_lid", &CHEST_LID, [-2.0, -9.0, -6.0]).rot(0.0, -HALF_PI, 0.0),
    pp("chest_lock", &CHEST_LOCK, [-1.0, -6.0, -1.0]).rot(0.0, -HALF_PI, 0.0),
];

static RAFT_PARTS: [PPart; 4] = [
    pp("lower", &RAFT_LOWER, [0.0, -2.1, 1.0]).rot(HALF_PI, 0.0, 0.0),
    pp("upper", &RAFT_UPPER, [0.0, -2.1, 1.0]).rot(HALF_PI, 0.0, 0.0),
    pp("left_paddle", &RAFT_PADDLE_LEFT, [3.0, -4.0, 9.0]).rot(0.0, 0.0, PI / 16.0),
    pp("right_paddle", &RAFT_PADDLE_RIGHT, [3.0, -4.0, -9.0]).rot(0.0, PI, PI / 16.0),
];

static CHEST_RAFT_PARTS: [PPart; 7] = [
    pp("lower", &RAFT_LOWER, [0.0, -2.1, 1.0]).rot(HALF_PI, 0.0, 0.0),
    pp("upper", &RAFT_UPPER, [0.0, -2.1, 1.0]).rot(HALF_PI, 0.0, 0.0),
    pp("left_paddle", &RAFT_PADDLE_LEFT, [3.0, -4.0, 9.0]).rot(0.0, 0.0, PI / 16.0),
    pp("right_paddle", &RAFT_PADDLE_RIGHT, [3.0, -4.0, -9.0]).rot(0.0, PI, PI / 16.0),
    pp("chest_body", &CHEST_BODY, [-2.0, -10.0, -6.0]).rot(0.0, -HALF_PI, 0.0),
    pp("chest_lid", &CHEST_LID, [-2.0, -14.0, -6.0]).rot(0.0, -HALF_PI, 0.0),
    pp("chest_lock", &CHEST_LOCK, [-1.0, -11.0, -1.0]).rot(0.0, -HALF_PI, 0.0),
];

static MINECART_PARTS: [PPart; 5] = [
    pp("floor", &CART_FLOOR, [0.0, 4.0, 0.0]).rot(HALF_PI, 0.0, 0.0),
    pp("back", &CART_WALL_SIDE, [-9.0, 4.0, 0.0]).rot(0.0, 3.0 * HALF_PI, 0.0),
    pp("front", &CART_WALL_SIDE, [9.0, 4.0, 0.0]).rot(0.0, HALF_PI, 0.0),
    pp("right", &CART_WALL_SIDE, [0.0, 4.0, -7.0]).rot(0.0, PI, 0.0),
    pp("left", &CART_WALL_SIDE, [0.0, 4.0, 7.0]),
];

// net: entity/chest/normal.png (64 x 64): the lid 56 x 19 at (0, 0) with the latch (6 x 5) in its
// corner, the body 56 x 24 at (0, 19). The chest is placed in the block space the cart carries.
const CHEST_TEXTURE: &str = "assets/minecraft/textures/entity/chest/normal.png";
// The chest stands as a block chest facing south (`pose_vehicle` turns it upright), but its
// faces are the entity model's: the net's first square is underneath, the second on top, the
// side strips run bottom to top and the last square is the front, with the latch.
const CART_CHEST_BODY: [Cube; 1] = [c([0.0, 19.0], [1.0, 0.0, 1.0], [14.0, 10.0, 14.0])];
const CART_CHEST_LID: [Cube; 1] = [c([0.0, 0.0], [1.0, 9.0, 1.0], [14.0, 5.0, 14.0])];
const CART_CHEST_LOCK: [Cube; 1] = [c([0.0, 0.0], [7.0, 7.0, 15.0], [2.0, 4.0, 1.0])];

static CHEST_MINECART_PARTS: [PPart; 8] = [
    pp("floor", &CART_FLOOR, [0.0, 4.0, 0.0]).rot(HALF_PI, 0.0, 0.0),
    pp("back", &CART_WALL_SIDE, [-9.0, 4.0, 0.0]).rot(0.0, 3.0 * HALF_PI, 0.0),
    pp("front", &CART_WALL_SIDE, [9.0, 4.0, 0.0]).rot(0.0, HALF_PI, 0.0),
    pp("right", &CART_WALL_SIDE, [0.0, 4.0, -7.0]).rot(0.0, PI, 0.0),
    pp("left", &CART_WALL_SIDE, [0.0, 4.0, 7.0]),
    pp("chest_body", &CART_CHEST_BODY, [0.0; 3]).mask(SADDLE),
    pp("chest_lid", &CART_CHEST_LID, [0.0; 3]).mask(SADDLE),
    pp("chest_lock", &CART_CHEST_LOCK, [0.0; 3]).mask(SADDLE),
];

fn chest_minecart_layers(_: &Look, out: &mut Layers) {
    out.push(Layer::base(MINECART_TEXTURE, [64, 32]));
    out.push(Layer::base(CHEST_TEXTURE, [64, 64]).on(SADDLE, 0.0));
}

fn boat_layers(look: &Look, out: &mut Layers) {
    let wood = usize::from(look.variant).min(WOODS.len() - 1);
    out.push(Layer::base(BOAT_TEXTURES[wood], [128, 64]));
}

fn chest_boat_layers(look: &Look, out: &mut Layers) {
    let wood = usize::from(look.variant).min(WOODS.len() - 1);
    out.push(Layer::base(CHEST_BOAT_TEXTURES[wood], [128, 128]));
}

fn minecart_layers(_: &Look, out: &mut Layers) {
    out.push(Layer::base(MINECART_TEXTURE, [64, 32]));
}

const fn vehicle(
    name: &'static str,
    parts: &'static [PPart],
    layers: fn(&Look, &mut Layers),
    shadow: f32,
) -> PModel {
    model(name, 1.0, parts, layers, shadow)
}

/// The kinds of vehicle model, in [`VEHICLE_MODELS`] order.
pub static VEHICLE_MODELS: [PModel; 6] = [
    vehicle("vehicle:boat", &BOAT_PARTS, boat_layers, BOAT_SHADOW),
    vehicle(
        "vehicle:chest_boat",
        &CHEST_BOAT_PARTS,
        chest_boat_layers,
        BOAT_SHADOW,
    ),
    vehicle("vehicle:raft", &RAFT_PARTS, boat_layers, BOAT_SHADOW),
    vehicle(
        "vehicle:chest_raft",
        &CHEST_RAFT_PARTS,
        chest_boat_layers,
        BOAT_SHADOW,
    ),
    vehicle(
        "vehicle:minecart",
        &MINECART_PARTS,
        minecart_layers,
        CART_SHADOW,
    ),
    vehicle(
        "vehicle:chest_minecart",
        &CHEST_MINECART_PARTS,
        chest_minecart_layers,
        CART_SHADOW,
    ),
];

/// The ground shadow radius of a boat and of a minecart.
const BOAT_SHADOW: f32 = 0.8;
const CART_SHADOW: f32 = 0.7;

/// The vehicle model of the entity type `name` and the wood index of its texture (0 for none).
pub fn vehicle_model(name: &str) -> Option<(&'static PModel, u8)> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if short == "minecart" {
        return Some((&VEHICLE_MODELS[4], 0));
    }
    if short == "chest_minecart" {
        return Some((&VEHICLE_MODELS[5], 0));
    }
    // The other minecarts carry their block as a baked model (the client draws it).
    if short.ends_with("_minecart") {
        return Some((&VEHICLE_MODELS[4], 0));
    }
    if let Some(wood) = short.strip_suffix("_chest_raft") {
        let i = WOODS.iter().position(|w| *w == wood)?;
        return Some((&VEHICLE_MODELS[3], i as u8));
    }
    if let Some(wood) = short.strip_suffix("_chest_boat") {
        let i = WOODS.iter().position(|w| *w == wood)?;
        return Some((&VEHICLE_MODELS[1], i as u8));
    }
    if let Some(wood) = short.strip_suffix("_raft") {
        let i = WOODS.iter().position(|w| *w == wood)?;
        return Some((&VEHICLE_MODELS[2], i as u8));
    }
    if let Some(wood) = short.strip_suffix("_boat") {
        let i = WOODS.iter().position(|w| *w == wood)?;
        return Some((&VEHICLE_MODELS[0], i as u8));
    }
    None
}

/// Whether `model` is one of [`VEHICLE_MODELS`].
pub fn is_vehicle(model: &PModel) -> bool {
    model.name.starts_with("vehicle:")
}

/// A vehicle as drawn: where, which way, and how far each paddle has rowed.
#[derive(Debug, Clone, Copy, Default)]
pub struct VehiclePose {
    pub position: Vec3,
    /// The entity's yaw in degrees.
    pub yaw: f32,
    /// The entity's pitch in degrees: a minecart on a slope leans with it.
    pub pitch: f32,
    /// The rowing time of the left and right paddle (radians), as the boat keeps it.
    pub rowing: [f32; 2],
    /// How far down a minecart carries its block, in sixteenths (6 unless the entity data says).
    pub offset: f32,
}

/// Where the block a minecart carries goes: the unit block (corner at the origin) is scaled to
/// three quarters, centred on the cart and turned a quarter.
pub fn content_matrix(pose: &VehiclePose) -> Mat4 {
    Mat4::from_translation(pose.position + Vec3::Y * 0.375)
        * Mat4::from_rotation_y((180.0 - pose.yaw).to_radians())
        * Mat4::from_rotation_z(-pose.pitch.to_radians())
        * Mat4::from_scale(Vec3::splat(0.75))
        * Mat4::from_translation(Vec3::new(-0.5, (pose.offset - 8.0) / 16.0, 0.5))
        * Mat4::from_rotation_y(HALF_PI)
}

/// The paddle angles at a rowing time: a swing forward and back with the blade turning in.
fn paddle_angles(time: f32, left: bool) -> [f32; 3] {
    let lerp = |from: f32, to: f32, t: f32| from + (to - from) * t.clamp(0.0, 1.0);
    let x = lerp(-PI / 3.0, -PI / 12.0, ((-time).sin() + 1.0) / 2.0);
    let y = lerp(-PI / 4.0, PI / 4.0, ((-time + 1.0).sin() + 1.0) / 2.0);
    [x, if left { y } else { PI - y }, PI / 16.0]
}

/// The opening of a boat's hull at the height of its rim, for a model posed by [`pose_vehicle`]:
/// water behind it must not show inside the boat. Rafts and minecarts have no hull.
pub fn hull_opening(model: &PModel, mats: &[Mat4; MAX_PARTS]) -> Option<[Vec3; 4]> {
    if !matches!(model.name, "vehicle:boat" | "vehicle:chest_boat") {
        return None;
    }
    let [x, y, z] = BOAT_BOTTOM[0].origin;
    let [width, length, _] = BOAT_BOTTOM[0].size;
    // In the bottom plate's frame: the walls end this far above the plate's underside.
    let rim = z + BOAT_BOTTOM[0].size[2] + BOAT_RIGHT[0].size[1];
    let at = |x: f32, y: f32| mats[0].transform_point3(Vec3::new(x, y, rim) / 16.0);
    Some([
        at(x, y),
        at(x + width, y),
        at(x + width, y + length),
        at(x, y + length),
    ])
}

/// The part matrices of `model` at `pose` (entity-relative like the quads of [`PModel::emit`]).
pub fn pose_vehicle(model: &PModel, pose: &VehiclePose, mats: &mut [Mat4; MAX_PARTS]) {
    let cart = model.name.ends_with("minecart");
    let mut root = Mat4::from_translation(pose.position + Vec3::Y * 0.375)
        * Mat4::from_rotation_y((180.0 - pose.yaw).to_radians());
    if cart {
        root *= Mat4::from_rotation_z(-pose.pitch.to_radians());
    }
    root *= Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0));
    if !cart {
        root *= Mat4::from_rotation_y(HALF_PI);
    }
    let content = content_matrix(pose)
        * Mat4::from_translation(Vec3::new(0.0, 1.0, 1.0))
        * Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0));
    for (i, part) in model.parts.iter().enumerate().take(MAX_PARTS) {
        if part.mask & SADDLE != 0 && cart {
            // Upright in the block space, latch towards the cart's west side as in the real
            // client (`1.21.11-shots-crystal/60_chest_minecart`).
            mats[i] = content
                * Mat4::from_translation(Vec3::new(0.0, 1.0, 1.0))
                * Mat4::from_scale(Vec3::new(1.0, -1.0, -1.0));
            continue;
        }
        let mut joint = Joint {
            pivot: Vec3::from(part.pivot),
            angles: Vec3::from(part.angles),
        };
        if part.name == "left_paddle" || part.name == "right_paddle" {
            let left = part.name == "left_paddle";
            joint.angles = Vec3::from(paddle_angles(pose.rowing[usize::from(!left)], left));
        }
        mats[i] = root * joint.matrix();
    }
}

/// The paddle angles of a boat that has not rowed yet.
pub fn paddle_rest(left: bool) -> [f32; 3] {
    paddle_angles(0.0, left)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chest_in_a_minecart_has_its_latch_to_the_west_and_the_top_square_up() {
        let (model, _) = vehicle_model("minecraft:chest_minecart").unwrap();
        let pose = VehiclePose {
            position: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            rowing: [0.0; 2],
            offset: 6.0,
        };
        let mut mats = [Mat4::IDENTITY; MAX_PARTS];
        pose_vehicle(model, &pose, &mut mats);
        let at = |name: &str, p: Vec3| {
            let i = model
                .parts
                .iter()
                .position(|part| part.name == name)
                .unwrap();
            mats[i].transform_point3(p / 16.0)
        };
        let lock = at("chest_lock", Vec3::new(8.0, 9.0, 15.5));
        let body = at("chest_body", Vec3::new(8.0, 5.0, 8.0));
        assert!(lock.x < body.x - 0.2, "west is -x: {lock} {body}");
        assert!((lock.z - body.z).abs() < 0.01, "{lock} {body}");
        // The lid's y1 face, which takes the second square of the net, is its top.
        let top = at("chest_lid", Vec3::new(8.0, 14.0, 8.0));
        let underside = at("chest_lid", Vec3::new(8.0, 9.0, 8.0));
        assert!(top.y > underside.y, "{top} {underside}");
    }

    #[test]
    fn the_hull_opening_lies_between_the_walls_at_their_top() {
        let pose = VehiclePose::default();
        let mut mats = [Mat4::IDENTITY; MAX_PARTS];
        for name in ["minecraft:oak_boat", "minecraft:oak_chest_boat"] {
            let (model, _) = vehicle_model(name).unwrap();
            pose_vehicle(model, &pose, &mut mats);
            let corners = hull_opening(model, &mats).unwrap();
            for corner in corners {
                assert!((corner.y - 9.0 / 16.0).abs() < 1e-5, "{corner}");
                assert!((corner.x.abs() - 0.5).abs() < 1e-5, "{corner}");
                assert!((corner.z.abs() - 0.875).abs() < 1e-5, "{corner}");
            }
        }
        for name in ["minecraft:bamboo_raft", "minecraft:minecart"] {
            let (model, _) = vehicle_model(name).unwrap();
            pose_vehicle(model, &pose, &mut mats);
            assert!(hull_opening(model, &mats).is_none(), "{name}");
        }
    }

    #[test]
    fn every_wood_has_all_four_boat_models_and_the_minecart() {
        for wood in WOODS {
            let kind = if wood == "bamboo" { "raft" } else { "boat" };
            for name in [
                format!("minecraft:{wood}_{kind}"),
                format!("minecraft:{wood}_chest_{kind}"),
            ] {
                let (model, variant) = vehicle_model(&name).unwrap_or_else(|| panic!("{name}"));
                assert_eq!(WOODS[usize::from(variant)], wood);
                assert!(is_vehicle(model));
                assert!(model.parts.len() <= MAX_PARTS);
                assert!(model.quad_count() > 0);
            }
        }
        assert!(vehicle_model("minecraft:minecart").is_some());
        assert!(vehicle_model("minecraft:pig").is_none());
        // Only the bamboo wood is a raft.
        assert_eq!(
            vehicle_model("minecraft:bamboo_raft").unwrap().0.name,
            "vehicle:raft"
        );
    }

    #[test]
    fn the_paddles_swing_with_the_rowing_time_and_rest_at_zero() {
        let still = paddle_rest(true);
        assert!(still[0] < 0.0 && still[0] > -PI / 3.0);
        let mut moved = false;
        for step in 1..16 {
            let a = paddle_angles(step as f32 * PI / 8.0, true);
            moved |= (a[0] - still[0]).abs() > 0.1;
            assert!(a[0] >= -PI / 3.0 - 1e-4 && a[0] <= -PI / 12.0 + 1e-4);
        }
        assert!(moved);
        // The right paddle mirrors the left one.
        let right = paddle_angles(0.7, false);
        let left = paddle_angles(0.7, true);
        assert!((right[1] - (PI - left[1])).abs() < 1e-5);
    }
}
