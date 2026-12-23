//! Chests and beds are drawn by the game as block entity models, so their
//! block models hold nothing but a particle texture. This module builds the
//! same shapes from their public layouts (the Minecraft Wiki's descriptions
//! of the models and of the 64x64 textures) as ordinary block quads, with the
//! textures read from the player's own jar at runtime.
//!
//! Everything is built for a block that faces south, then turned about the
//! block's vertical axis. Positions are in sixteenths of a block, texture
//! coordinates in texture pixels.

/// The side length of the entity textures the layouts below assume.
pub const TEXTURE_SIZE: f32 = 64.0;

/// Face directions, in the order of `mako_assets::Dir::ALL`.
pub const UP: u8 = 0;
pub const DOWN: u8 = 1;
pub const NORTH: u8 = 2;
pub const SOUTH: u8 = 3;
pub const EAST: u8 = 4;
pub const WEST: u8 = 5;

/// One textured face: four corners seen from outside as top-left,
/// bottom-left, bottom-right, top-right, each with a texture position.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeQuad {
    pub corners: [[f32; 3]; 4],
    pub uvs: [[f32; 2]; 4],
    pub direction: u8,
}

/// A block's shape: its faces, the texture they use and the outline boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub texture: String,
    /// The texture's size in pixels, as the layout below assumes.
    pub size: [f32; 2],
    pub quads: Vec<ShapeQuad>,
    pub boxes: Vec<[[f32; 3]; 2]>,
}

/// The block names with a shape, as `(texture tile, kind)`.
pub fn texture_of(short_name: &str) -> Option<String> {
    match short_name {
        "chest" => Some("entity/chest/normal".to_string()),
        "trapped_chest" => Some("entity/chest/trapped".to_string()),
        "ender_chest" => Some("entity/chest/ender".to_string()),
        "shulker_box" => Some("entity/shulker/shulker".to_string()),
        name => {
            if let Some(color) = name.strip_suffix("_shulker_box") {
                return BED_COLORS
                    .contains(&color)
                    .then(|| format!("entity/shulker/shulker_{color}"));
            }
            let color = name.strip_suffix("_bed")?;
            BED_COLORS
                .contains(&color)
                .then(|| format!("entity/bed/{color}"))
        }
    }
}

/// Which half of a double chest a chest block is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChestPart {
    Single,
    Left,
    Right,
}

pub const BED_COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// The shape of a block, `None` when it is drawn by its normal model.
pub fn shape_of(short_name: &str, properties: &[(Box<str>, Box<str>)]) -> Option<Shape> {
    if let Some((wood, kind)) = sign_of(short_name) {
        return Some(sign_shape(wood, kind, properties));
    }
    if let Some(skull) = skull_of(short_name) {
        return Some(skull_shape(skull, properties));
    }
    let mut texture = texture_of(short_name)?;
    let property = |key: &str| {
        properties
            .iter()
            .find(|(name, _)| name.as_ref() == key)
            .map(|(_, value)| value.as_ref())
    };
    if is_shulker(short_name) {
        let (quads, boxes) = shulker(property("facing").unwrap_or("up"));
        return Some(Shape {
            texture,
            size: [TEXTURE_SIZE; 2],
            quads,
            boxes,
        });
    }
    let turns = turns_of(property("facing").unwrap_or("south"));
    let part = match property("type") {
        Some("left") => ChestPart::Left,
        Some("right") => ChestPart::Right,
        _ => ChestPart::Single,
    };
    let (mut quads, boxes) = if short_name.ends_with("_bed") {
        bed(property("part") == Some("head"))
    } else {
        // Only the normal and trapped chests have double textures.
        let double = short_name != "ender_chest" && part != ChestPart::Single;
        let part = if double { part } else { ChestPart::Single };
        match part {
            ChestPart::Left => texture.push_str("_left"),
            ChestPart::Right => texture.push_str("_right"),
            ChestPart::Single => {}
        }
        chest(part)
    };
    for quad in &mut quads {
        *quad = turn(*quad, turns);
    }
    let boxes = boxes.into_iter().map(|b| turn_box(b, turns)).collect();
    Some(Shape {
        texture,
        size: [TEXTURE_SIZE; 2],
        quads,
        boxes,
    })
}

/// Quarter turns from south: south, west, north, east.
pub(super) fn turns_of(facing: &str) -> u8 {
    match facing {
        "west" => 1,
        "north" => 2,
        "east" => 3,
        _ => 0,
    }
}

fn turn_point(point: [f32; 3], turns: u8) -> [f32; 3] {
    let (mut x, mut z) = (point[0] - 8.0, point[2] - 8.0);
    for _ in 0..turns {
        (x, z) = (-z, x);
    }
    [x + 8.0, point[1], z + 8.0]
}

fn turn_direction(direction: u8, turns: u8) -> u8 {
    // South, west, north, east: each quarter turn moves to the next.
    const RING: [u8; 4] = [SOUTH, WEST, NORTH, EAST];
    match RING.iter().position(|&d| d == direction) {
        Some(index) => RING[(index + usize::from(turns)) % 4],
        None => direction,
    }
}

pub(super) fn turn(quad: ShapeQuad, turns: u8) -> ShapeQuad {
    ShapeQuad {
        corners: quad.corners.map(|p| turn_point(p, turns)),
        uvs: quad.uvs,
        direction: turn_direction(quad.direction, turns),
    }
}

fn turn_box(b: [[f32; 3]; 2], turns: u8) -> [[f32; 3]; 2] {
    let a = turn_point(b[0], turns);
    let c = turn_point(b[1], turns);
    [
        [a[0].min(c[0]), a[1].min(c[1]), a[2].min(c[2])],
        [a[0].max(c[0]), a[1].max(c[1]), a[2].max(c[2])],
    ]
}

/// The corners of a unit cube's face in the order top-left, bottom-left,
/// bottom-right, top-right seen from outside (the order the liquid and
/// element faces use).
const FACE_CORNERS: [[[f32; 3]; 4]; 6] = [
    [
        [0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ],
    [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
    ],
    [
        [1.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
    ],
    [
        [0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
    ],
    [
        [1.0, 1.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
    ],
    [
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
    ],
];

/// How a face maps onto its texture rectangle: which block axis the texture's
/// u and v run along and whether they run against it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mapping {
    /// The rectangle `[u0, v0, u1, v1]` in texture pixels.
    rect: [f32; 4],
    u_axis: usize,
    u_reversed: bool,
    v_axis: usize,
    v_reversed: bool,
}

pub(super) const fn map(
    rect: [f32; 4],
    u_axis: usize,
    u_reversed: bool,
    v_axis: usize,
    v_reversed: bool,
) -> Mapping {
    Mapping {
        rect,
        u_axis,
        u_reversed,
        v_axis,
        v_reversed,
    }
}

pub(super) fn face(min: [f32; 3], max: [f32; 3], direction: u8, mapping: Mapping) -> ShapeQuad {
    let unit = FACE_CORNERS[usize::from(direction)];
    let corners = unit.map(|c| {
        [
            min[0] + c[0] * (max[0] - min[0]),
            min[1] + c[1] * (max[1] - min[1]),
            min[2] + c[2] * (max[2] - min[2]),
        ]
    });
    let along = |point: [f32; 3], axis: usize, reversed: bool| {
        let span = max[axis] - min[axis];
        let t = if span == 0.0 {
            0.0
        } else {
            (point[axis] - min[axis]) / span
        };
        if reversed { 1.0 - t } else { t }
    };
    let [u0, v0, u1, v1] = mapping.rect;
    let uvs = corners.map(|p| {
        [
            u0 + along(p, mapping.u_axis, mapping.u_reversed) * (u1 - u0),
            v0 + along(p, mapping.v_axis, mapping.v_reversed) * (v1 - v0),
        ]
    });
    ShapeQuad {
        corners,
        uvs,
        direction,
    }
}

const X: usize = 0;
const Y: usize = 1;
const Z: usize = 2;

/// The six faces of a box laid out like a Minecraft model box: `u`, `v` is
/// the texture offset and the box measures `w` (x) by `h` (y) by `d` (z).
/// The front is the south side.
pub(super) fn model_box(min: [f32; 3], u: f32, v: f32, w: f32, h: f32, d: f32) -> Vec<ShapeQuad> {
    let max = [min[0] + w, min[1] + h, min[2] + d];
    vec![
        // Top: the strip's upper edge is the front.
        face(
            min,
            max,
            UP,
            map([u + d, v, u + d + w, v + d], X, false, Z, true),
        ),
        face(
            min,
            max,
            DOWN,
            map([u + d + w, v, u + d + 2.0 * w, v + d], X, false, Z, true),
        ),
        face(
            min,
            max,
            SOUTH,
            map([u + d, v + d, u + d + w, v + d + h], X, false, Y, true),
        ),
        face(
            min,
            max,
            NORTH,
            map(
                [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + h],
                X,
                true,
                Y,
                true,
            ),
        ),
        face(
            min,
            max,
            WEST,
            map([u, v + d, u + d, v + d + h], Z, true, Y, true),
        ),
        face(
            min,
            max,
            EAST,
            map(
                [u + d + w, v + d, u + 2.0 * d + w, v + d + h],
                Z,
                false,
                Y,
                true,
            ),
        ),
    ]
}

/// A model box as the game draws entity models (upside down): the strip's
/// first square is the underside and the second the top, the reverse of
/// [`model_box`].
pub(super) fn entity_box(min: [f32; 3], u: f32, v: f32, w: f32, h: f32, d: f32) -> Vec<ShapeQuad> {
    let mut quads = model_box(min, u, v, w, h, d);
    let (top, bottom) = (quads[0].uvs, quads[1].uvs);
    quads[0].uvs = bottom;
    quads[1].uvs = top;
    quads
}

/// The chest: a body 10 high, a lid 5 high resting on it and a latch on the
/// front. A double chest half is 15 wide with no side face where it joins
/// its other half (the left half's east side, the right half's west side),
/// and its texture lays the sides out mirrored, so the side faces swap
/// their texture squares.
fn chest(part: ChestPart) -> (Vec<ShapeQuad>, Vec<[[f32; 3]; 2]>) {
    let (mut quads, lid, boxes) = chest_parts(part);
    quads.extend(lid);
    (quads, boxes)
}

/// The chest's body, its lid with the latch (the part that swings open) and
/// the outline box.
fn chest_parts(part: ChestPart) -> (Vec<ShapeQuad>, Vec<ShapeQuad>, Vec<[[f32; 3]; 2]>) {
    let (x, w, lock_x, lock_w) = match part {
        ChestPart::Single => (1.0, 14.0, 7.0, 2.0),
        ChestPart::Left => (1.0, 15.0, 15.0, 1.0),
        ChestPart::Right => (0.0, 15.0, 0.0, 1.0),
    };
    let mut body = entity_box([x, 0.0, 1.0], 0.0, 19.0, w, 10.0, 14.0);
    let mut lid = entity_box([x, 9.0, 1.0], 0.0, 0.0, w, 5.0, 14.0);
    // The entity model is turned over, so the texture square with the latch's mark, the front,
    // is the one `model_box` would put on the back.
    for boxed in [&mut body, &mut lid] {
        let (south, north) = (boxed[2].uvs, boxed[3].uvs);
        boxed[2].uvs = north;
        boxed[3].uvs = south;
    }
    if part != ChestPart::Single {
        // Faces run up, down, south, north, west, east: swap the side squares,
        // then drop the joined side.
        let joined = if part == ChestPart::Left { 5 } else { 4 };
        for boxed in [&mut body, &mut lid] {
            let (west, east) = (boxed[4].uvs, boxed[5].uvs);
            boxed[4].uvs = east;
            boxed[5].uvs = west;
            boxed.remove(joined);
        }
    }
    lid.extend(entity_box([lock_x, 7.0, 15.0], 0.0, 0.0, lock_w, 4.0, 1.0));
    (body, lid, vec![[[x, 0.0, 1.0], [x + w, 14.0, 15.0]]])
}

/// The lid and latch of a chest block, kept apart from its body so the game
/// can swing them open: `quads` face south, the lid's hinge is its back edge.
#[derive(Debug, Clone, PartialEq)]
pub struct ChestLid {
    /// The jar texture (a tile name without `.png`) the lid is drawn with.
    pub texture: &'static str,
    pub quads: Vec<ShapeQuad>,
    turns: u8,
}

/// Whether a block name is one of the three chests (not a shulker box).
pub fn is_chest(short_name: &str) -> bool {
    matches!(short_name, "chest" | "trapped_chest" | "ender_chest")
}

fn chest_part_of(short_name: &str, properties: &[(Box<str>, Box<str>)]) -> ChestPart {
    let property = properties
        .iter()
        .find(|(name, _)| name.as_ref() == "type")
        .map(|(_, value)| value.as_ref());
    match property {
        Some("left") if short_name != "ender_chest" => ChestPart::Left,
        Some("right") if short_name != "ender_chest" => ChestPart::Right,
        _ => ChestPart::Single,
    }
}

/// The chest block without its lid and latch (a sign without its board), `None` for any other
/// block.
pub fn lidless_shape_of(short_name: &str, properties: &[(Box<str>, Box<str>)]) -> Option<Shape> {
    if is_shulker(short_name) {
        let mut shape = shape_of(short_name, properties)?;
        shape.quads.truncate(shulker_base().len());
        return Some(shape);
    }
    if sign_of(short_name).is_some() {
        // A sign past the draw range of block entities (64 blocks) is not drawn at all: the
        // board has no faces, the outline stays.
        let mut shape = shape_of(short_name, properties)?;
        shape.quads.clear();
        return Some(shape);
    }
    if !is_chest(short_name) {
        return None;
    }
    let mut shape = shape_of(short_name, properties)?;
    let part = chest_part_of(short_name, properties);
    let (_, lid, _) = chest_parts(part);
    let keep = shape.quads.len().checked_sub(lid.len())?;
    shape.quads.truncate(keep);
    Some(shape)
}

/// The lid of a chest block, `None` for any other block.
pub fn chest_lid_of(short_name: &str, properties: &[(Box<str>, Box<str>)]) -> Option<ChestLid> {
    if !is_chest(short_name) {
        return None;
    }
    let part = chest_part_of(short_name, properties);
    let texture = match (short_name, part) {
        ("chest", ChestPart::Single) => "entity/chest/normal",
        ("chest", ChestPart::Left) => "entity/chest/normal_left",
        ("chest", ChestPart::Right) => "entity/chest/normal_right",
        ("trapped_chest", ChestPart::Single) => "entity/chest/trapped",
        ("trapped_chest", ChestPart::Left) => "entity/chest/trapped_left",
        ("trapped_chest", ChestPart::Right) => "entity/chest/trapped_right",
        _ => "entity/chest/ender",
    };
    let facing = properties
        .iter()
        .find(|(name, _)| name.as_ref() == "facing")
        .map_or("south", |(_, value)| value.as_ref());
    let (_, quads, _) = chest_parts(part);
    Some(ChestLid {
        texture,
        quads,
        turns: turns_of(facing),
    })
}

/// Where the lid's hinge lies, in sixteenths: the back edge at the top of the body.
const LID_HINGE: [f32; 2] = [9.0, 1.0];

/// Writes the lid's quads swung open by `angle` radians (0 shut, a quarter
/// turn standing upright) and turned to the chest's facing into `out`.
pub fn lid_quads_into(out: &mut Vec<ShapeQuad>, lid: &ChestLid, angle: f32) {
    let (sin, cos) = angle.sin_cos();
    out.clear();
    out.extend(lid.quads.iter().map(|quad| {
        let corners = quad.corners.map(|p| {
            let (dy, dz) = (p[1] - LID_HINGE[0], p[2] - LID_HINGE[1]);
            let swung = [
                p[0],
                LID_HINGE[0] + dy * cos + dz * sin,
                LID_HINGE[1] + dz * cos - dy * sin,
            ];
            turn_point(swung, lid.turns)
        });
        ShapeQuad {
            corners,
            uvs: quad.uvs,
            direction: turn_direction(quad.direction, lid.turns),
        }
    }));
}

const SHULKER_BASE: f32 = 8.0;
const SHULKER_LID: f32 = 12.0;

/// A closed shulker box: a 16 wide base 8 high and a lid 12 high that
/// reaches from 4 up to 16 (the box is a full block), turned so the lid is on
/// the `facing` side (its texture is laid out right way up, unlike the
/// chest's). The base boxes lie at v 28, the lid at v 0. Where the
/// two overlap their sides are cut in notches that interlock, so both are
/// drawn whole.
fn shulker(facing: &str) -> (Vec<ShapeQuad>, Vec<[[f32; 3]; 2]>) {
    let mut quads = shulker_base();
    quads.extend(shulker_lid_up());
    let turn = ShulkerTurn(facing);
    for quad in &mut quads {
        quad.corners = quad.corners.map(|p| turn.point(p));
        quad.direction = turn.direction(quad.direction);
    }
    (quads, vec![[[0.0; 3], [16.0; 3]]])
}

fn shulker_base() -> Vec<ShapeQuad> {
    model_box([0.0, 0.0, 0.0], 0.0, 28.0, 16.0, SHULKER_BASE, 16.0)
}

/// The lid with the box facing up; the lid sits on the base from 4 to 16.
fn shulker_lid_up() -> Vec<ShapeQuad> {
    model_box(
        [0.0, 16.0 - SHULKER_LID, 0.0],
        0.0,
        0.0,
        16.0,
        SHULKER_LID,
        16.0,
    )
}

/// Turns a shulker box built facing up to its `facing`.
struct ShulkerTurn<'a>(&'a str);

impl ShulkerTurn<'_> {
    fn point(&self, p: [f32; 3]) -> [f32; 3] {
        let (x, y, z) = (p[0] - 8.0, p[1] - 8.0, p[2] - 8.0);
        let (x, y, z) = match self.0 {
            "down" => (x, -y, -z),
            "north" => (x, z, -y),
            "south" => (x, -z, y),
            "east" => (y, -x, z),
            "west" => (-y, x, z),
            _ => (x, y, z),
        };
        [x + 8.0, y + 8.0, z + 8.0]
    }

    fn direction(&self, d: u8) -> u8 {
        match (self.0, d) {
            ("down", UP) => DOWN,
            ("down", DOWN) => UP,
            ("down", NORTH) => SOUTH,
            ("down", SOUTH) => NORTH,
            ("north", UP) => NORTH,
            ("north", DOWN) => SOUTH,
            ("north", NORTH) => DOWN,
            ("north", SOUTH) => UP,
            ("south", UP) => SOUTH,
            ("south", DOWN) => NORTH,
            ("south", NORTH) => UP,
            ("south", SOUTH) => DOWN,
            ("east", UP) => EAST,
            ("east", DOWN) => WEST,
            ("east", EAST) => DOWN,
            ("east", WEST) => UP,
            ("west", UP) => WEST,
            ("west", DOWN) => EAST,
            ("west", EAST) => UP,
            ("west", WEST) => DOWN,
            _ => d,
        }
    }
}

/// How far a fully open shulker lid has risen, in sixteenths of a block, and how far it has
/// turned about the box's axis, in degrees (see the checklist row: measured on real frames).
pub const SHULKER_RISE: f32 = 8.0;
pub const SHULKER_SPIN: f32 = 270.0;

/// The lid of a shulker box block, kept apart so the game can raise and spin it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShulkerLid {
    /// The jar texture (a tile name without `.png`).
    pub texture: String,
    quads: Vec<ShapeQuad>,
    facing: Box<str>,
}

pub fn is_shulker(short_name: &str) -> bool {
    short_name.ends_with("shulker_box")
}

/// The lid of a shulker box block, `None` for any other block.
pub fn shulker_lid_of(short_name: &str, properties: &[(Box<str>, Box<str>)]) -> Option<ShulkerLid> {
    if !is_shulker(short_name) {
        return None;
    }
    let facing = properties
        .iter()
        .find(|(name, _)| name.as_ref() == "facing")
        .map_or("up", |(_, value)| value.as_ref());
    Some(ShulkerLid {
        texture: texture_of(short_name)?,
        quads: shulker_lid_up(),
        facing: facing.into(),
    })
}

/// Writes the lid's quads raised and turned by `progress` (0 shut, 1 open) into `out`.
pub fn shulker_lid_quads_into(out: &mut Vec<ShapeQuad>, lid: &ShulkerLid, progress: f32) {
    let angle = (SHULKER_SPIN * progress).to_radians();
    let (sin, cos) = angle.sin_cos();
    let rise = SHULKER_RISE * progress;
    let turn = ShulkerTurn(&lid.facing);
    out.clear();
    out.extend(lid.quads.iter().map(|quad| {
        let corners = quad.corners.map(|p| {
            let (x, z) = (p[0] - 8.0, p[2] - 8.0);
            let spun = [
                8.0 + x * cos - z * sin,
                p[1] + rise,
                8.0 + x * sin + z * cos,
            ];
            turn.point(spun)
        });
        ShapeQuad {
            corners,
            uvs: quad.uvs,
            direction: turn.direction(quad.direction),
        }
    }));
}

/// The woods that have a sign.
pub const SIGN_WOODS: [&str; 12] = [
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "bamboo",
    "crimson", "warped", "pale_oak",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignKind {
    Standing,
    Wall,
    Hanging,
    WallHanging,
}

/// The wood and kind of a sign block, `None` for any other block.
pub fn sign_of(short_name: &str) -> Option<(&'static str, SignKind)> {
    const SUFFIXES: [(&str, SignKind); 4] = [
        ("_wall_hanging_sign", SignKind::WallHanging),
        ("_hanging_sign", SignKind::Hanging),
        ("_wall_sign", SignKind::Wall),
        ("_sign", SignKind::Standing),
    ];
    SUFFIXES.iter().find_map(|(suffix, kind)| {
        let wood = short_name.strip_suffix(suffix)?;
        let wood = SIGN_WOODS.iter().find(|w| **w == wood)?;
        Some((*wood, *kind))
    })
}

/// A sign's textures are 64 by 32; the atlas tile is padded to 64 by 64.
pub const SIGN_TEXTURE: [f32; 2] = [64.0, 64.0];
/// The board and post are modelled 24 wide and scaled by this to make a board
/// one block wide.
const SIGN_SCALE: f32 = 2.0 / 3.0;
/// Where a wall sign's board starts above the block floor, in pixels.
const WALL_SIGN_BOARD_Y: f32 = 4.0 + 1.0 / 3.0;

/// The block's `rotation` (sixteenths of a turn from south, clockwise seen
/// from above) in degrees.
pub fn rotation_degrees(properties: &[(Box<str>, Box<str>)]) -> f32 {
    let steps = properties
        .iter()
        .find(|(name, _)| name.as_ref() == "rotation")
        .and_then(|(_, value)| value.parse::<u8>().ok())
        .unwrap_or(0)
        & 15;
    -f32::from(steps) * 22.5
}

fn sign_shape(wood: &str, kind: SignKind, properties: &[(Box<str>, Box<str>)]) -> Shape {
    let facing = properties
        .iter()
        .find(|(name, _)| name.as_ref() == "facing")
        .map_or("south", |(_, value)| value.as_ref());
    let turns = turns_of(facing);
    let hanging = matches!(kind, SignKind::Hanging | SignKind::WallHanging);
    let texture = if hanging {
        format!("entity/signs/hanging/{wood}")
    } else {
        format!("entity/signs/{wood}")
    };
    let (mut quads, boxes): (Vec<ShapeQuad>, Vec<[[f32; 3]; 2]>) = match kind {
        SignKind::Standing => {
            let mut quads = entity_box([-12.0, 14.0, -1.0], 0.0, 0.0, 24.0, 12.0, 2.0);
            quads.extend(entity_box([-1.0, 0.0, -1.0], 0.0, 14.0, 2.0, 14.0, 2.0));
            let quads = place(quads, SIGN_SCALE, [8.0, 0.0, 8.0]);
            let quads = quads
                .into_iter()
                .map(|q| rotate(q, rotation_degrees(properties)))
                .collect();
            (quads, vec![[[4.0, 0.0, 4.0], [12.0, 16.0, 12.0]]])
        }
        SignKind::Wall => {
            let quads = entity_box([-12.0, 0.0, -1.0], 0.0, 0.0, 24.0, 12.0, 2.0);
            let quads = place(quads, SIGN_SCALE, [8.0, WALL_SIGN_BOARD_Y, 1.0]);
            (quads, vec![[[0.0, 4.5, 0.0], [16.0, 12.5, 2.0]]])
        }
        SignKind::Hanging => {
            let mut quads = entity_box([-7.0, 0.0, -1.0], 0.0, 12.0, 14.0, 10.0, 2.0);
            let attached = properties
                .iter()
                .any(|(k, v)| k.as_ref() == "attached" && v.as_ref() == "true");
            quads.extend(chains(10.0, 16.0, attached));
            let quads = place(quads, 1.0, [8.0, 0.0, 8.0]);
            let quads = quads
                .into_iter()
                .map(|q| rotate(q, rotation_degrees(properties)))
                .collect();
            (quads, vec![[[1.0, 0.0, 7.0], [15.0, 10.0, 9.0]]])
        }
        SignKind::WallHanging => {
            let mut quads = entity_box([-7.0, 0.0, -1.0], 0.0, 12.0, 14.0, 10.0, 2.0);
            quads.extend(entity_box([-8.0, 14.0, -2.0], 0.0, 0.0, 16.0, 2.0, 4.0));
            quads.extend(chains(10.0, 14.0, false));
            let quads = place(quads, 1.0, [8.0, 0.0, 8.0]);
            (
                quads,
                vec![
                    [[0.0, 14.0, 6.0], [16.0, 16.0, 10.0]],
                    [[1.0, 0.0, 7.0], [15.0, 10.0, 9.0]],
                ],
            )
        }
    };
    let boxes = if matches!(kind, SignKind::Wall | SignKind::WallHanging) {
        for quad in &mut quads {
            *quad = turn(*quad, turns);
        }
        boxes.into_iter().map(|b| turn_box(b, turns)).collect()
    } else {
        boxes
    };
    Shape {
        texture,
        size: SIGN_TEXTURE,
        quads,
        boxes,
    }
}

/// One flat, double-sided plane of the hanging sign texture, `w` by `h` pixels at `u`, `v`,
/// spanning from `bottom` to `top` (centre points, block pixels before `place`) and turned
/// `yaw` degrees about the vertical.
fn chain_plane(
    bottom: [f32; 3],
    top: [f32; 3],
    yaw: f32,
    (u, v, w, h): (f32, f32, f32, f32),
) -> [ShapeQuad; 2] {
    let (sin, cos) = yaw.to_radians().sin_cos();
    let half = [cos * w / 2.0, sin * w / 2.0];
    let at = |c: [f32; 3], side: f32| [c[0] + half[0] * side, c[1], c[2] + half[1] * side];
    let (tl, bl, br, tr) = (
        at(top, -1.0),
        at(bottom, -1.0),
        at(bottom, 1.0),
        at(top, 1.0),
    );
    let uvs = [[u, v], [u, v + h], [u + w, v + h], [u + w, v]];
    let front = if sin.abs() > 0.7 { EAST } else { SOUTH };
    [
        ShapeQuad {
            corners: [tl, bl, br, tr],
            uvs,
            direction: front,
        },
        ShapeQuad {
            corners: [tr, br, bl, tl],
            uvs,
            direction: front ^ 1,
        },
    ]
}

/// The chains of a hanging sign between `y0` and `y1` (block pixels, around x 0 and z 0): two
/// straight chains of two crossed planes each, or, when the sign is `attached`, the arch of two
/// diagonal pieces that meet over the middle (real client, oracle scenario 36: attached signs
/// hang from the arch, the others from two straight chains). The planes' sizes and offsets are the
/// islands of the hanging sign texture (0, 6 and 6, 6: 3 wide; 14, 6 and 20, 6: 6 wide).
fn chains(y0: f32, y1: f32, attached: bool) -> Vec<ShapeQuad> {
    let mut quads = Vec::new();
    if attached {
        let c = [0.0, 0.0, 0.0];
        for (x, u) in [(-3.0, 14.0), (3.0, 20.0)] {
            let bottom = [c[0] + x, y0, c[2]];
            let top = [c[0] + x, y1, c[2]];
            quads.extend(chain_plane(bottom, top, 0.0, (u, 6.0, 6.0, y1 - y0)));
        }
    } else {
        for x in [-5.0, 5.0] {
            let bottom = [x, y0, 0.0];
            let top = [x, y1, 0.0];
            quads.extend(chain_plane(bottom, top, 45.0, (0.0, 6.0, 3.0, y1 - y0)));
            quads.extend(chain_plane(bottom, top, -45.0, (6.0, 6.0, 3.0, y1 - y0)));
        }
    }
    quads
}

/// Scales the quads about the origin, then moves them by `offset`.
fn place(quads: Vec<ShapeQuad>, scale: f32, offset: [f32; 3]) -> Vec<ShapeQuad> {
    quads
        .into_iter()
        .map(|mut quad| {
            quad.corners = quad.corners.map(|c| {
                [
                    c[0] * scale + offset[0],
                    c[1] * scale + offset[1],
                    c[2] * scale + offset[2],
                ]
            });
            quad
        })
        .collect()
}

/// Turns a quad about the block's vertical axis by `degrees`; its shading
/// direction becomes the nearest side.
fn rotate(mut quad: ShapeQuad, degrees: f32) -> ShapeQuad {
    let (sin, cos) = degrees.to_radians().sin_cos();
    quad.corners = quad.corners.map(|p| {
        let (x, z) = (p[0] - 8.0, p[2] - 8.0);
        [x * cos + z * sin + 8.0, p[1], -x * sin + z * cos + 8.0]
    });
    let (nx, nz) = match quad.direction {
        EAST => (1.0, 0.0),
        WEST => (-1.0, 0.0),
        NORTH => (0.0, -1.0),
        SOUTH => (0.0, 1.0),
        _ => return quad,
    };
    let (x, z) = (nx * cos + nz * sin, -nx * sin + nz * cos);
    quad.direction = if x.abs() > z.abs() {
        if x > 0.0 { EAST } else { WEST }
    } else if z > 0.0 {
        SOUTH
    } else {
        NORTH
    };
    quad
}

/// A mob head or skull block: the tile of its texture and what it looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Skull {
    pub tile: &'static str,
    pub wall: bool,
    /// The piglin's head is 10 wide.
    pub wide: bool,
}

/// The skull a block is, `None` for any other block. A player head shows the default skin; the
/// dragon head is drawn by the entity pass (`dragon_head_quads`).
pub fn skull_of(short_name: &str) -> Option<Skull> {
    let (stem, wall) = match short_name.strip_suffix("_wall_skull") {
        Some(stem) => (stem, true),
        None => match short_name.strip_suffix("_wall_head") {
            Some(stem) => (stem, true),
            None => (
                short_name
                    .strip_suffix("_skull")
                    .or_else(|| short_name.strip_suffix("_head"))?,
                false,
            ),
        },
    };
    let (tile, wide) = match stem {
        "skeleton" => ("entity/skeleton/skeleton", false),
        "wither_skeleton" => ("entity/skeleton/wither_skeleton", false),
        "zombie" => ("entity/zombie/zombie", false),
        "creeper" => ("entity/creeper/creeper", false),
        "piglin" => ("entity/piglin/piglin", true),
        "player" => ("entity/player/wide/steve", false),
        "dragon" => (DRAGON_TILE, false),
        _ => return None,
    };
    Some(Skull { tile, wall, wide })
}

fn skull_shape(skull: Skull, properties: &[(Box<str>, Box<str>)]) -> Shape {
    let (mut quads, boxes) = skull_quads(skull, properties, false);
    if skull.tile == PLAYER_TILE || skull.tile == DRAGON_TILE {
        // A player head's skin comes with the block entity, so the entity pass draws it
        // (`player_head_quads`); only its outline stays here.
        quads.clear();
    }
    Shape {
        texture: skull.tile.to_string(),
        size: [TEXTURE_SIZE; 2],
        quads,
        boxes,
    }
}

/// The tile of the dragon head, a 256 by 256 texture the entity pass draws (the jaw moves).
pub const DRAGON_TILE: &str = "entity/enderdragon/dragon";
/// The side of the dragon texture.
pub const DRAGON_TEXTURE: f32 = 256.0;
/// How big the head is drawn against the model (the skull renderer's scale).
const DRAGON_SCALE: f32 = 0.75;
/// The height of the model's origin above the block's floor, in block pixels.
const DRAGON_LIFT: f32 = 7.3;

/// The tile of the default player head, Steve.
pub const PLAYER_TILE: &str = "entity/player/wide/steve";

/// The faces of a player head block with the skin's hat layer (the head box grown by a quarter
/// pixel on every side, texture 32, 0) in block pixels with texture coordinates in pixels of the
/// 64 by 64 skin.
pub fn player_head_quads(skull: Skull, properties: &[(Box<str>, Box<str>)]) -> Vec<ShapeQuad> {
    skull_quads(skull, properties, true).0
}

/// One box of the dragon head in model pixels (y down, front at minus z): corner, texture offset
/// and size. Islands of `entity/enderdragon/dragon.png`.
struct DragonBox {
    min: [f32; 3],
    uv: [f32; 2],
    size: [f32; 3],
    jaw: bool,
}

const DRAGON_BOXES: [DragonBox; 7] = [
    // upper lip, head, two scales, two nostrils
    DragonBox {
        min: [-6.0, -1.0, -24.0],
        uv: [176.0, 44.0],
        size: [12.0, 5.0, 16.0],
        jaw: false,
    },
    DragonBox {
        min: [-8.0, -8.0, -10.0],
        uv: [112.0, 30.0],
        size: [16.0, 16.0, 16.0],
        jaw: false,
    },
    DragonBox {
        min: [-5.0, -12.0, -4.0],
        uv: [0.0, 0.0],
        size: [2.0, 4.0, 6.0],
        jaw: false,
    },
    DragonBox {
        min: [3.0, -12.0, -4.0],
        uv: [0.0, 0.0],
        size: [2.0, 4.0, 6.0],
        jaw: false,
    },
    DragonBox {
        min: [-5.0, -3.0, -22.0],
        uv: [112.0, 0.0],
        size: [2.0, 2.0, 4.0],
        jaw: false,
    },
    DragonBox {
        min: [3.0, -3.0, -22.0],
        uv: [112.0, 0.0],
        size: [2.0, 2.0, 4.0],
        jaw: false,
    },
    // jaw, hinged at (0, 4, -8)
    DragonBox {
        min: [-6.0, 4.0, -24.0],
        uv: [176.0, 65.0],
        size: [12.0, 4.0, 16.0],
        jaw: true,
    },
];
const DRAGON_JAW_PIVOT: [f32; 3] = [0.0, 4.0, -8.0];

/// The faces of the dragon head in the head frame, not turned (see [`worn_skull_quads`]), with
/// texture coordinates in pixels of the 256 by 256 texture; `jaw` is how far the jaw is open in
/// radians.
pub fn worn_dragon_quads(jaw: f32) -> Vec<ShapeQuad> {
    let (sin, cos) = jaw.sin_cos();
    let mut quads = Vec::with_capacity(DRAGON_BOXES.len() * 6);
    for part in &DRAGON_BOXES {
        // Model space (y down, front at minus z) to the head frame (y up, front at plus z).
        let min = [
            -(part.min[0] + part.size[0]),
            -(part.min[1] + part.size[1]),
            -(part.min[2] + part.size[2]),
        ];
        let mut boxed = model_box(
            min,
            part.uv[0],
            part.uv[1],
            part.size[0],
            part.size[1],
            part.size[2],
        );
        // The model's front is at minus z and ours at plus z, so the strip's top and bottom
        // squares run the other way along the box: turned over here (the tongue patch of the
        // jaw lies at the hinge end, as the real client shows in the open mouth).
        for quad in boxed
            .iter_mut()
            .filter(|q| q.direction == UP || q.direction == DOWN)
        {
            let (low, high) = quad.uvs.iter().fold((f32::MAX, f32::MIN), |(l, h), uv| {
                (l.min(uv[1]), h.max(uv[1]))
            });
            for uv in &mut quad.uvs {
                uv[1] = low + high - uv[1];
            }
        }
        if part.jaw && jaw != 0.0 {
            let pivot = [
                -DRAGON_JAW_PIVOT[0],
                -DRAGON_JAW_PIVOT[1],
                -DRAGON_JAW_PIVOT[2],
            ];
            for quad in &mut boxed {
                quad.corners = quad.corners.map(|p| {
                    let (dy, dz) = (p[1] - pivot[1], p[2] - pivot[2]);
                    [
                        p[0],
                        pivot[1] + dy * cos - dz * sin,
                        pivot[2] + dy * sin + dz * cos,
                    ]
                });
            }
        }
        quads.extend(boxed);
    }
    place(quads, DRAGON_SCALE, [8.0, DRAGON_LIFT, 8.0])
}

/// The faces of a dragon head block in block pixels, turned like the block.
pub fn dragon_head_quads(
    skull: Skull,
    properties: &[(Box<str>, Box<str>)],
    jaw: f32,
) -> Vec<ShapeQuad> {
    let quads = worn_dragon_quads(jaw);
    if skull.wall {
        let facing = properties
            .iter()
            .find(|(name, _)| name.as_ref() == "facing")
            .map_or("south", |(_, value)| value.as_ref());
        let turns = turns_of(facing);
        place(quads, 1.0, [0.0, 4.0, -4.0])
            .into_iter()
            .map(|q| turn(q, turns))
            .collect()
    } else {
        let angle = rotation_degrees(properties) + 180.0;
        quads.into_iter().map(|q| rotate(q, angle)).collect()
    }
}

/// The faces of a skull's model in the head frame (y up, front at plus z, a block's 16 pixels),
/// not turned: the box, the piglin's parts and the hat layer. A head worn in the head slot of a
/// mob or armor stand is drawn from these (`player_head_quads` and the block pass turn them).
pub fn worn_skull_quads(skull: Skull, hat: bool) -> Vec<ShapeQuad> {
    let (width, x) = if skull.wide { (10.0, 3.0) } else { (8.0, 4.0) };
    let mut quads = model_box([x, 0.0, 4.0], 0.0, 0.0, width, 8.0, 8.0);
    if skull.wide {
        quads.extend(piglin_parts());
    }
    if hat {
        let mut layer = model_box([4.0, 0.0, 4.0], 32.0, 0.0, 8.0, 8.0, 8.0);
        for quad in &mut layer {
            quad.corners = quad.corners.map(|c| {
                [
                    8.0 + (c[0] - 8.0) * HAT_GROW,
                    4.0 + (c[1] - 4.0) * HAT_GROW,
                    8.0 + (c[2] - 8.0) * HAT_GROW,
                ]
            });
        }
        quads.extend(layer);
    }
    quads
}

fn skull_quads(
    skull: Skull,
    properties: &[(Box<str>, Box<str>)],
    hat: bool,
) -> (Vec<ShapeQuad>, Vec<[[f32; 3]; 2]>) {
    let quads = worn_skull_quads(skull, hat);
    if skull.wall {
        let facing = properties
            .iter()
            .find(|(name, _)| name.as_ref() == "facing")
            .map_or("south", |(_, value)| value.as_ref());
        let turns = turns_of(facing);
        let quads = place(quads, 1.0, [0.0, 4.0, -4.0])
            .into_iter()
            .map(|q| turn(q, turns))
            .collect();
        let hitbox = turn_box([[4.0, 4.0, 0.0], [12.0, 12.0, 8.0]], turns);
        (quads, vec![hitbox])
    } else {
        // A standing skull's face points the opposite way to a sign's at the same rotation
        // (real client, oracle scenario 16: rotation 8 shows the back of the head from the south).
        let angle = rotation_degrees(properties) + 180.0;
        let quads = quads.into_iter().map(|q| rotate(q, angle)).collect();
        (quads, vec![[[4.0, 0.0, 4.0], [12.0, 8.0, 12.0]]])
    }
}

/// The hat layer is the head box with a quarter pixel added on each side of a half-size of 4.
const HAT_GROW: f32 = 4.25 / 4.0;

/// The piglin head's snout (a 4 by 4 by 1 box on the lower half of the face, texture 31, 1), its
/// two tusks and its two ears (1 by 5 by 4 boxes at texture 39, 6 and 51, 6, hanging from the
/// side of the head and tilted out by 45 degrees). The box sizes and texture offsets are the
/// islands of `entity/piglin/piglin.png` in the jar; the positions and the tilt are measured on
/// real frames (oracle scenario 35).
fn piglin_parts() -> Vec<ShapeQuad> {
    let mut quads = model_box([6.0, 0.0, 12.0], 31.0, 1.0, 4.0, 4.0, 1.0);
    quads.extend(model_box([5.0, 0.0, 12.0], 2.0, 0.0, 1.0, 2.0, 1.0));
    quads.extend(model_box([10.0, 0.0, 12.0], 2.0, 4.0, 1.0, 2.0, 1.0));
    for (side, u) in [(-1.0_f32, 39.0), (1.0, 51.0)] {
        let x = if side < 0.0 { 2.0 } else { 13.0 };
        let ear = model_box([x, 1.0, 6.0], u, 6.0, 1.0, 5.0, 4.0);
        let pivot = [8.0 + 5.5 * side, 6.0, 8.0];
        quads.extend(ear.into_iter().map(|q| tilt_z(q, pivot, 45.0 * side)));
    }
    quads
}

/// Turns a quad about a line through `pivot` along z by `degrees` (counter-clockwise seen from
/// the south); its shading direction becomes the nearest side.
fn tilt_z(mut quad: ShapeQuad, pivot: [f32; 3], degrees: f32) -> ShapeQuad {
    let (sin, cos) = degrees.to_radians().sin_cos();
    quad.corners = quad.corners.map(|p| {
        let (x, y) = (p[0] - pivot[0], p[1] - pivot[1]);
        [
            x * cos - y * sin + pivot[0],
            x * sin + y * cos + pivot[1],
            p[2],
        ]
    });
    let (nx, ny) = match quad.direction {
        EAST => (1.0, 0.0),
        WEST => (-1.0, 0.0),
        UP => (0.0, 1.0),
        DOWN => (0.0, -1.0),
        _ => return quad,
    };
    let (x, y) = (nx * cos - ny * sin, nx * sin + ny * cos);
    quad.direction = if x.abs() > y.abs() {
        if x > 0.0 { EAST } else { WEST }
    } else if y > 0.0 {
        UP
    } else {
        DOWN
    };
    quad
}

/// Where a wall banner's root sits: its bar tops out at the block's top edge and its middle
/// plane is one pixel from the wall (an estimate calibrated on real frames, scenario 35).
const WALL_BANNER_Y: f32 = 16.0 - 44.0 * SIGN_SCALE;
const WALL_BANNER_Z: f32 = 1.0;

/// The faces of a standing (`wall` false) or wall banner, in block pixels with texture
/// coordinates in pixels of the 64 by 64 banner texture: the pole and the bar are the wooden
/// parts, the flag is the cloth the colour and patterns go on (its faces use the rectangle
/// from 0,0 to 42,41 of the texture). Banners are drawn by the entity pass, not baked into
/// terrain, because their texture is made per banner.
pub fn banner_quads(wall: bool, properties: &[(Box<str>, Box<str>)]) -> Vec<ShapeQuad> {
    banner_quads_waving(wall, properties, 0.0)
}

/// How far a banner flag swings, as a fraction of a half turn, for a banner at block `at` at
/// game time `ticks` (whole ticks plus the part of the current one): it rests at -0.0125 and
/// swings 0.01 either side, once every 100 ticks, each banner a different part of the way
/// through by `7x + 9y + 13z`. Fitted to real frames of four banners over 120 ticks: the
/// flag's lean followed it to 0.1 to 0.2 px against a 3 to 6 px swing.
pub fn banner_wave(at: [i32; 3], ticks: f64) -> f32 {
    let skew = i64::from(at[0]) * 7 + i64::from(at[1]) * 9 + i64::from(at[2]) * 13;
    let whole = ticks.floor();
    let phase = (((skew + whole as i64).rem_euclid(100)) as f64 + (ticks - whole)) / 100.0;
    (-0.0125 + 0.01 * (std::f64::consts::TAU * phase).cos()) as f32
}

/// [`banner_quads`] with the flag leaning by `wave` (see [`banner_wave`]) about its top edge,
/// toward the banner's front when negative.
pub fn banner_quads_waving(
    wall: bool,
    properties: &[(Box<str>, Box<str>)],
    wave: f32,
) -> Vec<ShapeQuad> {
    let mut quads = Vec::new();
    if !wall {
        quads.extend(entity_box([-1.0, 0.0, -1.0], 44.0, 0.0, 2.0, 42.0, 2.0));
    }
    quads.extend(entity_box([-10.0, 42.0, -1.0], 0.0, 42.0, 20.0, 2.0, 2.0));
    let flag = quads.len();
    quads.extend(entity_box([-10.0, 4.0, 1.0], 0.0, 0.0, 20.0, 40.0, 1.0));
    if wave != 0.0 {
        let (sin, cos) = (wave * std::f32::consts::PI).sin_cos();
        for quad in &mut quads[flag..] {
            for corner in &mut quad.corners {
                let down = corner[1] - 44.0;
                corner[1] = 44.0 + down * cos - (corner[2] - 1.0) * sin;
                corner[2] = 1.0 + (corner[2] - 1.0) * cos + down * sin;
            }
        }
    }
    if wall {
        let facing = properties
            .iter()
            .find(|(name, _)| name.as_ref() == "facing")
            .map_or("south", |(_, value)| value.as_ref());
        let turns = turns_of(facing);
        place(quads, SIGN_SCALE, [8.0, WALL_BANNER_Y, WALL_BANNER_Z])
            .into_iter()
            .map(|q| turn(q, turns))
            .collect()
    } else {
        let angle = rotation_degrees(properties);
        place(quads, SIGN_SCALE, [8.0, 0.0, 8.0])
            .into_iter()
            .map(|q| rotate(q, angle))
            .collect()
    }
}

/// The dye colours of banner cloth and sign text, in the order of `DYE_NAMES`.
pub const DYE_NAMES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// The cloth colour of each dye, `0xRRGGBB` (the Minecraft Wiki's dye table).
pub const DYE_CLOTH: [u32; 16] = [
    0xf9fffe, 0xf9801d, 0xc74ebd, 0x3ab3da, 0xfed83d, 0x80c71f, 0xf38baa, 0x474f52, 0x9d9d97,
    0x169c9c, 0x8932b8, 0x3c44aa, 0x835432, 0x5e7c16, 0xb02e26, 0x1d1d21,
];

/// The dye of a banner block (`red_banner`, `blue_wall_banner`) and whether it is a wall banner.
pub fn banner_of(short_name: &str) -> Option<(usize, bool)> {
    let (color, wall) = match short_name.strip_suffix("_wall_banner") {
        Some(color) => (color, true),
        None => (short_name.strip_suffix("_banner")?, false),
    };
    Some((DYE_NAMES.iter().position(|d| *d == color)?, wall))
}

const BED_LEG: f32 = 3.0;
const BED_TOP: f32 = 9.0;
const BED_SLAB: f32 = 6.0;

/// One half of a bed: a 16 by 16 mattress 6 thick with two legs at the
/// outer end. The head half lies toward south, the foot half toward north,
/// so the pair reads as one bed facing south.
fn bed(head: bool) -> (Vec<ShapeQuad>, Vec<[[f32; 3]; 2]>) {
    // The slab, as a model box lying down: its 16 by 16 faces are the top and
    // bottom, its 6 thick faces the sides and ends.
    let min = [0.0, BED_TOP - BED_SLAB, 0.0];
    let max = [16.0, BED_TOP, 16.0];
    let (u, v) = if head { (0.0, 0.0) } else { (0.0, 22.0) };
    let (w, d) = (16.0, BED_SLAB);
    // The outer end is the far end from the other half.
    let outer = if head { SOUTH } else { NORTH };
    let mut quads = vec![
        face(
            min,
            max,
            UP,
            map([u + d, v + d, u + d + w, v + d + 16.0], X, false, Z, true),
        ),
        face(
            min,
            max,
            DOWN,
            map(
                [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + 16.0],
                X,
                false,
                Z,
                true,
            ),
        ),
        // Only the outer end has a picture: the head's in the first square
        // of the strip, the foot's in the second (the other is empty), with
        // the wooden frame along the bottom.
        face(
            min,
            max,
            outer,
            map(
                if head {
                    [u + d, v, u + d + w, v + d]
                } else {
                    [u + d + w, v, u + d + 2.0 * w, v + d]
                },
                X,
                !head,
                Y,
                false,
            ),
        ),
        face(
            min,
            max,
            WEST,
            map([u, v + d, u + d, v + d + 16.0], Y, false, Z, true),
        ),
        face(
            min,
            max,
            EAST,
            map(
                [u + d + w, v + d, u + 2.0 * d + w, v + d + 16.0],
                Y,
                true,
                Z,
                true,
            ),
        ),
    ];
    // The two legs at the outer corners.
    let (leg_u, leg_v) = if head { (50.0, 6.0) } else { (50.0, 0.0) };
    let leg_z = if head { 13.0 } else { 0.0 };
    for (index, x) in [0.0, 13.0].into_iter().enumerate() {
        let leg_v = if index == 0 { leg_v } else { leg_v + 12.0 };
        quads.extend(model_box(
            [x, 0.0, leg_z],
            leg_u,
            leg_v,
            BED_LEG,
            BED_LEG,
            BED_LEG,
        ));
    }
    (quads, vec![[[0.0, 0.0, 0.0], [16.0, BED_TOP, 16.0]]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> Vec<(Box<str>, Box<str>)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    fn bounds(quads: &[ShapeQuad]) -> ([f32; 3], [f32; 3]) {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for corner in quads.iter().flat_map(|q| q.corners) {
            for axis in 0..3 {
                lo[axis] = lo[axis].min(corner[axis]);
                hi[axis] = hi[axis].max(corner[axis]);
            }
        }
        (lo, hi)
    }

    #[test]
    fn only_chests_and_beds_have_a_shape() {
        assert_eq!(texture_of("chest").as_deref(), Some("entity/chest/normal"));
        assert_eq!(
            texture_of("ender_chest").as_deref(),
            Some("entity/chest/ender")
        );
        assert_eq!(texture_of("red_bed").as_deref(), Some("entity/bed/red"));
        assert_eq!(
            texture_of("light_blue_bed").as_deref(),
            Some("entity/bed/light_blue")
        );
        assert_eq!(texture_of("stone"), None);
        assert_eq!(texture_of("crimson_bed"), None);
        assert!(shape_of("dirt", &[]).is_none());
    }

    #[test]
    fn the_chest_is_fourteen_wide_and_fourteen_high() {
        let shape = shape_of("chest", &props(&[("facing", "south")])).unwrap();
        let (lo, hi) = bounds(&shape.quads);
        assert_eq!(lo, [1.0, 0.0, 1.0]);
        assert_eq!(hi, [15.0, 14.0, 16.0], "the latch sticks out in front");
        assert_eq!(shape.boxes, vec![[[1.0, 0.0, 1.0], [15.0, 14.0, 15.0]]]);
        assert_eq!(shape.quads.len(), 18, "body, lid and latch");
    }

    #[test]
    fn every_texture_coordinate_stays_inside_the_texture() {
        for name in ["chest", "red_bed"] {
            for part in ["head", "foot"] {
                for facing in ["north", "south", "east", "west"] {
                    let shape =
                        shape_of(name, &props(&[("facing", facing), ("part", part)])).unwrap();
                    for uv in shape.quads.iter().flat_map(|q| q.uvs) {
                        assert!(
                            (0.0..=TEXTURE_SIZE).contains(&uv[0])
                                && (0.0..=TEXTURE_SIZE).contains(&uv[1]),
                            "{name} {part} {facing}: {uv:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_latch_faces_the_way_the_chest_does() {
        for (facing, direction) in [
            ("south", SOUTH),
            ("west", WEST),
            ("north", NORTH),
            ("east", EAST),
        ] {
            let shape = shape_of("chest", &props(&[("facing", facing)])).unwrap();
            let reach = shape
                .quads
                .iter()
                .filter(|q| q.direction == direction)
                .flat_map(|q| q.corners)
                .map(|c| match direction {
                    SOUTH => c[2] - 8.0,
                    NORTH => 8.0 - c[2],
                    EAST => c[0] - 8.0,
                    _ => 8.0 - c[0],
                })
                .fold(f32::MIN, f32::max);
            assert_eq!(reach, 8.0, "{facing}: the latch touches the block's edge");
        }
    }

    #[test]
    fn the_chest_front_uses_the_front_strip_of_the_texture() {
        let shape = shape_of("chest", &props(&[("facing", "south")])).unwrap();
        // The body's front is the last 14 by 10 rectangle of the side row, the one with the
        // latch's mark (the real client shows the back plain,
        // `1.21.11-shots-displays3/block_entities`).
        let front = shape
            .quads
            .iter()
            .find(|q| q.direction == SOUTH && q.corners[0][1] == 10.0 && q.corners[0][0] == 1.0)
            .unwrap();
        assert_eq!(front.uvs[0], [42.0, 33.0], "top-left");
        assert_eq!(front.uvs[2], [56.0, 43.0], "bottom-right");
        assert_eq!(front.uvs[1], [42.0, 43.0]);
        assert_eq!(front.uvs[3], [56.0, 33.0]);
    }

    #[test]
    fn a_turned_chest_keeps_its_texture_mapping() {
        let south = shape_of("chest", &props(&[("facing", "south")])).unwrap();
        let east = shape_of("chest", &props(&[("facing", "east")])).unwrap();
        for (a, b) in south.quads.iter().zip(&east.quads) {
            assert_eq!(a.uvs, b.uvs);
            assert_ne!(a.corners, b.corners);
        }
        assert_eq!(east.quads[2].direction, EAST);
    }

    #[test]
    fn a_bed_half_is_a_slab_with_two_legs_at_its_outer_end() {
        for (part, leg_z) in [("head", 13.0), ("foot", 0.0)] {
            let shape =
                shape_of("red_bed", &props(&[("facing", "south"), ("part", part)])).unwrap();
            let (lo, hi) = bounds(&shape.quads);
            assert_eq!(lo, [0.0, 0.0, 0.0], "{part}");
            assert_eq!(hi, [16.0, 9.0, 16.0], "{part}");
            assert_eq!(shape.quads.len(), 17, "five slab faces and two legs");
            let legs: Vec<f32> = shape
                .quads
                .iter()
                .filter(|q| q.corners.iter().all(|c| c[1] <= 3.0))
                .filter(|q| q.corners.iter().any(|c| c[1] < 3.0) || q.direction == UP)
                .map(|q| q.corners[0][2])
                .collect();
            assert_eq!(legs.len(), 12);
            assert!(
                legs.iter().all(|z| (*z - leg_z).abs() <= 3.0),
                "{part}: {legs:?}"
            );
            assert_eq!(shape.boxes, vec![[[0.0, 0.0, 0.0], [16.0, 9.0, 16.0]]]);
        }
    }

    #[test]
    fn the_mattress_top_is_the_big_square_of_each_half() {
        let head = shape_of("red_bed", &props(&[("facing", "south"), ("part", "head")])).unwrap();
        let top = head
            .quads
            .iter()
            .find(|q| q.direction == UP && q.corners[0][1] == 9.0)
            .unwrap();
        let (u0, u1) = (
            top.uvs.iter().map(|uv| uv[0]).fold(f32::MAX, f32::min),
            top.uvs.iter().map(|uv| uv[0]).fold(f32::MIN, f32::max),
        );
        let (v0, v1) = (
            top.uvs.iter().map(|uv| uv[1]).fold(f32::MAX, f32::min),
            top.uvs.iter().map(|uv| uv[1]).fold(f32::MIN, f32::max),
        );
        assert_eq!([u0, v0, u1, v1], [6.0, 6.0, 22.0, 22.0]);
        let foot = shape_of("red_bed", &props(&[("facing", "south"), ("part", "foot")])).unwrap();
        let top = foot
            .quads
            .iter()
            .find(|q| q.direction == UP && q.corners[0][1] == 9.0)
            .unwrap();
        assert_eq!(
            top.uvs.iter().map(|uv| uv[1]).fold(f32::MAX, f32::min),
            28.0
        );
    }

    #[test]
    fn the_chest_lid_top_is_the_wood_square_not_the_dark_underside() {
        let shape = shape_of("chest", &props(&[("facing", "south")])).unwrap();
        let top = shape
            .quads
            .iter()
            .find(|q| q.direction == UP && q.corners[0][1] == 14.0)
            .unwrap();
        // The lid strip holds the underside first (u 14 to 28), the top second.
        assert_eq!(top.uvs[0][0].min(top.uvs[2][0]), 28.0);
        assert_eq!(top.uvs[0][0].max(top.uvs[2][0]), 42.0);
    }

    #[test]
    fn double_chest_halves_are_fifteen_wide_and_open_where_they_join() {
        let left = shape_of("chest", &props(&[("facing", "south"), ("type", "left")])).unwrap();
        assert_eq!(left.texture, "entity/chest/normal_left");
        let (lo, hi) = bounds(&left.quads);
        assert_eq!((lo[0], hi[0]), (1.0, 16.0));
        assert!(
            !left
                .quads
                .iter()
                .any(|q| q.direction == EAST
                    && q.corners.iter().all(|c| c[0] == 16.0 && c[2] < 15.5)),
            "no east side on the left half (it joins there)"
        );
        let right = shape_of(
            "trapped_chest",
            &props(&[("facing", "south"), ("type", "right")]),
        )
        .unwrap();
        assert_eq!(right.texture, "entity/chest/trapped_right");
        let (lo, hi) = bounds(&right.quads);
        assert_eq!((lo[0], hi[0]), (0.0, 15.0));
        assert_eq!(right.boxes, vec![[[0.0, 0.0, 1.0], [15.0, 14.0, 15.0]]]);
        assert_eq!(left.quads.len(), 5 + 5 + 6);
        let single = shape_of("ender_chest", &props(&[("type", "left")])).unwrap();
        assert_eq!(
            single.texture, "entity/chest/ender",
            "no double ender chests"
        );
    }

    #[test]
    fn shulker_boxes_fill_the_block_and_turn_their_lid_to_the_facing() {
        assert_eq!(
            texture_of("purple_shulker_box").as_deref(),
            Some("entity/shulker/shulker_purple")
        );
        assert_eq!(
            texture_of("shulker_box").as_deref(),
            Some("entity/shulker/shulker")
        );
        for (facing, axis, high) in [
            ("up", 1, true),
            ("down", 1, false),
            ("north", 2, false),
            ("south", 2, true),
            ("east", 0, true),
            ("west", 0, false),
        ] {
            let shape = shape_of("red_shulker_box", &props(&[("facing", facing)])).unwrap();
            let (lo, hi) = bounds(&shape.quads);
            assert_eq!((lo, hi), ([0.0; 3], [16.0; 3]), "{facing}");
            // The lid is the 12 high box: its far face is the one on the block's edge.
            let edge = if high { 16.0 } else { 0.0 };
            let lid_top = shape.quads.iter().any(|q| {
                q.corners.iter().all(|c| c[axis] == edge) && q.uvs.iter().all(|uv| uv[1] <= 16.0)
            });
            assert!(lid_top, "{facing}");
            for uv in shape.quads.iter().flat_map(|q| q.uvs) {
                assert!(
                    (0.0..=TEXTURE_SIZE).contains(&uv[0]) && (0.0..=TEXTURE_SIZE).contains(&uv[1])
                );
            }
        }
    }

    #[test]
    fn a_sign_out_of_range_has_no_board_but_keeps_its_outline() {
        for name in [
            "oak_sign",
            "birch_wall_sign",
            "oak_hanging_sign",
            "oak_wall_hanging_sign",
        ] {
            let full = shape_of(name, &[]).unwrap();
            let bare = lidless_shape_of(name, &[]).unwrap();
            assert!(!full.quads.is_empty(), "{name}");
            assert!(bare.quads.is_empty(), "{name}");
            assert_eq!(bare.boxes, full.boxes, "{name}");
        }
    }

    #[test]
    fn every_sign_kind_of_every_wood_has_a_shape_on_its_own_texture() {
        for wood in SIGN_WOODS {
            for (suffix, hanging) in [
                ("sign", false),
                ("wall_sign", false),
                ("hanging_sign", true),
                ("wall_hanging_sign", true),
            ] {
                let shape = shape_of(&format!("{wood}_{suffix}"), &[]).unwrap();
                let expect = if hanging {
                    format!("entity/signs/hanging/{wood}")
                } else {
                    format!("entity/signs/{wood}")
                };
                assert_eq!(shape.texture, expect);
            }
        }
        assert_eq!(sign_of("oak_planks"), None);
        assert_eq!(sign_of("oak_sign"), Some(("oak", SignKind::Standing)));
        assert_eq!(
            sign_of("pale_oak_wall_hanging_sign"),
            Some(("pale_oak", SignKind::WallHanging))
        );
    }

    #[test]
    fn a_standing_sign_is_a_board_one_block_wide_on_a_post() {
        let shape = shape_of("oak_sign", &props(&[("rotation", "0")])).unwrap();
        let (lo, hi) = bounds(&shape.quads);
        assert!(
            (lo[0] - 0.0).abs() < 1e-4 && (hi[0] - 16.0).abs() < 1e-4,
            "{lo:?} {hi:?}"
        );
        assert_eq!(lo[1], 0.0);
        assert!((hi[1] - 17.333_334).abs() < 1e-3);
        assert_eq!(shape.quads.len(), 12);
        for quad in &shape.quads {
            for uv in quad.uvs {
                assert!(uv[0] <= 64.0 && uv[1] <= 32.0, "{uv:?}");
            }
        }
    }

    #[test]
    fn a_standing_sign_turns_with_its_rotation() {
        let south = shape_of("oak_sign", &props(&[("rotation", "0")])).unwrap();
        let north = shape_of("oak_sign", &props(&[("rotation", "8")])).unwrap();
        let (_, south_hi) = bounds(&south.quads[..6]);
        let (_, north_hi) = bounds(&north.quads[..6]);
        assert!((south_hi[0] - north_hi[0]).abs() < 1e-3);
        // The board's front is the south face at rotation 0 and the north face at 8.
        assert_eq!(south.quads[2].direction, SOUTH);
        assert_eq!(north.quads[2].direction, NORTH);
        let east = shape_of("oak_sign", &props(&[("rotation", "12")])).unwrap();
        assert_eq!(east.quads[2].direction, EAST);
    }

    #[test]
    fn a_wall_sign_hugs_the_wall_behind_it() {
        let shape = shape_of("oak_wall_sign", &props(&[("facing", "north")])).unwrap();
        let (lo, hi) = bounds(&shape.quads);
        assert!(hi[2] > 15.5 && lo[2] > 14.0, "{lo:?} {hi:?}");
        assert!((hi[1] - lo[1] - 8.0).abs() < 1e-3);
    }

    #[test]
    fn mob_heads_are_eight_pixel_cubes() {
        let skull = shape_of("zombie_head", &props(&[("rotation", "0")])).unwrap();
        assert_eq!(skull.texture, "entity/zombie/zombie");
        let near = |(lo, hi): ([f32; 3], [f32; 3]), (a, b): ([f32; 3], [f32; 3])| {
            (0..3).all(|i| (lo[i] - a[i]).abs() < 1e-3 && (hi[i] - b[i]).abs() < 1e-3)
        };
        assert!(near(
            bounds(&skull.quads),
            ([4.0, 0.0, 4.0], [12.0, 8.0, 12.0])
        ));
        let wall = shape_of("skeleton_wall_skull", &props(&[("facing", "south")])).unwrap();
        assert!(near(
            bounds(&wall.quads),
            ([4.0, 4.0, 0.0], [12.0, 12.0, 8.0])
        ));
        assert_eq!(skull_of("dragon_head").map(|s| s.tile), Some(DRAGON_TILE));
        assert_eq!(
            skull_of("player_wall_head"),
            Some(Skull {
                tile: "entity/player/wide/steve",
                wall: true,
                wide: false
            })
        );
    }

    #[test]
    fn only_the_outer_end_of_a_bed_half_has_a_picture() {
        let head = shape_of("red_bed", &props(&[("facing", "south"), ("part", "head")])).unwrap();
        let foot = shape_of("red_bed", &props(&[("facing", "south"), ("part", "foot")])).unwrap();
        let end = |shape: &Shape, direction: u8| {
            shape.quads[..5].iter().any(|q| q.direction == direction)
        };
        assert!(end(&head, SOUTH) && !end(&head, NORTH));
        assert!(end(&foot, NORTH) && !end(&foot, SOUTH));
    }

    #[test]
    fn a_hanging_sign_has_chains_above_its_board_inside_the_block() {
        for attached in ["false", "true"] {
            let shape = shape_of(
                "oak_hanging_sign",
                &props(&[("rotation", "0"), ("attached", attached)]),
            )
            .unwrap();
            // The board's six faces, then at least four flat chain faces.
            assert!(shape.quads.len() >= 6 + 4, "{attached}");
            let chain_quads = &shape.quads[6..];
            for q in chain_quads {
                for c in q.corners {
                    assert!(c.iter().all(|v| (-0.01..=16.01).contains(v)), "{c:?}");
                    assert!((10.0..=16.0).contains(&c[1]), "{c:?}");
                }
                for uv in q.uvs {
                    assert!((0.0..=26.0).contains(&uv[0]) && (6.0..=12.0).contains(&uv[1]));
                }
            }
        }
        let straight = shape_of("oak_hanging_sign", &props(&[("attached", "false")])).unwrap();
        let arch = shape_of("oak_hanging_sign", &props(&[("attached", "true")])).unwrap();
        assert_eq!(arch.quads.len(), 6 + 4);
        assert_eq!(straight.quads.len(), 6 + 8);
    }

    #[test]
    fn a_wall_hanging_sign_chains_reach_the_beam() {
        let shape = shape_of("oak_wall_hanging_sign", &props(&[("facing", "south")])).unwrap();
        assert_eq!(shape.quads.len(), 12 + 8);
    }

    #[test]
    fn a_piglin_head_has_a_snout_tusks_and_ears() {
        let piglin = shape_of("piglin_head", &props(&[("rotation", "0")])).unwrap();
        let skeleton = shape_of("skeleton_skull", &props(&[("rotation", "0")])).unwrap();
        assert_eq!(skeleton.quads.len(), 6);
        assert_eq!(piglin.quads.len(), 6 + 6 + 12 + 12);
        for q in &piglin.quads {
            for uv in q.uvs {
                assert!((0.0..=64.0).contains(&uv[0]) && (0.0..=64.0).contains(&uv[1]));
            }
        }
    }

    #[test]
    fn a_shut_shulker_lid_is_the_lid_of_the_closed_box_and_an_open_one_rises_and_spins() {
        let props: Vec<(Box<str>, Box<str>)> = vec![("facing".into(), "up".into())];
        let closed = shape_of("shulker_box", &props).unwrap();
        let lid = shulker_lid_of("shulker_box", &props).unwrap();
        let mut quads = Vec::new();
        shulker_lid_quads_into(&mut quads, &lid, 0.0);
        let base = shulker_base().len();
        assert_eq!(quads.len(), closed.quads.len() - base);
        for (a, b) in quads.iter().zip(&closed.quads[base..]) {
            for (p, q) in a.corners.iter().zip(&b.corners) {
                assert!((0..3).all(|i| (p[i] - q[i]).abs() < 1e-4));
            }
        }
        // Fully open: 8 sixteenths higher, and turned three quarters round, so the lid's corner
        // that began at the north west is at the south west.
        shulker_lid_quads_into(&mut quads, &lid, 1.0);
        let top = quads
            .iter()
            .flat_map(|q| q.corners)
            .map(|c| c[1])
            .fold(0.0, f32::max);
        assert!((top - 24.0).abs() < 1e-3);
        // The body without its lid is the base alone.
        let lidless = lidless_shape_of("shulker_box", &props).unwrap();
        assert_eq!(lidless.quads.len(), base);
        assert!(shulker_lid_of("stone", &props).is_none());
    }

    #[test]
    fn a_banner_flag_waves_once_every_hundred_ticks_and_differs_by_position() {
        let at = [3, 70, -5];
        assert!((banner_wave(at, 0.0) - banner_wave(at, 100.0)).abs() < 1e-6);
        assert!((banner_wave(at, 10.5) - banner_wave(at, 110.5)).abs() < 1e-6);
        let waves: Vec<f32> = (0..100).map(|t| banner_wave(at, f64::from(t))).collect();
        let (lo, hi) = waves
            .iter()
            .fold((1.0f32, -1.0f32), |(lo, hi), &w| (lo.min(w), hi.max(w)));
        assert!((hi - -0.0025).abs() < 1e-3 && (lo - -0.0225).abs() < 1e-3);
        assert!(banner_wave([0, 0, 0], 0.0) != banner_wave([1, 0, 0], 0.0));
        // The flag leans about its top edge: the top stays, the bottom moves.
        let props: Vec<(Box<str>, Box<str>)> = vec![("rotation".into(), "0".into())];
        let still = banner_quads(false, &props);
        let leaning = banner_quads_waving(false, &props, -0.0225);
        let n = still.len();
        let (a, b) = (&still[n - 6..], &leaning[n - 6..]);
        let lowest = |q: &[ShapeQuad]| {
            q.iter()
                .flat_map(|q| q.corners)
                .min_by(|x, y| x[1].total_cmp(&y[1]))
                .unwrap()
        };
        assert!((lowest(a)[2] - lowest(b)[2]).abs() > 0.01);
        assert_eq!(still[..n - 6], leaning[..n - 6]);
    }

    #[test]
    fn a_lidless_chest_keeps_the_body_and_the_lid_alone_has_the_rest() {
        let props = props(&[("facing", "north")]);
        let whole = shape_of("chest", &props).unwrap();
        let body = lidless_shape_of("chest", &props).unwrap();
        let lid = chest_lid_of("chest", &props).unwrap();
        assert_eq!(body.quads.len(), 6, "a body is six faces");
        assert_eq!(lid.quads.len(), whole.quads.len() - body.quads.len());
        assert_eq!(body.boxes, whole.boxes);
        assert!(lidless_shape_of("stone", &props).is_none());
        assert!(chest_lid_of("shulker_box", &props).is_none());
    }

    #[test]
    fn a_shut_lid_lies_where_the_whole_chest_has_it() {
        for facing in ["south", "west", "north", "east"] {
            let props = props(&[("facing", facing)]);
            let whole = shape_of("chest", &props).unwrap();
            let lid = chest_lid_of("chest", &props).unwrap();
            let mut out = Vec::new();
            lid_quads_into(&mut out, &lid, 0.0);
            let tail = &whole.quads[whole.quads.len() - out.len()..];
            for (a, b) in out.iter().zip(tail) {
                for (p, q) in a.corners.iter().zip(&b.corners) {
                    for k in 0..3 {
                        assert!((p[k] - q[k]).abs() < 1e-4, "{facing} {a:?} {b:?}");
                    }
                }
                assert_eq!(a.direction, b.direction);
            }
        }
    }

    #[test]
    fn an_open_lid_stands_up_at_the_back_of_the_chest() {
        let lid = chest_lid_of("chest", &props(&[("facing", "south")])).unwrap();
        let mut out = Vec::new();
        lid_quads_into(&mut out, &lid, std::f32::consts::FRAC_PI_2);
        let (low, high) = out
            .iter()
            .flat_map(|q| q.corners)
            .fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                (lo.min(p[1]), hi.max(p[1]))
            });
        // The lid is 14 deep and the latch reaches 1 further: stood on its hinge at 9 it
        // reaches up to 24 sixteenths.
        assert!((high - 24.0).abs() < 1e-3, "{high}");
        assert!(low > 8.9, "{low}");
        for q in &out {
            for p in q.corners {
                // Behind the front of the chest: the lid leans back over its hinge.
                assert!(p[2] <= 3.01, "{p:?}");
            }
        }
    }

    #[test]
    fn a_player_head_is_drawn_by_the_entity_pass_with_a_hat_layer() {
        let shape = shape_of("player_head", &props(&[("rotation", "0")])).unwrap();
        assert!(shape.quads.is_empty());
        assert_eq!(shape.boxes.len(), 1);
        let skull = skull_of("player_head").unwrap();
        let quads = player_head_quads(skull, &props(&[("rotation", "0")]));
        assert_eq!(quads.len(), 12);
        // The hat layer is a hair wider than the head and uses the second texture box.
        let (head, hat) = quads.split_at(6);
        let width = |q: &[ShapeQuad]| {
            let xs = q.iter().flat_map(|q| q.corners.map(|c| c[0]));
            xs.clone().fold(f32::MIN, f32::max) - xs.fold(f32::MAX, f32::min)
        };
        assert!(width(hat) > width(head) && width(hat) < width(head) + 1.0);
        assert!(hat.iter().all(|q| q.uvs.iter().all(|uv| uv[0] >= 32.0)));
    }
}
