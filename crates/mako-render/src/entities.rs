use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat3, Mat4, Vec3};
use mako_assets::{
    ARMOUR_HEIGHT, ARMOUR_TEXTURES, ARMOUR_WIDTH, GLINT_SIZE, GUI_ATLAS_HEIGHT, GUI_ATLAS_SIZE,
    GUI_FONT, GUI_GALACTIC, GUI_ICONS, GUI_ICONS_EXTRA_HEIGHT, GUI_ICONS_EXTRA_TOP, GUI_SKULL_TOP,
    GUI_WINDOWS_TOP, HeldModel, Image, MOB_AREA_HEIGHT, MOB_ORIGINS, MOB_TEXTURE_COUNT,
    MOB_TEXTURES, SKULL_TEXTURE_AT, TINT_NONE,
};
use mako_world::SkinModel;
use wgpu::util::DeviceExt;

use crate::badge::{BADGE_ADVANCE, BADGE_RUNS, Badge};
use crate::cosmetic_animation::Animation;
use crate::cosmetic_model::{Attach, CosmeticModel};
use crate::daylight::{FogUniform, Lamp};
use crate::deferred::Deferred;
use crate::first_person::MapArms;
use crate::frame_arena::{ArenaSlice, FrameArena};
use crate::frame_uniforms::{FrameUniforms, Slot, ViewUniform};
use crate::hearts::{self, HeartBar};
use crate::player_model::{
    ARMOUR_OVERLAY_GROW, ARMOUR_SLOTS, ArmPose, CAPE_BOX, CAPE_SEGMENTS, CapeShape, FACE_POINTS,
    INVENTORY_DEPTH, InventoryLook, MODEL_LIFT, MODEL_SCALE, PARTS, PIXEL, PartKind, PlayerPose,
    Skeleton, SkinBox, armour_boxes, armour_layer, box_faces, box_points, box_uvs, cape_rows,
    corpse_root_matrix, display_matrix, entity_lights, entity_shade, hand_matrix, inventory_light,
    inventory_matrix, lit, old_held_matrix, render_feet, root_matrix, skin_boxes,
    sleep_root_matrix,
};
use crate::quad_indices::{ENTITY_QUAD_WINDING, QuadIndices};
use crate::queue_gate::GatedQueue;
use crate::ui::Color;

pub const SHEET_WIDTH: u32 = 2048;
const SKIN_AREA_HEIGHT: u32 = 768;
const ARMOUR_TOP: u32 = SKIN_AREA_HEIGHT;
const ARMOUR_AREA_HEIGHT: u32 = 64;
pub(crate) const GUI_TOP: u32 = ARMOUR_TOP + ARMOUR_AREA_HEIGHT;
pub(crate) const MOB_TOP: u32 = GUI_TOP + GUI_ATLAS_SIZE;
const GLINT_TOP: u32 = MOB_TOP + MOB_AREA_HEIGHT;
const MAP_TOP: u32 = GLINT_TOP + GLINT_SIZE;
const MAP_COLUMNS: u32 = SHEET_WIDTH / MAP_PIXELS;
const MAP_SLOT_ROWS: u32 = (MAP_SLOTS as u32).div_ceil(MAP_COLUMNS);
const MAP_AREA_HEIGHT: u32 = MAP_SLOT_ROWS * MAP_PIXELS + BORDER_TEXTURE_SIZE;
const BANNER_BAND_TOP: u32 = GUI_GALACTIC.y;
const BANNER_BAND_HEIGHT: u32 = GUI_WINDOWS_TOP - GUI_GALACTIC.y;
const BANNER_TOP: u32 = MAP_TOP + MAP_AREA_HEIGHT;
pub(crate) const ENTITY_ICONS_TOP: u32 = BANNER_TOP + BANNER_BAND_HEIGHT;
pub const SHEET_HEIGHT: u32 = ENTITY_ICONS_TOP + GUI_ICONS_EXTRA_HEIGHT;
const _: () = assert!(SHEET_HEIGHT <= 8192);
pub const HD_CAPES: u16 = 3;
const FLOATING_MODEL_TILT: f32 = 24.0;

pub const HD_CAPE_SCALE: u32 = 15;
pub const HD_CAPE_WIDTH: u32 = 22 * HD_CAPE_SCALE;
pub const HD_CAPE_HEIGHT: u32 = 17 * HD_CAPE_SCALE;
pub const HD_CAPE_FRONT: (u32, u32) = (10 * HD_CAPE_SCALE, 16 * HD_CAPE_SCALE);
const HD_CAPE_ROWS: u32 = HD_CAPE_HEIGHT.div_ceil(SKIN_SIZE);
const HD_CAPE_TOP: u32 = SKIN_AREA_HEIGHT - HD_CAPE_ROWS * SKIN_SIZE;
const _: () = assert!(HD_CAPES as u32 * HD_CAPE_WIDTH <= SHEET_WIDTH);
pub const COSMETIC_TEXTURE_SIZE: u32 = SKIN_SIZE;
const COSMETIC_ROWS: u32 = 2;
pub const COSMETIC_TEXTURES: u16 = (COLUMNS * COSMETIC_ROWS) as u16;
const COSMETIC_TOP: u32 = HD_CAPE_TOP - COSMETIC_ROWS * SKIN_SIZE;

fn cosmetic_origin(index: u16) -> (u32, u32) {
    let index = u32::from(index.min(COSMETIC_TEXTURES - 1));
    (
        index % COLUMNS * COSMETIC_TEXTURE_SIZE,
        COSMETIC_TOP + index / COLUMNS * COSMETIC_TEXTURE_SIZE,
    )
}

pub const fn hd_cape_slot(index: u16) -> u16 {
    u16::MAX - index
}

fn hd_cape_index(slot: u16) -> Option<u16> {
    (slot > u16::MAX - HD_CAPES).then_some(u16::MAX - slot)
}

fn hd_cape_origin(index: u16) -> (u32, u32) {
    (u32::from(index) * HD_CAPE_WIDTH, HD_CAPE_TOP)
}
pub const MAP_SLOTS: u16 = 216;
pub const MAP_PIXELS: u32 = 128;
const SNEAK_HELD_DROP: f32 = 0.203_125;
const GHOST_ALPHA: f32 = 0.15;
pub(crate) const HEAD_ITEM_LIFT: f32 = 0.25;
const STUCK_ARROW_SEED: u64 = 0x9E37_79B9_7F4A_7C15;
const MAX_STUCK_ARROWS: u8 = 32;
const BLOCK_ON_HEAD: f32 = 0.625;
const SKULL_ON_HEAD: f32 = 0.593_75;
const SKULL_HAT_GROW: f32 = 0.25;
const MAP_ART_TOP: u32 = MAP_TOP + MAP_SLOT_ROWS * MAP_PIXELS;
const BORDER_ORIGIN: (u32, u32) = (0, MAP_ART_TOP);
pub const BORDER_TEXTURE_SIZE: u32 = 256;
const MAP_BACKGROUND_ORIGIN: (u32, u32) = (BORDER_TEXTURE_SIZE, MAP_ART_TOP);
const MAP_ICONS_ORIGIN: (u32, u32) = (BORDER_TEXTURE_SIZE + MAP_PIXELS, MAP_ART_TOP);
pub const SKIN_SIZE: u32 = 64;
pub(crate) const SKULL_SKIN_ROWS: u32 = 16;
const STEVE_ORIGIN: (u32, u32) = (0, 0);
const ALEX_ORIGIN: (u32, u32) = (64, 0);
const FONT_ORIGIN: (u32, u32) = (128, 0);
const TOP_SLOT_COLUMN: u32 = 4;
const TOP_SLOT_ROWS: u32 = 2;
const COLUMNS: u32 = SHEET_WIDTH / SKIN_SIZE;
const TOP_SLOTS: u32 = (COLUMNS - TOP_SLOT_COLUMN) * TOP_SLOT_ROWS;
pub const SKIN_SLOTS: u16 = (TOP_SLOTS
    + COLUMNS * (SKIN_AREA_HEIGHT / SKIN_SIZE - TOP_SLOT_ROWS - HD_CAPE_ROWS - COSMETIC_ROWS))
    as u16;

fn map_slot_origin(slot: u16) -> (u32, u32) {
    let slot = u32::from(slot);
    (
        slot % MAP_COLUMNS * MAP_PIXELS,
        MAP_TOP + slot / MAP_COLUMNS * MAP_PIXELS,
    )
}

pub fn slot_origin(slot: u16) -> (u32, u32) {
    let slot = u32::from(slot.min(SKIN_SLOTS - 1));
    if slot < TOP_SLOTS {
        let per_row = COLUMNS - TOP_SLOT_COLUMN;
        (
            (TOP_SLOT_COLUMN + slot % per_row) * SKIN_SIZE,
            slot / per_row * SKIN_SIZE,
        )
    } else {
        let slot = slot - TOP_SLOTS;
        (
            slot % COLUMNS * SKIN_SIZE,
            (TOP_SLOT_ROWS + slot / COLUMNS) * SKIN_SIZE,
        )
    }
}

pub(crate) fn skull_gui_origin(slot: u16) -> (u32, u32) {
    const COLUMNS: u32 = GUI_ATLAS_SIZE / SKIN_SIZE;
    const {
        assert!(
            (SKIN_SLOTS as u32).div_ceil(COLUMNS) * SKULL_SKIN_ROWS
                <= GUI_ATLAS_HEIGHT - GUI_SKULL_TOP
        )
    };
    (
        u32::from(slot) % COLUMNS * SKIN_SIZE,
        GUI_SKULL_TOP + u32::from(slot) / COLUMNS * SKULL_SKIN_ROWS,
    )
}

pub const LAYER_JACKET: u8 = 0x02;
pub fn skull_gui_uv_shift(slot: u16) -> [f32; 2] {
    let (x, y) = skull_gui_origin(slot);
    [
        x as f32 - SKULL_TEXTURE_AT.0 as f32,
        y as f32 - SKULL_TEXTURE_AT.1 as f32,
    ]
}

pub const LAYER_LEFT_SLEEVE: u8 = 0x04;
pub const LAYER_RIGHT_SLEEVE: u8 = 0x08;
pub const LAYER_LEFT_PANTS: u8 = 0x10;
pub const LAYER_RIGHT_PANTS: u8 = 0x20;
pub const LAYER_HAT: u8 = 0x40;

fn layer_bit(part: PartKind) -> u8 {
    match part {
        PartKind::Head => LAYER_HAT,
        PartKind::Body => LAYER_JACKET,
        PartKind::RightArm => LAYER_RIGHT_SLEEVE,
        PartKind::LeftArm => LAYER_LEFT_SLEEVE,
        PartKind::RightLeg => LAYER_RIGHT_PANTS,
        PartKind::LeftLeg => LAYER_LEFT_PANTS,
    }
}
const GLYPH_CELL: f32 = 8.0;
pub const NAME_TAG_SCALE: f32 = 1.6 / 60.0;
const SNEAK_LABEL_SHIFT: f32 = 9.375;
const LABEL_BACKGROUND: Color = [0.0, 0.0, 0.0, 0.25];
const LABEL_FAINT_ALPHA: f32 = 32.0 / 255.0;
const LABEL_SHADOW_FACTOR: f32 = 0.25;
const LABEL_BASELINE: f32 = 8.0;
const LABEL_SCALE_RANGE: (f32, f32) = (0.5, 2.0);
const HURT_TINT: f32 = 0.3;
const PLAIN_COLOR: Color = [0.03, 0.45, 1.0, 1.0];

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub(crate) struct EntityVertex {
    pub(crate) pos: [f32; 3],
    uv: [f32; 2],
    color: Color,
    extra: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    Model = 0,
    Translucent = 1,
    SeeThrough = 2,
    DepthOnly = 3,
    Label = 4,
    Glint = 5,
    Emissive = 6,
    Border = 7,
}

const LAYERS: usize = 8;
const INITIAL_ENTITY_QUADS: u32 = 16_384;
/// Atlas texels per glint tile on 1.8.9 items: a 16 pixel icon shows a quarter of the picture.
pub(crate) const GLINT_TEXELS_PER_TILE: f32 = 64.0;
/// Marks worn armour for `fs_glint`, which draws it at other angles and a third of the scale.
const WORN_GLINT: f32 = 0.5;
/// The glint over armour is this much of the tint it has over items.
const ARMOUR_GLINT_STRENGTH: f32 = 0.76;
/// Armour textures per second the two layers over armour move down the texture.
const ARMOUR_GLINT_SPEEDS: [f32; 2] = [0.4, 1.6];
const GLINT_VANILLA_TINT: [f32; 3] = [0.5, 0.25, 0.8];
/// Seconds per tile of the two glint layers, the same as `ui.wgsl`
/// `glint_color`; the second layer runs the other way.
const GLINT_LAYER_PERIODS: [f32; 2] = [3.0, -4.873];

/// The scroll of the two glint layers in tiles at `seconds` on the glint clock:
/// first layer in `x, y`, second in `z, w`. Wrapped to one tile so the shader
/// keeps its precision however long the clock runs.
pub(crate) fn glint_offsets(seconds: f32) -> [f32; 4] {
    let t = if seconds.is_finite() { seconds } else { 0.0 };
    let [a, b] = GLINT_LAYER_PERIODS.map(|period| (t / period).rem_euclid(1.0));
    [a, 0.0, b, 0.0]
}

/// The same for armour: its layers move along the armour texture, turned by 30
/// and -30 degrees and a third as large.
fn worn_glint_offsets(seconds: f32) -> [f32; 4] {
    let t = if seconds.is_finite() { seconds } else { 0.0 };
    let [a, b] = ARMOUR_GLINT_SPEEDS.map(|speed| t * speed / 3.0);
    let (sin, cos) = 30f32.to_radians().sin_cos();
    [-sin * a, cos * a, sin * b, cos * b].map(|o| o.rem_euclid(1.0))
}

/// What the entity shader sees in its frame uniform: the shared view and the
/// glint scroll, which the shader adds to the static glint coordinates.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct EntityFrame {
    view: ViewUniform,
    glint: [f32; 4],
    worn_glint: [f32; 4],
}

const ENTITY_FRAME_SIZE: u64 = std::mem::size_of::<EntityFrame>() as u64;

#[derive(Debug, Default)]
pub(crate) struct Batch {
    pub(crate) vertices: Vec<EntityVertex>,
}

/// Only allocated for world or hand meshes drawn by a shader pack.
#[derive(Debug, Default)]
struct PackPaints {
    layers: [Vec<Paint>; BODY_LAYERS],
    /// Light already in the submitted color, when different from the mesh lamp.
    baked: Option<Lamp>,
}

/// What a shader pack gets of a quad instead of its lit color.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Paint {
    /// Without the light and the shade of the face.
    color: Color,
    /// Block light and sky light, from 0 to 15.
    light: [u8; 2],
}

impl Batch {
    pub(crate) fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn quad_count(&self) -> usize {
        self.vertices.len() / 4
    }

    #[cfg(test)]
    pub(crate) fn index_count(&self) -> usize {
        self.quad_count() * 6
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cape {
    pub slot: u16,
    pub shape: CapeShape,
}

/// A model cosmetic a player wears, with the slot of its texture in the cosmetic band of the entity sheet.
#[derive(Debug, Clone)]
pub struct WornModel {
    pub model: std::sync::Arc<CosmeticModel>,
    pub texture: u16,
    pub over_armour: bool,
    pub replaces_helmet: bool,
    /// How far through the loop of the model's animation this wearer is, from 0 to 1.
    pub phase: f32,
}

pub const LEATHER_DEFAULT: u32 = 0xa06540;
const LEATHER_MATERIAL: u8 = 0;
const GLOW_FLOOR: f32 = 0.82;
const AURA: [(f32, f32); 2] = [(0.3, 0.2), (0.75, 0.08)];
const TEXEL_MIDDLE: [f32; 2] = [0.5; 2];
const SPARKLE_EDGE: f32 = 0.75;
const SPARKLE_SHARPEN: f32 = 1.6;
const SPARKLE_FAINTEST: f32 = 0.08;
const CUBE_FACES: [[u8; 4]; 6] = [
    [0, 1, 3, 2],
    [4, 6, 7, 5],
    [0, 2, 6, 4],
    [1, 5, 7, 3],
    [0, 4, 5, 1],
    [2, 3, 7, 6],
];
const OVERLAY_LAYERS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Armour {
    pub material: u8,
    pub dye: Option<u32>,
    pub enchanted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandArm {
    pub model: SkinModel,
    pub skin: Option<u16>,
    pub textured: bool,
    pub sleeve: bool,
    pub light: Mat3,
}

#[derive(Debug, Clone, Copy)]
pub struct MapCard<'a> {
    pub slot: u16,
    pub icons: &'a [MapCardIcon],
}

#[derive(Clone, Copy)]
pub enum FrameContent<'a> {
    Empty,
    Item(&'a HeldItem<'a>),
    Map(Option<&'a MapCard<'a>>),
}

pub fn shown_in_frames(icon_kind: u8) -> bool {
    !matches!(icon_kind, 0 | 2 | 3 | 6 | 7)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapCardIcon {
    pub kind: u8,
    pub rotation: u8,
    pub x: i8,
    pub z: i8,
}

#[derive(Debug, Clone, Copy)]
pub struct HeldItem<'a> {
    pub model: &'a HeldModel,
    pub enchanted: bool,
    pub uv_shift: [f32; 2],
    pub skull_skin: Option<u16>,
    pub tints: [Color; 5],
}

#[derive(Debug, Clone, Copy)]
pub struct HeadItem<'a> {
    pub held: HeldItem<'a>,
    pub skull: bool,
}

pub(crate) fn head_item_matrix(crown: &HeadItem<'_>) -> Mat4 {
    head_item_lifted(crown, HEAD_ITEM_LIFT)
}

/// An item in the helmet slot, in the space of the head. A block follows the `head` display of its model, which
/// resource packs use for hats; skulls have their own place.
pub(crate) fn head_item_lifted(crown: &HeadItem<'_>, lift: f32) -> Mat4 {
    let (scale, item) = if crown.skull {
        let centre = Vec3::new(0.5, 1.0, 0.5);
        (SKULL_ON_HEAD, Mat4::from_translation(-centre))
    } else {
        (BLOCK_ON_HEAD, display_matrix(&crown.held.model.head))
    };
    Mat4::from_translation(Vec3::new(0.0, -lift, 0.0))
        * Mat4::from_rotation_y(std::f32::consts::PI)
        * Mat4::from_scale(Vec3::new(scale, -scale, -scale))
        * item
}

fn hidden_by_gear(
    item: &WornModel,
    armour: &[Option<Armour>; ARMOUR_SLOTS],
    crowned: bool,
) -> bool {
    if item.over_armour {
        return false;
    }
    let attach = item.model.attach();
    if crowned && attach == Attach::Head {
        return true;
    }
    !replaces_helmet(item, crowned)
        && attach
            .armour_slot()
            .is_some_and(|slot| armour[slot].is_some())
}

fn replaces_helmet(item: &WornModel, crowned: bool) -> bool {
    item.replaces_helmet && !item.over_armour && !crowned && item.model.attach() == Attach::Head
}

fn texel_of(origin: (u32, u32), uv: [[f32; 2]; 4]) -> [f32; 2] {
    let middle = |axis: usize| (uv.iter().map(|at| at[axis]).sum::<f32>() / 4.0).floor();
    [origin.0 as f32 + middle(0), origin.1 as f32 + middle(1)]
}

fn fit_square(image: &Image, size: u32) -> Option<Vec<u8>> {
    let side = image.width;
    let valid = (1..=4096).contains(&side)
        && image.height >= side
        && image.rgba.len() >= (side * side * 4) as usize;
    if !valid {
        return None;
    }
    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let from = ((y * side / size) * side + x * side / size) as usize * 4;
            let to = (y * size + x) as usize * 4;
            out[to..to + 4].copy_from_slice(&image.rgba[from..from + 4]);
        }
    }
    Some(out)
}

fn armour_origin(index: usize) -> (u32, u32) {
    (index as u32 * ARMOUR_WIDTH, ARMOUR_TOP)
}

fn unpack(color: u32) -> Color {
    let channel = |shift: u32| ((color >> shift) & 0xff) as f32 / 255.0;
    [channel(16), channel(8), channel(0), 1.0]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerInstance {
    pub position: Vec3,
    pub body_yaw: f32,
    pub pose: PlayerPose,
    pub model: SkinModel,
    pub textured: bool,
    pub hurt: bool,
    pub death: f32,
    pub skin: Option<u16>,
    pub cape: Option<Cape>,
    pub layers: u8,
    pub local: bool,
    pub armour: [Option<Armour>; ARMOUR_SLOTS],
}

/// Meshes built on other threads. In every layer they are drawn after the first `at` vertices of
/// the mesh that holds them and before the rest, so they are not copied into it.
#[derive(Debug, Default)]
struct Inserted {
    /// Shared with the queue while their vertices wait to be written.
    parts: Vec<Arc<EntityMesh>>,
    /// Parts of an earlier frame the queue still held when they were wanted again.
    held: Vec<Arc<EntityMesh>>,
    used: usize,
    at: [usize; LAYERS],
}

#[derive(Debug)]
pub struct EntityMesh {
    pub(crate) batches: [Batch; LAYERS],
    inserted: Inserted,
    /// The light that the quads made from here on are multiplied with.
    pub(crate) lamp: Lamp,
    pack: Option<Box<PackPaints>>,
    glint_on: bool,
    glint_tint: [f32; 3],
    old_held: bool,
    armour_hurt: bool,
    ghost: bool,
    hd_capes: u8,
    still_capes: bool,
    worn: Vec<WornModel>,
    /// 3D skin layers per skin slot, classic and slim (`skin_mesh`).
    skin_meshes: std::collections::HashMap<u16, [Option<Arc<crate::skin_mesh::SkinMesh>>; 2]>,
    /// The camera, for the distance at which skin meshes give way to the flat layer; `None` draws them at any range.
    eye: Option<Vec3>,
    /// Whether the player drawn now is close enough for its skin mesh.
    mesh_here: bool,
    /// The integer block world positions in this mesh are relative to; zero
    /// means absolute positions.
    origin: IVec3,
    /// Builds boxes the slow, plain way that the fast one is compared with.
    #[cfg(test)]
    pub(crate) reference: bool,
}

impl Default for EntityMesh {
    fn default() -> Self {
        Self {
            batches: Default::default(),
            inserted: Inserted::default(),
            lamp: Lamp::FULL,
            pack: None,
            glint_on: false,
            glint_tint: GLINT_VANILLA_TINT,
            old_held: false,
            armour_hurt: false,
            ghost: false,
            hd_capes: 0,
            still_capes: false,
            worn: Vec::new(),
            skin_meshes: std::collections::HashMap::new(),
            eye: None,
            mesh_here: true,
            origin: IVec3::ZERO,
            #[cfg(test)]
            reference: false,
        }
    }
}

fn held_uv(u: f32, v: f32) -> [f32; 2] {
    if v >= GUI_ICONS_EXTRA_TOP as f32 {
        sheet_uv((0, ENTITY_ICONS_TOP - GUI_ICONS_EXTRA_TOP), u, v)
    } else if v >= BANNER_BAND_TOP as f32 {
        sheet_uv((0, BANNER_TOP - BANNER_BAND_TOP), u, v)
    } else {
        sheet_uv((0, GUI_TOP), u, v)
    }
}

pub(crate) fn sheet_uv(origin: (u32, u32), u: f32, v: f32) -> [f32; 2] {
    [
        (origin.0 as f32 + u) / SHEET_WIDTH as f32,
        (origin.1 as f32 + v) / SHEET_HEIGHT as f32,
    ]
}

impl EntityMesh {
    pub fn lamp(&self) -> Lamp {
        self.lamp
    }

    pub(crate) fn lamp_rgb(&self) -> [f32; 3] {
        self.lamp.rgb
    }

    /// Sets the 3D skin layers of a skin slot (classic, slim); `None` for both clears them.
    pub fn set_skin_mesh(
        &mut self,
        slot: u16,
        meshes: [Option<Arc<crate::skin_mesh::SkinMesh>>; 2],
    ) {
        if meshes.iter().all(Option::is_none) {
            self.skin_meshes.remove(&slot);
        } else {
            self.skin_meshes.insert(slot, meshes);
        }
    }

    pub fn clear_skin_meshes(&mut self) {
        self.skin_meshes.clear();
    }

    /// Sets the integer block the positions pushed into this mesh are
    /// relative to. Callers far from 0,0 subtract it in f64 before handing
    /// positions over, so vertices keep their precision; zero (the default)
    /// means absolute world positions.
    pub fn set_origin(&mut self, origin: IVec3) {
        self.origin = origin;
    }

    pub fn origin(&self) -> IVec3 {
        self.origin
    }

    /// The camera position this frame, so far players show the flat outer layer.
    pub fn set_eye(&mut self, eye: Vec3) {
        self.eye = Some(eye);
    }

    pub fn set_ghost(&mut self, ghost: bool) {
        self.ghost = ghost;
    }

    pub fn set_old_look(&mut self, old_held: bool, armour_hurt: bool) {
        self.old_held = old_held;
        self.armour_hurt = armour_hurt;
    }

    pub fn set_glint_tint(&mut self, tint: [f32; 3]) {
        self.glint_tint = if tint.iter().all(|c| c.is_finite()) {
            tint
        } else {
            GLINT_VANILLA_TINT
        };
    }

    /// `texels`: the quad's place in the item atlas, which the glint follows.
    pub(crate) fn item_glint(
        &mut self,
        corners: [Vec3; 4],
        texels: [[f32; 2]; 4],
        base: [[f32; 2]; 4],
    ) {
        let uv = texels.map(|t| t.map(|c| c / GLINT_TEXELS_PER_TILE));
        self.glint_quad(corners, uv, base, self.glint_tint, 1.0);
    }

    /// `texels`: the quad's place in the 64 x 32 armour texture.
    fn armour_glint(&mut self, corners: [Vec3; 4], texels: [[f32; 2]; 4], base: [[f32; 2]; 4]) {
        let uv = texels.map(|[u, v]| [u / ARMOUR_WIDTH as f32, v / ARMOUR_HEIGHT as f32]);
        let tint = self.glint_tint.map(|c| c * ARMOUR_GLINT_STRENGTH);
        self.glint_quad(corners, uv, base, tint, WORN_GLINT);
    }

    /// Static coordinates; `fs_glint` turns and scrolls them by the frame's glint clock.
    fn glint_quad(
        &mut self,
        corners: [Vec3; 4],
        uv: [[f32; 2]; 4],
        base: [[f32; 2]; 4],
        [r, g, b]: [f32; 3],
        kind: f32,
    ) {
        if !corners.iter().all(|c| c.is_finite()) {
            return;
        }
        // The client lights the glint like what it lies on, before the square.
        let [lr, lg, lb] = self.lamp.rgb;
        let batch = &mut self.batches[Layer::Glint as usize];
        for ((pos, uv), base) in corners.iter().zip(uv).zip(base) {
            batch.vertices.push(EntityVertex {
                pos: pos.to_array(),
                uv,
                color: [r * lr, g * lg, b * lb, kind],
                extra: base,
            });
        }
    }

    pub fn set_lamp(&mut self, lamp: impl Into<Lamp>) {
        self.lamp = lamp.into();
    }

    pub fn clear(&mut self) {
        self.lamp = Lamp::FULL;
        if let Some(pack) = &mut self.pack {
            pack.baked = None;
            for layer in &mut pack.layers {
                layer.clear();
            }
        }
        self.hd_capes = 0;
        self.still_capes = false;
        self.worn.clear();
        self.inserted.used = 0;
        for batch in &mut self.batches {
            batch.vertices.clear();
        }
    }

    pub fn is_empty(&self) -> bool {
        self.batches.iter().all(Batch::is_empty) && self.parts().iter().all(|part| part.is_empty())
    }

    fn parts(&self) -> &[Arc<Self>] {
        &self.inserted.parts[..self.inserted.used]
    }

    /// The own vertices of a layer that come before the inserted meshes and after them.
    fn own_around(&self, layer: usize) -> (&[EntityVertex], &[EntityVertex]) {
        let own = self.batches[layer].vertices.as_slice();
        let at = if self.inserted.used == 0 {
            own.len()
        } else {
            self.inserted.at[layer]
        };
        own.split_at(at)
    }

    /// The vertices of a layer in drawing order.
    #[cfg(test)]
    pub(crate) fn runs(&self, layer: usize) -> impl Iterator<Item = &[EntityVertex]> {
        let (before, after) = self.own_around(layer);
        std::iter::once(before)
            .chain(
                self.parts()
                    .iter()
                    .map(move |part| part.batches[layer].vertices.as_slice()),
            )
            .chain(std::iter::once(after))
    }

    fn crowd_vertices(&self, layer: usize) -> usize {
        self.parts()
            .iter()
            .map(|part| part.batches[layer].vertices.len())
            .sum()
    }

    #[cfg(test)]
    pub(crate) fn reference() -> Self {
        Self {
            reference: true,
            ..Self::default()
        }
    }

    /// Empties this mesh and gives it the settings of `of`, so what is drawn here can be appended there.
    pub(crate) fn start_part(&mut self, of: &Self) {
        // A shader pack gets the light and the plain colors of the inserted meshes too.
        if of.pack.is_some() {
            self.pack.get_or_insert_with(Box::default);
        } else {
            self.pack = None;
        }
        self.clear();
        if let (Some(pack), Some(of)) = (&mut self.pack, &of.pack) {
            pack.baked = of.baked;
        }
        self.lamp = of.lamp;
        self.glint_tint = of.glint_tint;
        self.old_held = of.old_held;
        self.armour_hurt = of.armour_hurt;
        self.ghost = of.ghost;
        self.eye = of.eye;
        self.origin = of.origin;
        #[cfg(test)]
        {
            self.reference = of.reference;
        }
    }

    /// `count` empty meshes with this mesh's settings, drawn after what it holds now and before
    /// whatever it is given later. `None` if it already holds such meshes.
    pub(crate) fn insert_parts(&mut self, count: usize) -> Option<Vec<&mut Self>> {
        if self.inserted.used != 0 {
            return None;
        }
        let mut parts = std::mem::take(&mut self.inserted.parts);
        let mut held = std::mem::take(&mut self.inserted.held);
        if parts.len() < count {
            parts.resize_with(count, Arc::default);
        }
        for part in &mut parts[..count] {
            if Arc::get_mut(part).is_none() {
                let free = held.iter_mut().position(|h| Arc::get_mut(h).is_some());
                let next = free.map_or_else(Arc::default, |i| held.swap_remove(i));
                held.push(std::mem::replace(part, next));
            }
            if let Some(part) = Arc::get_mut(part) {
                part.start_part(self);
            }
        }
        self.inserted = Inserted {
            parts,
            held,
            used: count,
            at: std::array::from_fn(|layer| self.batches[layer].vertices.len()),
        };
        Some(
            self.inserted.parts[..count]
                .iter_mut()
                .filter_map(Arc::get_mut)
                .collect(),
        )
    }

    /// Start a new mesh, recording unlit colors and light levels only if a pack
    /// draws this mesh (including its shadows). `clear` preserves this setting.
    pub fn clear_for_pack(&mut self, active: bool) {
        if active {
            self.pack.get_or_insert_with(Box::default);
        } else {
            self.pack = None;
        }
        self.clear();
    }

    pub(crate) fn replace_baked(&mut self, lamp: Option<Lamp>) -> Option<Lamp> {
        let pack = self.pack.as_mut()?;
        std::mem::replace(&mut pack.baked, lamp)
    }

    /// Adds a model cosmetic to the next player drawn; the player draw uses it once and forgets it.
    pub fn wear(&mut self, item: WornModel) {
        self.worn.push(item);
    }

    /// Draws a cosmetic model with `matrix` taking its body space (blocks, y down, origin at the neck) into the
    /// scene, for previews.
    pub fn cosmetic_model(&mut self, worn: &WornModel, matrix: Mat4, light: Mat3, hurt: f32) {
        self.cosmetic_quads(worn, &[matrix; 6], light, hurt);
    }

    fn cosmetic_quads(&mut self, worn: &WornModel, matrices: &[Mat4; 6], light: Mat3, hurt: f32) {
        let model = &worn.model;
        let origin = cosmetic_origin(worn.texture);
        let lamp = self.lamp.rgb;
        let animation = model.animation();
        let motion = animation.map_or(Mat4::IDENTITY, |a| a.motion(worn.phase, model.pivot()));
        let glow = animation.and_then(|a| a.brightness(worn.phase));
        // A glowing model does not take the light of the world, so shader packs get it fully lit.
        let before = glow.map(|_| self.replace_baked(Some(Lamp::FULL)));
        for quad in model.quads() {
            let m = &matrices[quad.part as usize];
            let normal = m
                .transform_vector3(motion.transform_vector3(quad.normal))
                .normalize_or_zero();
            let shade = entity_shade(light * normal);
            let (color, shade) = match glow {
                Some(glow) => {
                    let shade = GLOW_FLOOR + (1.0 - GLOW_FLOOR) * shade;
                    let level = glow * shade;
                    ([level, level, level, 1.0], shade)
                }
                None => {
                    let color = [shade * lamp[0], shade * lamp[1], shade * lamp[2], 1.0];
                    (color, shade)
                }
            };
            let corners = quad
                .corners
                .map(|c| m.transform_point3(motion.transform_point3(c) * PIXEL));
            let uv = quad.uv.map(|[u, v]| sheet_uv(origin, u, v));
            self.shaded_quad(Layer::Model, corners, uv, (color, shade), [1.0, hurt]);
        }
        if let Some(before) = before {
            self.replace_baked(before);
        }
        if let Some(glow) = glow {
            self.cosmetic_aura(model, origin, matrices, motion, glow);
        }
        if let Some(animation) = animation {
            self.cosmetic_sparkles(model, matrices, animation, worn.phase, hurt);
        }
    }

    fn cosmetic_aura(
        &mut self,
        model: &CosmeticModel,
        origin: (u32, u32),
        matrices: &[Mat4; 6],
        motion: Mat4,
        glow: f32,
    ) {
        for (spread, strength) in AURA {
            let level = strength * glow * glow;
            for quad in model.quads() {
                let m = &matrices[quad.part as usize];
                let middle = quad.corners.iter().copied().sum::<Vec3>() / 4.0;
                let corners = quad.corners.map(|c| {
                    let out = c + ((c - middle).normalize_or_zero() + quad.normal) * spread;
                    m.transform_point3(motion.transform_point3(out) * PIXEL)
                });
                let color = [level, level, level, 1.0];
                self.quad(
                    Layer::Emissive,
                    corners,
                    [TEXEL_MIDDLE; 4],
                    color,
                    texel_of(origin, quad.uv),
                );
            }
        }
    }

    fn cosmetic_sparkles(
        &mut self,
        model: &CosmeticModel,
        matrices: &[Mat4; 6],
        animation: &Animation,
        phase: f32,
        hurt: f32,
    ) {
        let Some(first) = model.quads().first() else {
            return;
        };
        let m = matrices[first.part as usize];
        let spark = model.spark();
        let before = self.replace_baked(Some(Lamp::FULL));
        for index in 0..animation.sparkles {
            let (at, strength) = animation.sparkle(index, phase, model.bounds());
            if strength < SPARKLE_FAINTEST {
                continue;
            }
            let half = SPARKLE_EDGE * 0.5 * animation.sparkle_size(index) * (0.4 + 0.6 * strength);
            let color = [
                spark.x,
                spark.y,
                spark.z,
                (strength * SPARKLE_SHARPEN).min(1.0),
            ];
            for face in CUBE_FACES {
                let corners = face.map(|corner| {
                    let side = |bit: u8| if corner & bit == 0 { -half } else { half };
                    m.transform_point3((at + Vec3::new(side(1), side(2), side(4))) * PIXEL)
                });
                self.quad(
                    Layer::Translucent,
                    corners,
                    [TEXEL_MIDDLE; 4],
                    color,
                    [0.0, hurt],
                );
            }
        }
        self.replace_baked(before);
    }

    fn worn_models(
        &mut self,
        player: &PlayerInstance,
        skeleton: &Skeleton,
        root: Mat4,
        light: Mat3,
        crowned: bool,
        hurt: f32,
    ) {
        let worn = std::mem::take(&mut self.worn);
        if !self.ghost {
            let rest = PlayerPose::default().skeleton(player.model);
            for item in &worn {
                if hidden_by_gear(item, &player.armour, crowned) {
                    continue;
                }
                let mut matrices = [Mat4::IDENTITY; 6];
                for part in PARTS {
                    if item.model.follows(part) {
                        matrices[part as usize] = root
                            * skeleton.joint(part).matrix()
                            * Mat4::from_translation(-rest.joint(part).pivot * PIXEL);
                    }
                }
                self.cosmetic_quads(item, &matrices, light, hurt);
            }
        }
        self.worn = worn;
        self.worn.clear();
    }

    pub fn uses_hd_cape(&self, index: u16) -> bool {
        self.hd_capes & (1 << index) != 0
    }

    pub fn holds_capes(&self) -> bool {
        self.still_capes
    }

    #[cfg(test)]
    pub(crate) fn positions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.batches
            .iter()
            .flat_map(|b| b.vertices.iter().map(|v| Vec3::from(v.pos)))
    }

    pub fn quad_count(&self) -> usize {
        (0..LAYERS)
            .map(|layer| (self.batches[layer].vertices.len() + self.crowd_vertices(layer)) / 4)
            .sum()
    }

    pub(crate) fn quad(
        &mut self,
        layer: Layer,
        corners: [Vec3; 4],
        uv: [[f32; 2]; 4],
        color: Color,
        extra: [f32; 2],
    ) {
        self.shaded_quad(layer, corners, uv, (color, 1.0), extra);
    }

    /// A quad whose `color` has the light and `shade`, the shade of the face, in it already.
    pub(crate) fn shaded_quad(
        &mut self,
        layer: Layer,
        corners: [Vec3; 4],
        uv: [[f32; 2]; 4],
        (color, shade): (Color, f32),
        extra: [f32; 2],
    ) {
        if !corners.iter().all(|c| c.is_finite()) {
            return;
        }
        self.paint(layer, |lamp| {
            // Neither is ever near zero: even without any light there is a rest of it.
            let plain = |n: usize| color[n] / (lamp.rgb[n] * shade).max(1e-4);
            [plain(0), plain(1), plain(2), color[3]]
        });
        self.push_quad(layer, corners, uv, color, extra);
    }

    /// A quad lit as the real client lights an entity face: `base` times `light`, cut, times the lamp. Shader packs
    /// get `base` itself.
    pub(crate) fn lit_quad(
        &mut self,
        layer: Layer,
        corners: [Vec3; 4],
        uv: [[f32; 2]; 4],
        (base, light): (Color, f32),
        extra: [f32; 2],
    ) {
        if !corners.iter().all(|c| c.is_finite()) {
            return;
        }
        let own = self.lamp.rgb;
        self.paint(layer, |lamp| unlit(base, own, lamp));
        self.push_quad(layer, corners, uv, lit(base, light, own), extra);
    }

    /// For shader packs, what the next quad of `layer` is without its light; nothing without a pack. `unlit` gets
    /// the light of the quad: the mesh lamp, or the one baked into its colors.
    #[inline]
    fn paint(&mut self, layer: Layer, unlit: impl FnOnce(Lamp) -> Color) {
        if let Some(pack) = &mut self.pack
            && let Some(paints) = pack.layers.get_mut(layer as usize)
        {
            let lamp = pack.baked.unwrap_or(self.lamp);
            paints.push(Paint {
                color: unlit(lamp),
                light: [lamp.block, lamp.sky],
            });
        }
    }

    #[inline]
    fn push_quad(
        &mut self,
        layer: Layer,
        corners: [Vec3; 4],
        uv: [[f32; 2]; 4],
        color: Color,
        extra: [f32; 2],
    ) {
        let vertex = |i: usize| EntityVertex {
            pos: corners[i].to_array(),
            uv: uv[i],
            color,
            extra,
        };
        // A range knows its length, so the vertices are written in place after one capacity check.
        self.batches[layer as usize]
            .vertices
            .extend((0..4).map(vertex));
    }

    pub fn border_wall(&mut self, corners: [Vec3; 4], tile: [[f32; 2]; 4], color: Color) {
        self.quad(Layer::Border, corners, tile, color, [0.0, 0.0]);
    }

    pub fn map_card(&mut self, m: Mat4, map: &MapCard<'_>, lamp: impl Into<Lamp>) {
        self.map_card_on(m, map, lamp.into(), true);
    }

    pub fn framed_map_card(&mut self, m: Mat4, map: &MapCard<'_>, lamp: impl Into<Lamp>) {
        self.map_card_on(m, map, lamp.into(), false);
    }

    fn map_card_on(&mut self, m: Mat4, map: &MapCard<'_>, lamp: Lamp, paper: bool) {
        let before = self.replace_baked(Some(lamp));
        let card = |origin: (u32, u32), uv: [f32; 4]| {
            let size = MAP_PIXELS as f32;
            let px = |u: f32, v: f32| sheet_uv(origin, u * size, v * size);
            [
                px(uv[0], uv[1]),
                px(uv[2], uv[1]),
                px(uv[2], uv[3]),
                px(uv[0], uv[3]),
            ]
        };
        let [r, g, b] = lamp.rgb;
        let tint = [r, g, b, 1.0];
        let flat = |x0: f32, y0: f32, x1: f32, y1: f32, z: f32| {
            [
                m.transform_point3(Vec3::new(x0, y0, z)),
                m.transform_point3(Vec3::new(x1, y0, z)),
                m.transform_point3(Vec3::new(x1, y1, z)),
                m.transform_point3(Vec3::new(x0, y1, z)),
            ]
        };
        let full = [0.0, 0.0, 1.0, 1.0];
        if paper {
            self.quad(
                Layer::Model,
                flat(-7.0, 135.0, 135.0, -7.0, 0.0),
                card(MAP_BACKGROUND_ORIGIN, full),
                tint,
                [1.0, 0.0],
            );
        }
        let (map_z, icon_z, icon_step) = if paper {
            (0.02, 0.04, 0.01)
        } else {
            (0.4, 0.8, 0.05)
        };
        let slot_origin = map_slot_origin(map.slot);
        self.quad(
            Layer::Model,
            flat(0.0, 128.0, 128.0, 0.0, map_z),
            card(slot_origin, full),
            tint,
            [1.0, 0.0],
        );
        let shown = map
            .icons
            .iter()
            .filter(|icon| paper || shown_in_frames(icon.kind));
        for (index, icon) in shown.enumerate() {
            let z = icon_z + index as f32 * icon_step;
            let cell = |n: u8| f32::from(n) / 4.0;
            let uv = [
                cell(icon.kind % 4),
                cell(icon.kind / 4),
                cell(icon.kind % 4 + 1),
                cell(icon.kind / 4 + 1),
            ];
            let centre = m.transform_point3(Vec3::new(
                f32::from(icon.x) / 2.0 + 64.0,
                64.0 - f32::from(icon.z) / 2.0,
                z,
            ));
            let turn = Mat4::from_rotation_z(
                (180.0 - f32::from(icon.rotation) * 360.0 / 16.0).to_radians(),
            );
            let at = |x: f32, y: f32| {
                centre + m.transform_vector3(turn.transform_vector3(Vec3::new(x, y, 0.0)))
            };
            self.quad(
                Layer::Model,
                [at(-4.5, 4.5), at(3.5, 4.5), at(3.5, -3.5), at(-4.5, -3.5)],
                card(MAP_ICONS_ORIGIN, uv),
                tint,
                [1.0, 0.0],
            );
        }
        self.replace_baked(before);
    }

    pub fn player(&mut self, player: &PlayerInstance) {
        self.player_held(player, None);
    }

    pub fn player_held(&mut self, player: &PlayerInstance, held: Option<&HeldItem<'_>>) {
        self.player_dressed(player, held, None);
    }

    pub fn player_dressed(
        &mut self,
        player: &PlayerInstance,
        held: Option<&HeldItem<'_>>,
        head: Option<&HeadItem<'_>>,
    ) {
        let sneaking = player.pose.sneaking;
        let feet = if player.local {
            player.position
        } else {
            render_feet(player.position, sneaking)
        };
        let root = corpse_root_matrix(feet, player.body_yaw, sneaking, player.death);
        let cape_root = corpse_root_matrix(feet, player.body_yaw, false, player.death);
        self.mesh_here = self.eye.is_none_or(|eye| {
            eye.distance_squared(feet) <= crate::skin_mesh::MESH_DISTANCE.powi(2)
        });
        self.model(player, root, cape_root, Mat3::IDENTITY, held, head);
        self.mesh_here = true;
    }

    pub fn stuck_arrows(&mut self, player: &PlayerInstance, count: u8, seed: i32) {
        if count == 0 {
            return;
        }
        let sneaking = player.pose.sneaking;
        let feet = if player.local {
            player.position
        } else {
            render_feet(player.position, sneaking)
        };
        let root = corpse_root_matrix(feet, player.body_yaw, sneaking, player.death);
        let skeleton = player.pose.skeleton(player.model);
        let boxes = skin_boxes(player.model);
        let mut state = u64::from(seed as u32) ^ STUCK_ARROW_SEED;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f32 / (1u64 << 53) as f32
        };
        let lamp = Lamp {
            rgb: [1.0; 3],
            ..self.lamp
        };
        for _ in 0..count.min(MAX_STUCK_ARROWS) {
            let part = (next() * 6.0) as usize;
            let inner = boxes
                .iter()
                .find(|b| !b.outer && b.part as usize == part.min(5));
            let Some(b) = inner else { continue };
            let point = b.origin + b.size * Vec3::new(next(), next(), next());
            let dir = Vec3::new(next() * 2.0 - 1.0, next() * 2.0 - 1.0, next() * 2.0 - 1.0);
            let m = root * skeleton.joint(b.part).matrix();
            let center = m.transform_point3(point * PIXEL);
            self.arrow(center, m.transform_vector3(dir), lamp);
        }
    }

    pub fn player_sleeping(
        &mut self,
        player: &PlayerInstance,
        held: Option<&HeldItem<'_>>,
        bed_head: [f32; 2],
    ) {
        self.player_sleeping_dressed(player, held, None, bed_head);
    }

    pub fn player_sleeping_dressed(
        &mut self,
        player: &PlayerInstance,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
        head: [f32; 2],
    ) {
        let root = sleep_root_matrix(player.position, head);
        let player = PlayerInstance {
            pose: PlayerPose {
                head_yaw: 0.0,
                head_pitch: 0.0,
                limb_amount: 0.0,
                swing: 0.0,
                sneaking: false,
                ..player.pose
            },
            ..*player
        };
        self.model(&player, root, root, Mat3::IDENTITY, held, crown);
    }

    pub fn inventory_player(
        &mut self,
        player: &PlayerInstance,
        anchor: (f32, f32),
        mouse: (f32, f32),
        scale: f32,
    ) {
        self.inventory_player_items(player, anchor, mouse, scale, None, None);
    }

    pub fn inventory_player_items(
        &mut self,
        player: &PlayerInstance,
        anchor: (f32, f32),
        (mouse_dx, mouse_dy): (f32, f32),
        scale: f32,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
    ) {
        let look = InventoryLook::new(mouse_dx, mouse_dy);
        self.posed_player(player, anchor, look, scale, held, crown);
    }

    pub fn floating_model(&mut self, worn: &WornModel, anchor: (f32, f32), height: f32, yaw: f32) {
        let (low, high) = worn.model.bounds();
        let (low, high) = (low * PIXEL, high * PIXEL);
        let size = high - low;
        let span = size.x.max(size.y).max(size.z).max(0.05);
        let centre = (low + high) * 0.5;
        let look = InventoryLook {
            body_yaw: yaw,
            head_yaw: 0.0,
            head_pitch: 0.0,
            tilt: FLOATING_MODEL_TILT,
        };
        let gui = inventory_matrix(anchor.0, anchor.1, height / span / MODEL_SCALE, look);
        let shift = Mat4::from_translation(Vec3::new(-centre.x, MODEL_LIFT - centre.y, -centre.z));
        let matrix = gui * root_matrix(Vec3::ZERO, yaw, false) * shift;
        self.cosmetic_model(worn, matrix, inventory_light(), 0.0);
    }

    pub fn showcase_player(
        &mut self,
        player: &PlayerInstance,
        anchor: (f32, f32),
        yaw: f32,
        scale: f32,
    ) {
        let look = InventoryLook {
            body_yaw: yaw,
            head_yaw: 0.0,
            head_pitch: 0.0,
            tilt: 0.0,
        };
        self.still_capes = true;
        self.posed_player(player, anchor, look, scale, None, None);
    }

    fn posed_player(
        &mut self,
        player: &PlayerInstance,
        (x, y): (f32, f32),
        look: InventoryLook,
        scale: f32,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
    ) {
        let gui = inventory_matrix(x, y, scale, look);
        let sneaking = player.pose.sneaking;
        let player = PlayerInstance {
            body_yaw: look.body_yaw,
            pose: PlayerPose {
                head_yaw: look.head_yaw,
                head_pitch: look.head_pitch,
                ..player.pose
            },
            ..*player
        };
        let root = gui * root_matrix(Vec3::ZERO, look.body_yaw, sneaking);
        let cape_root = gui * root_matrix(Vec3::ZERO, look.body_yaw, false);
        let lamp = std::mem::replace(&mut self.lamp, Lamp::FULL);
        self.model(&player, root, cape_root, inventory_light(), held, crown);
        self.lamp = lamp;
    }

    fn model(
        &mut self,
        player: &PlayerInstance,
        root: Mat4,
        cape_root: Mat4,
        light: Mat3,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
    ) {
        let skeleton = player.pose.skeleton(player.model);
        let origin = match (player.skin, player.model) {
            (Some(slot), _) => slot_origin(slot),
            (None, SkinModel::Classic) => STEVE_ORIGIN,
            (None, SkinModel::Slim) => ALEX_ORIGIN,
        };
        let textured = player.textured || player.skin.is_some();
        let hurt = if player.hurt { HURT_TINT } else { 0.0 };
        let extra = [if textured { 1.0 } else { 0.0 }, hurt];
        let mut base = if textured { [1.0; 4] } else { PLAIN_COLOR };
        if self.ghost {
            base[3] *= GHOST_ALPHA;
        }
        let mesh = player
            .skin
            .filter(|_| textured && self.mesh_here)
            .and_then(|slot| self.skin_meshes.get(&slot))
            .and_then(|m| m[usize::from(player.model == SkinModel::Slim)].clone());
        for b in skin_boxes(player.model) {
            if b.outer
                && (!textured
                    || player.layers & layer_bit(b.part) == 0
                    || mesh.as_ref().is_some_and(|m| m.covers(b.part)))
            {
                continue;
            }
            let m: Mat4 = root * skeleton.joint(b.part).matrix();
            self.skin_box(&b, m, light, origin, base, extra);
        }
        if let Some(mesh) = &mesh {
            self.skin_mesh(
                mesh,
                player.layers,
                &skeleton,
                root,
                light,
                origin,
                base,
                extra,
            );
        }
        if let Some(cape) = player.cape {
            let rows = cape_rows(cape_root, &cape.shape, player.pose.sneaking);
            let (origin, scale) = if let Some(index) = hd_cape_index(cape.slot) {
                self.hd_capes |= 1 << index;
                (hd_cape_origin(index), HD_CAPE_SCALE as f32)
            } else {
                (slot_origin(cape.slot), 1.0)
            };
            self.cape_cloth(&rows, light, (origin, scale));
        }
        let armour_hurt = if self.armour_hurt { hurt } else { 0.0 };
        let mut armour = player.armour;
        if let Some(helmet) = Attach::Head.armour_slot()
            && !self.ghost
            && self
                .worn
                .iter()
                .any(|item| replaces_helmet(item, crown.is_some()))
        {
            armour[helmet] = None;
        }
        self.armour_set(
            &armour,
            |part| skeleton.joint(part).matrix(),
            root,
            light,
            armour_hurt,
        );
        if !self.worn.is_empty() {
            self.worn_models(player, &skeleton, root, light, crown.is_some(), hurt);
        }
        if let Some(held) = held {
            let hand = hand_matrix(root, &skeleton);
            let adjust = if self.old_held {
                old_held_matrix()
            } else {
                Mat4::IDENTITY
            };
            let sneak = if player.pose.sneaking {
                SNEAK_HELD_DROP
            } else {
                0.0
            };
            let matrix = hand
                * Mat4::from_translation(Vec3::new(0.0, sneak, 0.0))
                * adjust
                * display_matrix(&held.model.third_person);
            self.held_item(matrix, held, light, hurt);
        }
        if let Some(crown) = crown {
            let head = root * skeleton.joint(PartKind::Head).matrix();
            self.held_item(head * head_item_matrix(crown), &crown.held, light, hurt);
        }
    }

    pub(crate) fn armour_set(
        &mut self,
        armour: &[Option<Armour>; ARMOUR_SLOTS],
        joint: impl Fn(PartKind) -> Mat4,
        root: Mat4,
        light: Mat3,
        hurt: f32,
    ) {
        let worn = [1.0, hurt];
        for (slot, piece) in armour.iter().enumerate() {
            let Some(piece) = piece else { continue };
            self.glint_on = piece.enchanted;
            let layer = armour_layer(slot) as usize;
            let leather = piece.material == LEATHER_MATERIAL;
            if usize::from(piece.material) * 2 + layer >= ARMOUR_TEXTURES - OVERLAY_LAYERS {
                self.glint_on = false;
                continue;
            }
            let main = armour_origin(usize::from(piece.material) * 2 + layer);
            let color = if leather {
                unpack(piece.dye.unwrap_or(LEATHER_DEFAULT))
            } else {
                [1.0; 4]
            };
            for b in armour_boxes(slot) {
                let m: Mat4 = root * joint(b.part);
                self.skin_box(b, m, light, main, color, worn);
                if leather {
                    let overlay = SkinBox {
                        inflate: b.inflate + ARMOUR_OVERLAY_GROW,
                        ..*b
                    };
                    let origin = armour_origin(ARMOUR_TEXTURES - OVERLAY_LAYERS + layer);
                    self.skin_box(&overlay, m, light, origin, [1.0; 4], worn);
                }
            }
        }
        self.glint_on = false;
    }

    pub fn hand_arm(&mut self, matrix: Mat4, arm: &HandArm) {
        self.arm_part(matrix, arm, PartKind::RightArm, ArmPose::Empty);
    }

    pub fn hand_map_arms(&mut self, arms: MapArms, arm: &HandArm) {
        self.arm_part(arms.right, arm, PartKind::RightArm, ArmPose::Holding);
        self.arm_part(arms.left, arm, PartKind::LeftArm, ArmPose::Holding);
    }

    fn arm_part(&mut self, matrix: Mat4, arm: &HandArm, part: PartKind, pose: ArmPose) {
        let origin = match (arm.skin, arm.model) {
            (Some(slot), _) => slot_origin(slot),
            (None, SkinModel::Classic) => STEVE_ORIGIN,
            (None, SkinModel::Slim) => ALEX_ORIGIN,
        };
        let textured = arm.textured || arm.skin.is_some();
        let extra = [if textured { 1.0 } else { 0.0 }, 0.0];
        let base = if textured { [1.0; 4] } else { PLAIN_COLOR };
        let skeleton = PlayerPose {
            arm: pose,
            ..PlayerPose::default()
        }
        .skeleton(arm.model);
        let m = matrix * skeleton.joint(part).matrix();
        for b in skin_boxes(arm.model) {
            if b.part != part || (b.outer && !(textured && arm.sleeve)) {
                continue;
            }
            self.skin_box(&b, m, arm.light, origin, base, extra);
        }
    }

    pub fn held_item(&mut self, m: Mat4, held: &HeldItem<'_>, light: Mat3, hurt: f32) {
        self.held_quads(m, held, light * Mat3::from_mat4(m), hurt);
    }

    pub fn held_lit(&mut self, m: Mat4, held: &HeldItem<'_>, lamp: impl Into<Lamp>, hurt: f32) {
        let before = std::mem::replace(&mut self.lamp, lamp.into());
        let baked = self.replace_baked(None);
        self.held_quads(m, held, Mat3::from_mat4(m), hurt);
        self.lamp = before;
        self.replace_baked(baked);
    }

    pub fn hand_item(&mut self, m: Mat4, held: &HeldItem<'_>, light: Mat3) {
        let normals = light * Mat3::from_mat4(m).inverse().transpose();
        self.held_quads(m, held, normals, 0.0);
    }

    fn held_quads(&mut self, m: Mat4, held: &HeldItem<'_>, normals: Mat3, hurt: f32) {
        let skin = held.skull_skin.map(slot_origin);
        let [du, dv] = held.uv_shift;
        for q in &held.model.quads {
            let (light, _) = entity_lights(normals * Vec3::from(q.normal));
            let tint = if q.tint == TINT_NONE {
                [1.0; 4]
            } else {
                held.tints[usize::from(q.tint).min(held.tints.len() - 1)]
            };
            let corners = q.corners.map(|c| m.transform_point3(Vec3::from(c)));
            let uv = q.uv.map(|[u, v]| match skin {
                Some(origin) => sheet_uv(
                    origin,
                    u - SKULL_TEXTURE_AT.0 as f32,
                    v - SKULL_TEXTURE_AT.1 as f32,
                ),
                None => held_uv(u + du, v + dv),
            });
            self.lit_quad(Layer::Model, corners, uv, (tint, light), [1.0, hurt]);
            if held.enchanted {
                self.item_glint(corners, q.uv.map(|[u, v]| [u + du, v + dv]), uv);
            }
        }
    }

    pub fn skull_head(&mut self, matrix: Mat4, skin: Option<u16>) {
        let origin = skin.map_or(STEVE_ORIGIN, slot_origin);
        let head = SkinBox {
            part: PartKind::Head,
            uv: [0.0, 0.0],
            origin: Vec3::new(-4.0, -8.0, -4.0),
            size: Vec3::splat(8.0),
            inflate: 0.0,
            outer: false,
            mirror: false,
        };
        let hat = SkinBox {
            uv: [32.0, 0.0],
            inflate: SKULL_HAT_GROW,
            outer: true,
            ..head
        };
        for b in [head, hat] {
            self.skin_box(&b, matrix, Mat3::IDENTITY, origin, [1.0; 4], [1.0, 0.0]);
        }
    }

    /// Draws the faces of a 3D skin layer mesh, each showing its one skin pixel.
    #[allow(clippy::too_many_arguments)]
    fn skin_mesh(
        &mut self,
        mesh: &crate::skin_mesh::SkinMesh,
        layers: u8,
        skeleton: &Skeleton,
        root: Mat4,
        light: Mat3,
        origin: (u32, u32),
        base: Color,
        extra: [f32; 2],
    ) {
        let mut part = None;
        let mut m = Mat4::IDENTITY;
        for face in mesh.faces() {
            if layers & layer_bit(face.part) == 0 {
                continue;
            }
            if part != Some(face.part) {
                part = Some(face.part);
                m = root * skeleton.joint(face.part).matrix();
            }
            let normal = m.transform_vector3(face.normal).normalize_or_zero();
            let (light, _) = entity_lights(light * normal);
            let corners = face.corners.map(|c| m.transform_point3(c * PIXEL));
            // The middle of the pixel, so filtering never reaches a neighbour.
            let (u, v) = (f32::from(face.texel[0]), f32::from(face.texel[1]));
            let uv = [
                sheet_uv(origin, u + 0.25, v + 0.25),
                sheet_uv(origin, u + 0.75, v + 0.25),
                sheet_uv(origin, u + 0.75, v + 0.75),
                sheet_uv(origin, u + 0.25, v + 0.75),
            ];
            self.lit_quad(Layer::Model, corners, uv, (base, light), extra);
        }
    }

    pub(crate) fn skin_box(
        &mut self,
        b: &SkinBox,
        m: Mat4,
        light: Mat3,
        origin: (u32, u32),
        base: Color,
        extra: [f32; 2],
    ) {
        self.layered_box(Layer::Model, b, m, light, origin, base, extra);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn layered_box(
        &mut self,
        layer: Layer,
        b: &SkinBox,
        m: Mat4,
        light: Mat3,
        origin: (u32, u32),
        base: Color,
        extra: [f32; 2],
    ) {
        self.scaled_box(layer, b, m, light, (origin, 1.0), base, extra);
    }

    #[allow(clippy::too_many_arguments)]
    fn scaled_box(
        &mut self,
        layer: Layer,
        b: &SkinBox,
        m: Mat4,
        light: Mat3,
        (origin, scale): ((u32, u32), f32),
        base: Color,
        extra: [f32; 2],
    ) {
        #[cfg(test)]
        if self.reference {
            self.scaled_box_reference(layer, b, m, light, (origin, scale), base, extra);
            return;
        }
        let points = box_points(b);
        let corners = points.map(|c| m.transform_point3(c * PIXEL));
        // A box with a corner that is not finite goes face by face through `quad`, which drops the bad ones.
        let whole = corners.iter().all(|c| c.is_finite());
        // Opposite faces share their normal up to the sign, so each axis is worked out once.
        let [(x, neg_x), (y, neg_y), (z, neg_z)] = [Vec3::X, Vec3::Y, Vec3::Z]
            .map(|axis| entity_lights(light * m.transform_vector3(axis).normalize_or_zero()));
        let lights = [neg_z, z, neg_x, x, neg_y, y];
        let uvs = box_uvs(b);
        if whole {
            self.batches[layer as usize].vertices.reserve(24);
        }
        for ((face, light), rect) in FACE_POINTS.iter().zip(lights).zip(uvs) {
            let [u0, v0, u1, v1] = rect.map(|c| c * scale);
            let [left, top] = sheet_uv(origin, u0, v0);
            let [right, bottom] = sheet_uv(origin, u1, v1);
            let uv = [[left, top], [right, top], [right, bottom], [left, bottom]];
            let at = face.map(|i| corners[i]);
            if whole {
                let own = self.lamp.rgb;
                self.paint(layer, |lamp| unlit(base, own, lamp));
                self.push_quad(layer, at, uv, lit(base, light, own), extra);
            } else {
                self.lit_quad(layer, at, uv, (base, light), extra);
            }
            if self.glint_on {
                let [u0, v0, u1, v1] = rect;
                self.armour_glint(at, [[u0, v0], [u1, v0], [u1, v1], [u0, v1]], uv);
            }
        }
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn scaled_box_reference(
        &mut self,
        layer: Layer,
        b: &SkinBox,
        m: Mat4,
        light: Mat3,
        (origin, scale): ((u32, u32), f32),
        base: Color,
        extra: [f32; 2],
    ) {
        for face in box_faces(b) {
            let normal = m.transform_vector3(face.normal).normalize_or_zero();
            let (light, _) = entity_lights(light * normal);
            let corners = face.corners.map(|c| m.transform_point3(c * PIXEL));
            let [u0, v0, u1, v1] = face.uv.map(|c| c * scale);
            let uv = [
                sheet_uv(origin, u0, v0),
                sheet_uv(origin, u1, v0),
                sheet_uv(origin, u1, v1),
                sheet_uv(origin, u0, v1),
            ];
            self.lit_quad(layer, corners, uv, (base, light), extra);
            if self.glint_on {
                let [u0, v0, u1, v1] = face.uv;
                self.armour_glint(corners, [[u0, v0], [u1, v0], [u1, v1], [u0, v1]], uv);
            }
        }
    }

    fn cape_cloth(
        &mut self,
        rows: &[Mat4; CAPE_SEGMENTS + 1],
        light: Mat3,
        (origin, scale): ((u32, u32), f32),
    ) {
        let segments = CAPE_SEGMENTS as f32;
        for face in box_faces(&CAPE_BOX) {
            let [u0, v0, u1, v1] = face.uv.map(|c| c * scale);
            let [c0, c1, c2, c3] = face.corners;
            let flat = face.normal.y != 0.0;
            let strips = if flat { 1 } else { CAPE_SEGMENTS };
            for strip in 0..strips {
                let (near, far) = match (flat, face.normal.y > 0.0) {
                    (true, false) => (0, 0),
                    (true, true) => (CAPE_SEGMENTS, CAPE_SEGMENTS),
                    (false, _) => (strip, strip + 1),
                };
                let normal = rows[near]
                    .transform_vector3(face.normal)
                    .normalize_or_zero();
                let shade = entity_shade(light * normal);
                let color = [
                    shade * self.lamp.rgb[0],
                    shade * self.lamp.rgb[1],
                    shade * self.lamp.rgb[2],
                    1.0,
                ];
                let corners = [(c0, near), (c1, near), (c2, far), (c3, far)]
                    .map(|(c, row)| rows[row].transform_point3(Vec3::new(c.x, 0.0, c.z) * PIXEL));
                let (va, vb) = if flat {
                    (v0, v1)
                } else {
                    (
                        v0 + (v1 - v0) * strip as f32 / segments,
                        v0 + (v1 - v0) * (strip + 1) as f32 / segments,
                    )
                };
                let uv = [
                    sheet_uv(origin, u0, va),
                    sheet_uv(origin, u1, va),
                    sheet_uv(origin, u1, vb),
                    sheet_uv(origin, u0, vb),
                ];
                self.shaded_quad(Layer::Model, corners, uv, (color, shade), [1.0, 0.0]);
            }
        }
    }

    pub(crate) fn glow_box(
        &mut self,
        b: &SkinBox,
        m: Mat4,
        origin: (u32, u32),
        color: Color,
        scroll: [f32; 2],
    ) {
        let cell = [origin.0 as f32, origin.1 as f32];
        #[cfg(test)]
        if self.reference {
            for face in box_faces(b) {
                let corners = face.corners.map(|c| m.transform_point3(c * PIXEL));
                let [u0, v0, u1, v1] = face.uv;
                let uv = [
                    [u0 + scroll[0], v0 + scroll[1]],
                    [u1 + scroll[0], v0 + scroll[1]],
                    [u1 + scroll[0], v1 + scroll[1]],
                    [u0 + scroll[0], v1 + scroll[1]],
                ];
                self.quad(Layer::Emissive, corners, uv, color, cell);
            }
            return;
        }
        let corners = box_points(b).map(|c| m.transform_point3(c * PIXEL));
        for (face, [u0, v0, u1, v1]) in FACE_POINTS.iter().zip(box_uvs(b)) {
            let uv = [
                [u0 + scroll[0], v0 + scroll[1]],
                [u1 + scroll[0], v0 + scroll[1]],
                [u1 + scroll[0], v1 + scroll[1]],
                [u0 + scroll[0], v1 + scroll[1]],
            ];
            self.quad(Layer::Emissive, face.map(|i| corners[i]), uv, color, cell);
        }
    }

    pub fn label(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        width: f32,
        glyphs: impl Iterator<Item = (u8, f32)> + Clone,
        sneaking: bool,
    ) {
        self.label_colored(
            anchor,
            right,
            up,
            width,
            glyphs.map(|(code, x)| (code, x, [1.0; 4])),
            sneaking,
        );
    }

    pub fn label_colored(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        width: f32,
        glyphs: impl Iterator<Item = (u8, f32, Color)> + Clone,
        sneaking: bool,
    ) {
        self.label_decorated(
            anchor,
            right,
            up,
            width,
            (
                glyphs.map(|(code, x, color)| (code, x, color, false)),
                std::iter::empty(),
            ),
            sneaking,
        );
    }

    pub fn label_decorated(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        width: f32,
        (glyphs, lines): (
            impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
            impl Iterator<Item = LabelLine> + Clone,
        ),
        sneaking: bool,
    ) {
        self.label_badged(anchor, (right, up), width, (glyphs, lines), sneaking, false);
    }

    pub fn label_badged(
        &mut self,
        anchor: Vec3,
        axes: (Vec3, Vec3),
        width: f32,
        content: (
            impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
            impl Iterator<Item = LabelLine> + Clone,
        ),
        sneaking: bool,
        badge: bool,
    ) {
        self.label_styled(
            anchor,
            axes,
            width,
            content,
            (sneaking, badge),
            LabelStyle::default(),
        );
    }

    pub fn label_styled(
        &mut self,
        anchor: Vec3,
        (right, up): (Vec3, Vec3),
        width: f32,
        (glyphs, lines): (
            impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
            impl Iterator<Item = LabelLine> + Clone,
        ),
        (sneaking, badge): (bool, impl Into<Badge>),
        style: LabelStyle,
    ) {
        let badge: Badge = badge.into();
        let scale = style.scale();
        let s = NAME_TAG_SCALE * scale;
        let anchor = if sneaking {
            anchor - up * (SNEAK_LABEL_SHIFT * NAME_TAG_SCALE)
        } else {
            anchor
        };
        let anchor = anchor + up * (LABEL_BASELINE * NAME_TAG_SCALE * (scale - 1.0));
        let at = |x: f32, y: f32| anchor + right * (x * s) - up * (y * s);
        let rect =
            |x0: f32, y0: f32, x1: f32, y1: f32| [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)];
        let below = |x0: f32, y0: f32, x1: f32, y1: f32| rect(x0, y0 + 1.0, x1, y1 + 1.0);
        let badge_width = if badge.is_some() { BADGE_ADVANCE } else { 0.0 };
        let half = ((width + badge_width) / 2.0).trunc();
        let background = if sneaking {
            Layer::DepthOnly
        } else {
            Layer::SeeThrough
        };
        if style.background {
            let (x0, x1, y1) = if style.modern_box {
                (
                    -(width + badge_width) / 2.0 - 1.0,
                    (width + badge_width) / 2.0,
                    9.0,
                )
            } else {
                (-half - 1.0, half + 1.0, 8.0)
            };
            self.quad(
                background,
                rect(x0, -1.0, x1, y1),
                [[0.0; 2]; 4],
                LABEL_BACKGROUND,
                [0.0, 0.0],
            );
        }
        let faint = if sneaking {
            Layer::Label
        } else {
            Layer::SeeThrough
        };
        let left = -half + badge_width;
        let shadowed = glyphs.clone().map(|(code, x, [r, g, b, a], italic)| {
            (
                code,
                x,
                [
                    r * LABEL_SHADOW_FACTOR,
                    g * LABEL_SHADOW_FACTOR,
                    b * LABEL_SHADOW_FACTOR,
                    a,
                ],
                italic,
            )
        });
        if badge.is_some() {
            self.badge(faint, &rect, -half, LABEL_FAINT_ALPHA, badge);
        }
        if style.shadow {
            self.text(
                faint,
                &below,
                left + 1.0,
                shadowed.clone(),
                LABEL_FAINT_ALPHA,
            );
        }
        self.text(faint, &rect, left, glyphs.clone(), LABEL_FAINT_ALPHA);
        self.lines(faint, &rect, left, lines.clone(), LABEL_FAINT_ALPHA);
        if !sneaking {
            if badge.is_some() {
                self.badge(Layer::Label, &rect, -half, 1.0, badge);
            }
            if style.shadow {
                self.text(Layer::Label, &below, left + 1.0, shadowed, 1.0);
            }
            self.text(Layer::Label, &rect, left, glyphs, 1.0);
            self.lines(Layer::Label, &rect, left, lines, 1.0);
        }
    }

    /// A coloured rectangle of a display entity's text plane: `m` maps text units (x right, y
    /// down) to the render origin's space. Depth-tested unless `see_through`.
    pub fn display_rect(
        &mut self,
        m: &Mat4,
        see_through: bool,
        [x0, y0, x1, y1]: [f32; 4],
        color: Color,
    ) {
        let layer = if see_through {
            Layer::SeeThrough
        } else {
            Layer::DepthOnly
        };
        let at = |x: f32, y: f32| m.transform_point3(Vec3::new(x, -y, 0.0));
        self.quad(
            layer,
            [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)],
            [[0.0; 2]; 4],
            color,
            [0.0, 0.0],
        );
    }

    /// One line of a display entity's text with its top at `y` text units and its left edge at
    /// `left`. `shadow` draws a copy a unit down and right in a quarter of the colour.
    pub fn display_line(
        &mut self,
        m: &Mat4,
        see_through: bool,
        (left, y): (f32, f32),
        shadow: bool,
        (glyphs, lines): (
            impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
            impl Iterator<Item = LabelLine> + Clone,
        ),
    ) {
        let layer = if see_through {
            Layer::SeeThrough
        } else {
            Layer::Label
        };
        let at = |x: f32, y: f32| m.transform_point3(Vec3::new(x, -y, 0.0));
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
            [
                at(x0, y + y0),
                at(x1, y + y0),
                at(x1, y + y1),
                at(x0, y + y1),
            ]
        };
        if shadow {
            let below = |x0: f32, y0: f32, x1: f32, y1: f32| rect(x0, y0 + 1.0, x1, y1 + 1.0);
            let dark = glyphs.clone().map(|(code, x, [r, g, b, a], italic)| {
                (
                    code,
                    x,
                    [
                        r * LABEL_SHADOW_FACTOR,
                        g * LABEL_SHADOW_FACTOR,
                        b * LABEL_SHADOW_FACTOR,
                        a,
                    ],
                    italic,
                )
            });
            self.text(layer, &below, left + 1.0, dark, 1.0);
        }
        self.text(layer, &rect, left, glyphs, 1.0);
        self.lines(layer, &rect, left, lines, 1.0);
    }

    /// Text lying on a surface in the world (sign text): the glyph sheet
    /// drawn on the plane through `anchor` spanned by `right` and `up`, one
    /// font pixel being `px` blocks. `lift` moves it toward the viewer. The
    /// outline of glowing text is drawn first, one font pixel around every
    /// glyph and a little behind the text.
    pub fn world_text(
        &mut self,
        plane: WorldTextPlane,
        glyphs: impl Iterator<Item = (u8, f32, Color, bool)> + Clone,
        lines: impl Iterator<Item = LabelLine> + Clone,
        outline: Option<Color>,
    ) {
        let WorldTextPlane {
            anchor,
            right,
            up,
            px,
            lift,
        } = plane;
        let at =
            |x: f32, y: f32, depth: f32| anchor + lift * depth + right * (x * px) - up * (y * px);
        if let Some(color) = outline {
            let shade = glyphs
                .clone()
                .map(move |(code, x, _, italic)| (code, x, color, italic));
            for (dx, dy) in WORLD_OUTLINE {
                let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
                    [
                        at(x0 + dx, y0 + dy, 0.5),
                        at(x1 + dx, y0 + dy, 0.5),
                        at(x1 + dx, y1 + dy, 0.5),
                        at(x0 + dx, y1 + dy, 0.5),
                    ]
                };
                self.text(Layer::Label, &rect, 0.0, shade.clone(), 1.0);
            }
        }
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
            [
                at(x0, y0, 1.0),
                at(x1, y0, 1.0),
                at(x1, y1, 1.0),
                at(x0, y1, 1.0),
            ]
        };
        self.text(Layer::Label, &rect, 0.0, glyphs, 1.0);
        self.lines(Layer::Label, &rect, 0.0, lines, 1.0);
    }

    fn badge(
        &mut self,
        layer: Layer,
        rect: &impl Fn(f32, f32, f32, f32) -> [Vec3; 4],
        left: f32,
        alpha: f32,
        kind: Badge,
    ) {
        for run in BADGE_RUNS {
            let [r, g, b, a] = kind.tint(run.color);
            self.quad(
                layer,
                rect(
                    left + run.x,
                    run.y,
                    left + run.x + run.width,
                    run.y + run.height,
                ),
                [[0.0; 2]; 4],
                [r, g, b, a * alpha],
                [0.0, 0.0],
            );
        }
    }

    pub fn health_label(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        content: HealthLabel<impl Iterator<Item = (u8, f32)> + Clone>,
        color: Color,
        sneaking: bool,
    ) {
        let anchor = if sneaking {
            anchor - up * (SNEAK_LABEL_SHIFT * NAME_TAG_SCALE)
        } else {
            anchor
        };
        self.health_label_at(
            anchor,
            right * NAME_TAG_SCALE,
            up * NAME_TAG_SCALE,
            content,
            color,
        );
    }

    pub fn gui_health_label(
        &mut self,
        (x, y): (f32, f32),
        scale: f32,
        content: HealthLabel<impl Iterator<Item = (u8, f32)> + Clone>,
        color: Color,
    ) {
        self.health_label_at(
            Vec3::new(x, y, INVENTORY_DEPTH),
            Vec3::X * scale,
            Vec3::NEG_Y * scale,
            content,
            color,
        );
    }

    fn health_label_at(
        &mut self,
        anchor: Vec3,
        right: Vec3,
        up: Vec3,
        content: HealthLabel<impl Iterator<Item = (u8, f32)> + Clone>,
        color: Color,
    ) {
        let at = |x: f32, y: f32| anchor + right * x - up * y;
        let rect =
            |x0: f32, y0: f32, x1: f32, y1: f32| [at(x0, y0), at(x1, y0), at(x1, y1), at(x0, y1)];
        match content {
            HealthLabel::Hearts(bar) => {
                for row in 0..bar.rows() {
                    let half = bar.row_width(row) / 2.0;
                    let y = -(row as f32 * hearts::ROW_HEIGHT);
                    self.quad(
                        Layer::DepthOnly,
                        rect(-half - 1.0, y, half + 1.0, y + hearts::ROW_HEIGHT),
                        [[0.0; 2]; 4],
                        LABEL_BACKGROUND,
                        [0.0, 0.0],
                    );
                }
                for slot in bar.icons().rev() {
                    let x = slot.column as f32 * hearts::ADVANCE - bar.row_width(slot.row) / 2.0;
                    let y = -(slot.row as f32 * hearts::ROW_HEIGHT);
                    let corners = rect(x, y, x + hearts::SIZE, y + hearts::SIZE);
                    self.heart_icon(corners, hearts::EMPTY_ICON, [1.0; 4]);
                    if let Some(fill) = slot.fill {
                        self.heart_icon(
                            corners,
                            fill,
                            if slot.tintable { color } else { [1.0; 4] },
                        );
                    }
                }
            }
            HealthLabel::Text { width, glyphs } => {
                let half = (width / 2.0).trunc();
                self.quad(
                    Layer::DepthOnly,
                    rect(-half - 1.0, -1.0, half + 1.0, 8.0),
                    [[0.0; 2]; 4],
                    LABEL_BACKGROUND,
                    [0.0, 0.0],
                );
                self.text(
                    Layer::Label,
                    &rect,
                    -half,
                    glyphs.map(|(code, x)| (code, x, color, false)),
                    1.0,
                );
            }
        }
    }

    fn heart_icon(&mut self, corners: [Vec3; 4], u: u8, color: Color) {
        let origin = (GUI_ICONS.x, GUI_TOP + GUI_ICONS.y);
        let u = f32::from(u);
        let end = u + hearts::SIZE;
        self.quad(
            Layer::Label,
            corners,
            [
                sheet_uv(origin, u, 0.0),
                sheet_uv(origin, end, 0.0),
                sheet_uv(origin, end, hearts::SIZE),
                sheet_uv(origin, u, hearts::SIZE),
            ],
            color,
            [if color == [1.0; 4] { 1.0 } else { 2.0 }, 0.0],
        );
    }

    fn lines(
        &mut self,
        layer: Layer,
        rect: &impl Fn(f32, f32, f32, f32) -> [Vec3; 4],
        left: f32,
        lines: impl Iterator<Item = LabelLine>,
        alpha: f32,
    ) {
        for line in lines {
            let [r, g, b, a] = line.color;
            self.quad(
                layer,
                rect(left + line.from, line.y, left + line.to, line.y + 1.0),
                [[0.0; 2]; 4],
                [r, g, b, a * alpha],
                [0.0, 0.0],
            );
        }
    }

    fn text(
        &mut self,
        layer: Layer,
        rect: &impl Fn(f32, f32, f32, f32) -> [Vec3; 4],
        left: f32,
        glyphs: impl Iterator<Item = (u8, f32, Color, bool)>,
        alpha: f32,
    ) {
        for (code, x, tint, italic) in glyphs {
            if code == b' ' || code >= 128 {
                continue;
            }
            let x = left + x;
            let u = f32::from(code % 16) * GLYPH_CELL;
            let v = f32::from(code / 16) * GLYPH_CELL;
            let uv = [
                sheet_uv(FONT_ORIGIN, u, v),
                sheet_uv(FONT_ORIGIN, u + GLYPH_CELL, v),
                sheet_uv(FONT_ORIGIN, u + GLYPH_CELL, v + GLYPH_CELL),
                sheet_uv(FONT_ORIGIN, u, v + GLYPH_CELL),
            ];
            let lean = if italic { 1.0 } else { 0.0 };
            let top = rect(x + lean, 0.0, x + GLYPH_CELL + lean, GLYPH_CELL);
            let bottom = rect(x - lean, 0.0, x + GLYPH_CELL - lean, GLYPH_CELL);
            self.quad(
                layer,
                [top[0], top[1], bottom[2], bottom[3]],
                uv,
                [tint[0], tint[1], tint[2], tint[3] * alpha],
                [1.0, 0.0],
            );
        }
    }
}

pub enum HealthLabel<G> {
    Hearts(HeartBar),
    Text { width: f32, glyphs: G },
}

/// Where `EntityMesh::world_text` puts text: the top-left corner of the
/// first line (`anchor`), the reading direction and downward direction
/// (`right` and `up`, unit vectors), the size of a font pixel and the unit
/// vector that points off the surface toward the reader scaled by the gap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldTextPlane {
    pub anchor: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub px: f32,
    pub lift: Vec3,
}

const WORLD_OUTLINE: [(f32, f32); 8] = [
    (-1.0, -1.0),
    (0.0, -1.0),
    (1.0, -1.0),
    (-1.0, 0.0),
    (1.0, 0.0),
    (-1.0, 1.0),
    (0.0, 1.0),
    (1.0, 1.0),
];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelStyle {
    pub background: bool,
    pub shadow: bool,
    pub scale: f32,
    /// The 1.21.11 box: one unit of padding either side of the exact text width and one unit
    /// more below (measured on the real client), where 1.8.9 pads the halved width.
    pub modern_box: bool,
}

impl Default for LabelStyle {
    fn default() -> Self {
        Self {
            background: true,
            shadow: false,
            scale: 1.0,
            modern_box: false,
        }
    }
}

/// How far `label_styled` moves a label along the camera's up axis from the
/// anchor it is given: down when sneaking, and with the scale so the text's
/// bottom stays put. Callers that place labels exactly subtract it.
pub fn label_lift(sneaking: bool, style: LabelStyle) -> f32 {
    let sneak = if sneaking { -SNEAK_LABEL_SHIFT } else { 0.0 };
    (sneak + LABEL_BASELINE * (style.scale() - 1.0)) * NAME_TAG_SCALE
}

impl LabelStyle {
    fn scale(&self) -> f32 {
        if self.scale.is_finite() {
            self.scale.clamp(LABEL_SCALE_RANGE.0, LABEL_SCALE_RANGE.1)
        } else {
            1.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelLine {
    pub from: f32,
    pub to: f32,
    pub y: f32,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, Default)]
struct Range {
    base_vertex: i32,
    count: u32,
}

impl Range {
    fn new(first_vertex: usize, vertices: usize) -> Self {
        Self {
            base_vertex: first_vertex as i32,
            count: (vertices / 4 * 6) as u32,
        }
    }
}

/// The vertices of one layer of an inserted mesh, as the queue reads them.
struct PartLayer(Arc<EntityMesh>, usize);

impl AsRef<[u8]> for PartLayer {
    fn as_ref(&self) -> &[u8] {
        bytemuck::cast_slice(&self.0.batches[self.1].vertices)
    }
}

/// What a stream draws. A layer is drawn in three ranges: the mesh's own vertices before its
/// inserted meshes, the inserted meshes, and its own after them. Own vertices go through the frame
/// arena; inserted ones are written from where they were built into a buffer of their own.
#[derive(Clone, Default)]
struct Geometry {
    own: Option<ArenaSlice>,
    crowd: Option<wgpu::Buffer>,
    ranges: [[Range; 3]; LAYERS],
    /// The [`PackVertex`]es of the own vertices, and of the inserted ones, if a shader pack draws them.
    pack_own: Option<ArenaSlice>,
    pack_crowd: Option<wgpu::Buffer>,
}

impl Geometry {
    fn is_empty(&self) -> bool {
        self.ranges.iter().flatten().all(|r| r.count == 0)
    }

    /// Returns the most quads any one range draws. `for_pack` uploads [`PackVertex`]es too.
    fn upload(
        &mut self,
        (device, queue): (&wgpu::Device, &GatedQueue),
        arena: &mut FrameArena,
        mesh: &EntityMesh,
        for_pack: bool,
    ) -> u32 {
        self.ranges = [[Range::default(); 3]; LAYERS];
        self.own = None;
        self.pack_own = None;
        let crowd: usize = (0..LAYERS).map(|layer| mesh.crowd_vertices(layer)).sum();
        let own: usize = mesh.batches.iter().map(|b| b.vertices.len()).sum();
        // As when the arena cannot hold a frame, one too large for any buffer is not drawn.
        if (crowd * VERTEX_SIZE) as u64 > device.limits().max_buffer_size {
            return 0;
        }
        if own > 0 {
            let Some(slice) = arena.reserve((own * VERTEX_SIZE) as u64) else {
                return 0;
            };
            self.own = Some(slice);
        }
        if crowd > 0 {
            self.reserve_crowd(device, (crowd * VERTEX_SIZE) as u64);
        }
        let mut own_at = 0usize;
        let mut crowd_at = 0usize;
        let mut max_quads = 0u32;
        for (layer, ranges) in self.ranges.iter_mut().enumerate() {
            let (before, after) = mesh.own_around(layer);
            for (i, run) in [(0, before), (2, after)] {
                if let Some(slice) = &self.own
                    && !run.is_empty()
                {
                    let at = (own_at * VERTEX_SIZE) as u64;
                    arena.write(slice, at, bytemuck::cast_slice(run));
                    ranges[i] = Range::new(own_at, run.len());
                    own_at += run.len();
                }
            }
            let first = crowd_at;
            for part in mesh.parts() {
                let len = part.batches[layer].vertices.len();
                if let Some(buffer) = &self.crowd
                    && len > 0
                {
                    let at = (crowd_at * VERTEX_SIZE) as u64;
                    queue.write_buffer_shared(buffer, at, Box::new(PartLayer(part.clone(), layer)));
                    crowd_at += len;
                }
            }
            ranges[CROWD] = Range::new(first, crowd_at - first);
            max_quads = ranges
                .iter()
                .fold(max_quads, |most, r| most.max(r.count / 6));
        }
        if for_pack {
            self.upload_pack((device, queue), arena, mesh);
        }
        max_quads
    }

    fn upload_pack(
        &mut self,
        (device, queue): (&wgpu::Device, &GatedQueue),
        arena: &mut FrameArena,
        mesh: &EntityMesh,
    ) {
        let (own, crowd) = pack_vertices(mesh);
        if !own.is_empty() {
            self.pack_own = arena.upload(bytemuck::cast_slice(&own));
        }
        if !crowd.is_empty() {
            let bytes: Vec<u8> = bytemuck::cast_slice(&crowd).to_vec();
            let size = bytes.len() as u64;
            if let Some(buffer) = reserve(&mut self.pack_crowd, device, size, "entity crowd pack") {
                queue.write_buffer_shared(buffer, 0, Box::new(bytes));
            }
        }
    }

    fn reserve_crowd(&mut self, device: &wgpu::Device, size: u64) {
        reserve(&mut self.crowd, device, size, "entity crowd");
    }

    /// The buffers a shader pack's entity pipelines read for range `i` of a layer.
    fn pack_buffers(&self, i: usize) -> Option<(wgpu::BufferSlice<'_>, wgpu::BufferSlice<'_>)> {
        if i == CROWD {
            Some((
                self.crowd.as_ref()?.slice(..),
                self.pack_crowd.as_ref()?.slice(..),
            ))
        } else {
            Some((self.own.as_ref()?.slice(), self.pack_own.as_ref()?.slice()))
        }
    }
}

/// A vertex buffer of at least `size` bytes in `buffer`, made larger when it is not.
fn reserve<'a>(
    buffer: &'a mut Option<wgpu::Buffer>,
    device: &wgpu::Device,
    size: u64,
    label: &'static str,
) -> Option<&'a wgpu::Buffer> {
    if buffer.as_ref().is_none_or(|b| b.size() < size) {
        let size = size
            .next_power_of_two()
            .min(device.limits().max_buffer_size);
        *buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | read_back_in_tests(),
            mapped_at_creation: false,
        }));
    }
    buffer.as_ref()
}

pub(crate) fn read_back_in_tests() -> wgpu::BufferUsages {
    if cfg!(test) {
        wgpu::BufferUsages::COPY_SRC
    } else {
        wgpu::BufferUsages::empty()
    }
}

/// The index of the middle range, which reads from the crowd buffer.
const CROWD: usize = 1;

/// Batches 0 and 1 are the entities themselves; the others are labels, glint and such.
const BODY_LAYERS: usize = 2;

/// Where shader packs find white in the sheet, for quads without a texture. No skin or cape is there.
const WHITE_ORIGIN: (u32, u32) = (SHEET_WIDTH - WHITE_SIZE, HD_CAPE_TOP);
const WHITE_SIZE: u32 = 4;
const _: () = assert!(HD_CAPES as u32 * HD_CAPE_WIDTH <= SHEET_WIDTH - WHITE_SIZE);

/// What a shader pack gets of `base`, a color lit with `own`, the mesh lamp, when `lamp` is the whole light of the
/// quad: the light of a place baked into `base` comes out, a tint or dye stays.
fn unlit(base: Color, own: [f32; 3], lamp: Lamp) -> Color {
    // Never near zero: even without any light there is a rest of it.
    let plain = |n: usize| base[n] * own[n] / lamp.rgb[n].max(1e-4);
    [plain(0), plain(1), plain(2), base[3]]
}

/// The middle of the white spot, as a texture coordinate.
pub(crate) fn white_uv() -> [f32; 2] {
    let middle = WHITE_SIZE as f32 / 2.0;
    [
        (WHITE_ORIGIN.0 as f32 + middle) / SHEET_WIDTH as f32,
        (WHITE_ORIGIN.1 as f32 + middle) / SHEET_HEIGHT as f32,
    ]
}

/// The vertices the entity pipelines take.
pub(crate) const ENTITY_VERTICES: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: VERTEX_SIZE as u64,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32x2
    ],
};

/// What goes with each of the [`ENTITY_VERTICES`] for shader packs. They light entities themselves, so the color
/// has no light in it.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
struct PackVertex {
    color: [u16; 4],
    normal: [i8; 4],
    /// Block light and sky light.
    light: [u8; 4],
}

pub(crate) const ENTITY_PACK_VERTICES: wgpu::VertexBufferLayout<'static> =
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<PackVertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![6 => Unorm16x4, 4 => Snorm8x4, 5 => Unorm8x4],
    };

/// The pack vertices that go with `vertices`, quad by quad.
fn extend_pack(made: &mut Vec<PackVertex>, vertices: &[EntityVertex], paints: &[Paint]) {
    debug_assert_eq!(vertices.len() / 4, paints.len());
    for (quad, paint) in vertices.as_chunks::<4>().0.iter().zip(paints) {
        let [block, sky] = paint.light.map(|level| level.min(15) * 17);
        let vertex = PackVertex {
            color: paint
                .color
                .map(|c| (c.clamp(0.0, 1.0) * 65535.0).round() as u16),
            normal: quad_normal(quad),
            light: [block, sky, 0, 0],
        };
        made.extend_from_slice(&[vertex; 4]);
    }
}

/// For the vertices of the layers that shader packs draw, in the order [`Geometry::upload`] writes them: the mesh's
/// own (before and after its inserted meshes, layer after layer), and those of its inserted meshes. Both start with
/// the body layers, so they line up with the first vertices of their buffers. Nothing without a pack.
fn pack_vertices(mesh: &EntityMesh) -> (Vec<PackVertex>, Vec<PackVertex>) {
    let (mut own, mut crowd) = (Vec::new(), Vec::new());
    let Some(pack) = &mesh.pack else {
        return (own, crowd);
    };
    for (layer, paints) in pack.layers.iter().enumerate() {
        let (before, after) = mesh.own_around(layer);
        let (first, rest) = paints.split_at((before.len() / 4).min(paints.len()));
        extend_pack(&mut own, before, first);
        extend_pack(&mut own, after, rest);
        for part in mesh.parts() {
            let paints = part
                .pack
                .as_ref()
                .map_or(&[][..], |pack| &pack.layers[layer][..]);
            extend_pack(&mut crowd, &part.batches[layer].vertices, paints);
        }
    }
    (own, crowd)
}

/// How a shader pack draws entities or the hand. Its own bind groups have to be set already.
pub(crate) struct PackEntities<'a> {
    /// For the solid and the translucent quads.
    pub pipelines: &'a [wgpu::RenderPipeline; BODY_LAYERS],
    /// Where the pipelines have the entities' own bind group.
    pub group: u32,
}

/// The outward normal of a quad, as the index order winds it.
fn quad_normal(quad: &[EntityVertex; 4]) -> [i8; 4] {
    let [a, b, c, d] = quad.each_ref().map(|v| Vec3::from(v.pos));
    // Across both diagonals, so that a quad with two equal corners still has one.
    let normal = (d - b).cross(c - a).normalize_or(Vec3::Y) * 127.0;
    [normal.x as i8, normal.y as i8, normal.z as i8, 0]
}

struct Stream {
    bind_group: wgpu::BindGroup,
    slot: Slot,
    fog: wgpu::Buffer,
    geometry: Geometry,
}

impl Stream {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        uniforms: &FrameUniforms,
        slot: Slot,
        layout: &wgpu::BindGroupLayout,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let fog = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::bytes_of(&FogUniform::disabled()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(slot, ENTITY_FRAME_SIZE),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: fog.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Self {
            bind_group,
            slot,
            fog,
            geometry: Geometry::default(),
        }
    }

    fn is_empty(&self) -> bool {
        self.geometry.is_empty()
    }

    fn prepare(
        &mut self,
        (device, queue): (&wgpu::Device, &GatedQueue),
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        (view_proj, origin): (&Mat4, Vec3),
        mesh: &EntityMesh,
        (glint_time, for_pack): (f32, bool),
    ) -> u32 {
        self.geometry.ranges = [[Range::default(); 3]; LAYERS];
        self.geometry.own = None;
        self.geometry.pack_own = None;
        if mesh.is_empty() {
            return 0;
        }
        let frame = EntityFrame {
            view: ViewUniform::new(view_proj, origin),
            glint: glint_offsets(glint_time),
            worn_glint: worn_glint_offsets(glint_time),
        };
        uniforms.set(self.slot, bytemuck::bytes_of(&frame));
        self.geometry.upload((device, queue), arena, mesh, for_pack)
    }

    fn draw_pack(
        &self,
        look: &PackEntities<'_>,
        indices: &wgpu::Buffer,
        pass: &mut wgpu::RenderPass<'_>,
    ) {
        pass.set_bind_group(look.group, &self.bind_group, &[]);
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        for (pipeline, ranges) in look.pipelines.iter().zip(&self.geometry.ranges) {
            for (i, range) in ranges.iter().enumerate() {
                if range.count == 0 {
                    continue;
                }
                let Some((vertices, pack)) = self.geometry.pack_buffers(i) else {
                    continue;
                };
                pass.set_pipeline(pipeline);
                pass.set_vertex_buffer(0, vertices);
                pass.set_vertex_buffer(1, pack);
                pass.draw_indexed(0..range.count, range.base_vertex, 0..1);
            }
        }
    }

    fn draw(
        &self,
        pipelines: &Deferred<[wgpu::RenderPipeline; LAYERS]>,
        indices: &wgpu::Buffer,
        pass: &mut wgpu::RenderPass<'_>,
        first: usize,
    ) {
        let ranges = self.geometry.ranges[first..].iter().flatten();
        if ranges.clone().all(|r| r.count == 0) {
            return;
        }
        let geometry = &self.geometry;
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        for (pipeline, ranges) in pipelines.iter().zip(&geometry.ranges).skip(first) {
            for (i, range) in ranges.iter().enumerate() {
                let vertices = if i == CROWD {
                    geometry.crowd.as_ref().map(|b| b.slice(..))
                } else {
                    geometry.own.as_ref().map(ArenaSlice::slice)
                };
                if let Some(vertices) = vertices
                    && range.count > 0
                {
                    pass.set_pipeline(pipeline);
                    pass.set_vertex_buffer(0, vertices);
                    pass.draw_indexed(0..range.count, range.base_vertex, 0..1);
                }
            }
        }
    }
}

pub struct EntityRenderer {
    layout: wgpu::BindGroupLayout,
    sheet_view: wgpu::TextureView,
    /// Whether a shader pack draws the bodies, which takes [`PackVertex`]es.
    for_pack: bool,
    pipelines: Deferred<[wgpu::RenderPipeline; LAYERS]>,
    depth_reset: Deferred<wgpu::RenderPipeline>,
    sheet: wgpu::Texture,
    quad_indices: QuadIndices,
    world: Stream,
    gui: Stream,
    hand: Stream,
    /// The glint clock in seconds, shared by the world, GUI and hand streams.
    glint_time: f32,
}

const VERTEX_SIZE: usize = std::mem::size_of::<EntityVertex>();

impl EntityRenderer {
    pub(crate) fn sheet_view(&self) -> wgpu::TextureView {
        self.sheet.create_view(&Default::default())
    }

    pub fn new(
        device: &wgpu::Device,
        uniforms: &FrameUniforms,
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
    ) -> Self {
        let sheet = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("entity sheet"),
            size: wgpu::Extent3d {
                width: SHEET_WIDTH,
                height: SHEET_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = sheet.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("entity sheet"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("entities"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let world = Stream::new(
            device,
            "world entities",
            uniforms,
            Slot::Entities,
            &layout,
            &view,
            &sampler,
        );
        let gui = Stream::new(
            device,
            "gui entities",
            uniforms,
            Slot::Gui,
            &layout,
            &view,
            &sampler,
        );
        let hand = Stream::new(
            device,
            "hand entities",
            uniforms,
            Slot::Hand,
            &layout,
            &view,
            &sampler,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("entities"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("entities.wgsl"));
                let make_full =
                    |label, cull, compare, depth_write, entry: &str, blend: wgpu::BlendState| {
                        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                            label: Some(label),
                            layout: Some(&pipeline_layout),
                            vertex: wgpu::VertexState {
                                module: &shader,
                                entry_point: Some("vs_main"),
                                compilation_options: Default::default(),
                                buffers: &[Some(ENTITY_VERTICES)],
                            },
                            primitive: wgpu::PrimitiveState {
                                cull_mode: cull,
                                ..Default::default()
                            },
                            depth_stencil: Some(wgpu::DepthStencilState {
                                format: depth_format,
                                depth_write_enabled: Some(depth_write),
                                depth_compare: Some(compare),
                                stencil: Default::default(),
                                bias: Default::default(),
                            }),
                            multisample: Default::default(),
                            fragment: Some(wgpu::FragmentState {
                                module: &shader,
                                entry_point: Some(entry),
                                compilation_options: Default::default(),
                                targets: &[Some(wgpu::ColorTargetState {
                                    format: color_format,
                                    blend: Some(blend),
                                    write_mask: wgpu::ColorWrites::ALL,
                                })],
                            }),
                            multiview_mask: None,
                            cache: None,
                        })
                    };
                let make = |label, cull, compare, depth_write| {
                    make_full(
                        label,
                        cull,
                        compare,
                        depth_write,
                        "fs_main",
                        wgpu::BlendState::ALPHA_BLENDING,
                    )
                };
                let additive = wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::Zero,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                };
                [
                    make(
                        "entity models",
                        Some(wgpu::Face::Back),
                        wgpu::CompareFunction::LessEqual,
                        true,
                    ),
                    make(
                        "translucent entity layers",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        false,
                    ),
                    make(
                        "labels see-through",
                        None,
                        wgpu::CompareFunction::Always,
                        false,
                    ),
                    make(
                        "labels depth-tested",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        false,
                    ),
                    make("labels", None, wgpu::CompareFunction::LessEqual, true),
                    make_full(
                        "glint",
                        Some(wgpu::Face::Back),
                        wgpu::CompareFunction::LessEqual,
                        false,
                        "fs_glint",
                        additive,
                    ),
                    make_full(
                        "emissive",
                        Some(wgpu::Face::Back),
                        wgpu::CompareFunction::LessEqual,
                        false,
                        "fs_emissive",
                        additive,
                    ),
                    make_full(
                        "world border",
                        None,
                        wgpu::CompareFunction::LessEqual,
                        false,
                        "fs_border",
                        wgpu::BlendState::ALPHA_BLENDING,
                    ),
                ]
            })
        };
        let depth_reset = {
            let device = device.clone();
            Deferred::after_first_frame(move || {
                let shader = device.create_shader_module(wgpu::include_wgsl!("depth_reset.wgsl"));
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("depth reset"),
                    bind_group_layouts: &[],
                    immediate_size: 0,
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("depth reset"),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_main"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: depth_format,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Always),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_main"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: color_format,
                            blend: None,
                            write_mask: wgpu::ColorWrites::empty(),
                        })],
                    }),
                    multiview_mask: None,
                    cache: None,
                })
            })
        };
        let quad_indices = QuadIndices::new(
            device,
            "entity quad indices",
            INITIAL_ENTITY_QUADS,
            ENTITY_QUAD_WINDING,
        );
        Self {
            layout,
            sheet_view: view,
            for_pack: false,
            pipelines,
            depth_reset,
            sheet,
            quad_indices,
            world,
            gui,
            hand,
            glint_time: 0.0,
        }
    }

    /// Sets the glint clock (seconds, already scaled by the Glint colour
    /// mod's speed). Read at prepare, so every glint drawn this frame moves,
    /// whatever mesh it comes from.
    pub fn set_glint_time(&mut self, seconds: f32) {
        self.glint_time = if seconds.is_finite() { seconds } else { 0.0 };
    }

    fn write_region(&self, queue: &GatedQueue, data: &[u8], origin: (u32, u32), layout: Region) {
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.sheet,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: origin.0,
                    y: origin.1,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &data[layout.bytes()],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(layout.stride),
                rows_per_image: Some(layout.height),
            },
            wgpu::Extent3d {
                width: layout.width,
                height: layout.height,
                depth_or_array_layers: 1,
            },
        );
    }

    pub fn set_skins(&self, queue: &GatedQueue, steve: &Image, alex: &Image) -> bool {
        let valid = |image: &Image| {
            image.width == SKIN_SIZE
                && image.height == SKIN_SIZE
                && image.rgba.len() == (SKIN_SIZE * SKIN_SIZE * 4) as usize
        };
        if !valid(steve) || !valid(alex) {
            return false;
        }
        let layout = Region::image(SKIN_SIZE, SKIN_SIZE);
        self.write_region(queue, &steve.rgba, STEVE_ORIGIN, layout);
        self.write_region(queue, &alex.rgba, ALEX_ORIGIN, layout);
        true
    }

    pub fn set_slot(&self, queue: &GatedQueue, slot: u16, image: &Image) -> bool {
        let fits = slot < SKIN_SLOTS
            && image.width == SKIN_SIZE
            && (1..=SKIN_SIZE).contains(&image.height)
            && image.rgba.len() == (image.width * image.height * 4) as usize;
        if !fits {
            return false;
        }
        let layout = Region::image(image.width, image.height);
        self.write_region(queue, &image.rgba, slot_origin(slot), layout);
        true
    }

    pub fn set_hd_cape(&self, queue: &GatedQueue, index: u16, image: &Image) -> bool {
        let fits = index < HD_CAPES
            && image.width == HD_CAPE_WIDTH
            && image.height == HD_CAPE_HEIGHT
            && image.rgba.len() == (image.width * image.height * 4) as usize;
        if fits {
            let layout = Region::image(image.width, image.height);
            self.write_region(queue, &image.rgba, hd_cape_origin(index), layout);
        }
        fits
    }

    pub fn set_cosmetic_texture(&self, queue: &GatedQueue, index: u16, image: &Image) -> bool {
        let sides = 1..=COSMETIC_TEXTURE_SIZE;
        let fits = index < COSMETIC_TEXTURES
            && sides.contains(&image.width)
            && sides.contains(&image.height)
            && image.rgba.len() == (image.width * image.height * 4) as usize;
        if fits {
            let layout = Region::image(image.width, image.height);
            self.write_region(queue, &image.rgba, cosmetic_origin(index), layout);
        }
        fits
    }

    pub fn set_hd_cape_front(&self, queue: &GatedQueue, index: u16, face: &[u8]) -> bool {
        let (w, h) = HD_CAPE_FRONT;
        let fits = index < HD_CAPES && face.len() == (w * h * 4) as usize;
        if fits {
            let (x, y) = hd_cape_origin(index);
            let origin = (x + HD_CAPE_SCALE, y + HD_CAPE_SCALE);
            self.write_region(queue, face, origin, Region::image(w, h));
        }
        fits
    }

    /// Writes a 128x128 glyph sheet (`font/ascii.png`) where world labels
    /// read their glyphs, for clients that bring their own font image.
    pub fn set_label_font(&self, queue: &GatedQueue, sheet: &Image) -> bool {
        let fits = sheet.width == GUI_FONT.size
            && sheet.height == GUI_FONT.size
            && sheet.rgba.len() == (sheet.width * sheet.height * 4) as usize;
        if fits {
            self.write_region(
                queue,
                &sheet.rgba,
                FONT_ORIGIN,
                Region::image(sheet.width, sheet.height),
            );
        }
        fits
    }

    pub fn set_font(&self, queue: &GatedQueue, gui_rgba: &[u8]) -> bool {
        if gui_rgba.len() != (GUI_ATLAS_SIZE * GUI_ATLAS_HEIGHT * 4) as usize {
            return false;
        }
        let layout = Region {
            offset: u64::from((GUI_FONT.y * GUI_ATLAS_SIZE + GUI_FONT.x) * 4),
            stride: GUI_ATLAS_SIZE * 4,
            width: GUI_FONT.size,
            height: GUI_FONT.size,
        };
        self.write_region(queue, gui_rgba, FONT_ORIGIN, layout);
        self.write_region(
            queue,
            gui_rgba,
            (0, GUI_TOP),
            Region::image(GUI_ATLAS_SIZE, GUI_ATLAS_SIZE),
        );
        self.write_region(
            queue,
            gui_rgba,
            (0, ENTITY_ICONS_TOP),
            Region {
                offset: u64::from(GUI_ICONS_EXTRA_TOP * GUI_ATLAS_SIZE * 4),
                stride: GUI_ATLAS_SIZE * 4,
                width: GUI_ATLAS_SIZE,
                height: GUI_ICONS_EXTRA_HEIGHT,
            },
        );
        true
    }

    pub fn set_gui_region(&self, queue: &GatedQueue, x: u32, y: u32, image: &Image) -> bool {
        let (width, height) = (image.width, image.height);
        let valid = width > 0
            && height > 0
            && width <= GUI_ATLAS_SIZE.saturating_sub(x)
            && image.rgba.len() == (width * height * 4) as usize;
        if !valid {
            return false;
        }
        let layout = Region::image(width, height);
        if y + height <= GUI_ATLAS_SIZE {
            self.write_region(queue, &image.rgba, (x, GUI_TOP + y), layout);
        } else if y >= BANNER_BAND_TOP && y + height <= GUI_WINDOWS_TOP {
            let top = BANNER_TOP + y - BANNER_BAND_TOP;
            self.write_region(queue, &image.rgba, (x, top), layout);
        }
        true
    }

    pub fn set_fog(&self, queue: &GatedQueue, fog: &FogUniform) {
        queue.write_buffer(&self.world.fog, 0, bytemuck::bytes_of(fog));
    }

    pub fn set_mob_textures(&self, queue: &GatedQueue, textures: &[Option<Image>]) {
        for (index, image) in textures.iter().take(MOB_TEXTURE_COUNT).enumerate() {
            let Some(image) = image else { continue };
            let spec = MOB_TEXTURES[index];
            let fits = image.width == spec.width
                && image.height == spec.height
                && image.rgba.len() == (spec.width * spec.height * 4) as usize;
            if fits {
                let (x, y) = MOB_ORIGINS[index];
                let layout = Region::image(spec.width, spec.height);
                self.write_region(queue, &image.rgba, (x, MOB_TOP + y), layout);
            }
        }
    }

    pub fn set_map(&self, queue: &GatedQueue, slot: u16, rgba: &[u8]) -> bool {
        if slot >= MAP_SLOTS || rgba.len() != (MAP_PIXELS * MAP_PIXELS * 4) as usize {
            return false;
        }
        let layout = Region::image(MAP_PIXELS, MAP_PIXELS);
        let origin = map_slot_origin(slot);
        self.write_region(queue, rgba, origin, layout);
        true
    }

    pub fn set_map_art(
        &self,
        queue: &GatedQueue,
        background: &Image,
        icons: &Image,
        border: &Image,
    ) -> bool {
        let background = fit_square(background, MAP_PIXELS);
        let icons = fit_square(icons, MAP_PIXELS);
        let border = fit_square(border, BORDER_TEXTURE_SIZE);
        let (Some(background), Some(icons), Some(border)) = (background, icons, border) else {
            return false;
        };
        let small = Region::image(MAP_PIXELS, MAP_PIXELS);
        self.write_region(queue, &background, MAP_BACKGROUND_ORIGIN, small);
        self.write_region(queue, &icons, MAP_ICONS_ORIGIN, small);
        let large = Region::image(BORDER_TEXTURE_SIZE, BORDER_TEXTURE_SIZE);
        self.write_region(queue, &border, BORDER_ORIGIN, large);
        true
    }

    pub fn set_glint(&self, queue: &GatedQueue, image: &Image) -> bool {
        let fits = image.width == GLINT_SIZE
            && image.height == GLINT_SIZE
            && image.rgba.len() == (GLINT_SIZE * GLINT_SIZE * 4) as usize;
        if !fits {
            return false;
        }
        let layout = Region::image(GLINT_SIZE, GLINT_SIZE);
        self.write_region(queue, &image.rgba, (0, GLINT_TOP), layout);
        true
    }

    pub fn set_armour(&self, queue: &GatedQueue, textures: &[Option<Image>]) {
        for (index, image) in textures.iter().take(ARMOUR_TEXTURES).enumerate() {
            let Some(image) = image else { continue };
            let fits = image.width == ARMOUR_WIDTH
                && image.height == ARMOUR_HEIGHT
                && image.rgba.len() == (ARMOUR_WIDTH * ARMOUR_HEIGHT * 4) as usize;
            if fits {
                let layout = Region::image(ARMOUR_WIDTH, ARMOUR_HEIGHT);
                self.write_region(queue, &image.rgba, armour_origin(index), layout);
            }
        }
    }

    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        view_proj: &Mat4,
        mesh: &EntityMesh,
    ) {
        let origin = uniforms.offset(mesh.origin());
        let quads = self.world.prepare(
            (device, queue),
            uniforms,
            arena,
            (view_proj, origin),
            mesh,
            (self.glint_time, self.for_pack),
        );
        if quads > 0 {
            self.quad_indices.ensure(device, quads);
        }
    }

    pub fn prepare_gui(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        projection: &Mat4,
        mesh: &EntityMesh,
    ) {
        let quads = self.gui.prepare(
            (device, queue),
            uniforms,
            arena,
            (projection, Vec3::ZERO),
            mesh,
            (self.glint_time, false),
        );
        if quads > 0 {
            self.quad_indices.ensure(device, quads);
        }
    }

    pub fn prepare_hand(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        arena: &mut FrameArena,
        projection: &Mat4,
        mesh: &EntityMesh,
    ) {
        let quads = self.hand.prepare(
            (device, queue),
            uniforms,
            arena,
            (projection, Vec3::ZERO),
            mesh,
            (self.glint_time, self.for_pack),
        );
        if quads > 0 {
            self.quad_indices.ensure(device, quads);
        }
    }

    pub fn has_hand(&self) -> bool {
        !self.hand.is_empty()
    }

    pub fn reset_depth(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.depth_reset);
        pass.draw(0..3, 0..1);
    }

    pub fn draw_hand(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.hand
            .draw(&self.pipelines, self.quad_indices.buffer(), pass, 0);
    }

    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// The view shader packs read; unlike `sheet_view()` it stays the same.
    pub(crate) fn pack_sheet(&self) -> &wgpu::TextureView {
        &self.sheet_view
    }

    /// Call before the `prepare` functions: whether `draw_pack` and `draw_pack_hand` will be used.
    pub(crate) fn set_pack(&mut self, queue: &GatedQueue, active: bool) {
        if active && !self.for_pack {
            let white = [255; (WHITE_SIZE * WHITE_SIZE * 4) as usize];
            let layout = Region::image(WHITE_SIZE, WHITE_SIZE);
            self.write_region(queue, &white, WHITE_ORIGIN, layout);
        }
        self.for_pack = active;
    }

    /// How many indices `draw_pack` draws, once everything is prepared.
    #[cfg(test)]
    pub(crate) fn pack_indices(&self) -> u32 {
        let geometry = &self.world.geometry;
        let bodies = geometry.ranges[..BODY_LAYERS]
            .iter()
            .flat_map(|ranges| ranges.iter().enumerate());
        bodies
            .filter(|(i, _)| geometry.pack_buffers(*i).is_some())
            .map(|(_, range)| range.count)
            .sum()
    }

    pub(crate) fn draw_pack(&self, pass: &mut wgpu::RenderPass<'_>, look: &PackEntities<'_>) {
        self.world.draw_pack(look, self.quad_indices.buffer(), pass);
    }

    pub(crate) fn draw_pack_hand(&self, pass: &mut wgpu::RenderPass<'_>, look: &PackEntities<'_>) {
        self.hand.draw_pack(look, self.quad_indices.buffer(), pass);
    }

    /// What `draw_pack` leaves out: labels, glint, glowing eyes and the world border.
    pub(crate) fn draw_extras(&self, pass: &mut wgpu::RenderPass<'_>) {
        let indices = self.quad_indices.buffer();
        self.world.draw(&self.pipelines, indices, pass, BODY_LAYERS);
    }

    pub(crate) fn draw_hand_extras(&self, pass: &mut wgpu::RenderPass<'_>) {
        let indices = self.quad_indices.buffer();
        self.hand.draw(&self.pipelines, indices, pass, BODY_LAYERS);
    }

    pub fn has_gui(&self) -> bool {
        !self.gui.is_empty()
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.world
            .draw(&self.pipelines, self.quad_indices.buffer(), pass, 0);
    }

    pub fn draw_gui(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.gui
            .draw(&self.pipelines, self.quad_indices.buffer(), pass, 0);
    }
}

#[derive(Debug, Clone, Copy)]
struct Region {
    offset: u64,
    stride: u32,
    width: u32,
    height: u32,
}

impl Region {
    /// The queue copies all bytes it is given, so callers pass the region and not the whole sheet.
    fn bytes(&self) -> std::ops::Range<usize> {
        let start = self.offset as usize;
        let last_row = self.stride as usize * (self.height as usize).saturating_sub(1);
        start..start + last_row + self.width as usize * 4
    }

    fn image(width: u32, height: u32) -> Self {
        Self {
            offset: 0,
            stride: width * 4,
            width,
            height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::SKIN_PARTS_ALL;

    /// The pack vertices of a mesh without inserted meshes.
    fn own_pack(mesh: &EntityMesh) -> Vec<PackVertex> {
        let (own, crowd) = pack_vertices(mesh);
        assert!(crowd.is_empty());
        own
    }

    /// The size and place compared with pictures of the real client wearing a hat from a resource pack.
    #[test]
    fn a_block_on_the_head_follows_the_head_display_of_its_model() {
        let on_head = |head: mako_assets::ItemDisplay, skull| {
            let model = HeldModel {
                quads: Vec::new(),
                block: true,
                frame_turned: false,
                third_person: Default::default(),
                first_person: Default::default(),
                head,
            };
            head_item_matrix(&HeadItem {
                held: HeldItem {
                    model: &model,
                    enchanted: false,
                    uv_shift: [0.0; 2],
                    skull_skin: None,
                    tints: [[1.0; 4]; 5],
                },
                skull,
            })
        };
        let plain = mako_assets::ItemDisplay::default();
        let grown = mako_assets::ItemDisplay {
            scale: [1.6; 3],
            ..plain
        };
        let moved = mako_assets::ItemDisplay {
            translation: [3.0 / 16.0, 5.0 / 16.0, -4.0 / 16.0],
            ..plain
        };
        let centre = |display| on_head(display, false).transform_point3(Vec3::splat(0.5));
        let width = |display| on_head(display, false).transform_vector3(Vec3::X).length();
        assert!((width(plain) - 0.625).abs() < 1e-5);
        assert!((width(grown) - 1.0).abs() < 1e-5);
        assert!((centre(plain) - Vec3::new(0.0, -0.25, 0.0)).length() < 1e-5);
        assert!((centre(grown) - centre(plain)).length() < 1e-5);
        let shift = centre(moved) - centre(plain);
        assert!(
            (shift - 1.25 * Vec3::new(-3.0, -5.0, -4.0) / 16.0).length() < 1e-5,
            "{shift}"
        );
        assert_eq!(on_head(plain, true), on_head(moved, true));
    }

    fn player(model: SkinModel, textured: bool) -> PlayerInstance {
        PlayerInstance {
            position: Vec3::new(0.5, 64.0, 0.5),
            body_yaw: 30.0,
            pose: PlayerPose::default(),
            model,
            textured,
            hurt: false,
            death: 0.0,
            skin: None,
            cape: None,
            layers: SKIN_PARTS_ALL,
            local: false,
            armour: [None; ARMOUR_SLOTS],
        }
    }

    fn suit(material: u8, dye: Option<u32>) -> [Option<Armour>; ARMOUR_SLOTS] {
        [Some(Armour {
            material,
            dye,
            enchanted: false,
        }); ARMOUR_SLOTS]
    }

    fn sword() -> HeldModel {
        let quad = |z: f32, tint: u8| mako_assets::HeldQuad {
            corners: [[0.0, 1.0, z], [1.0, 1.0, z], [1.0, 0.0, z], [0.0, 0.0, z]],
            uv: [[10.0, 20.0], [26.0, 20.0], [26.0, 36.0], [10.0, 36.0]],
            normal: [0.0, 0.0, 1.0],
            tint,
        };
        HeldModel {
            quads: vec![quad(0.53, 0), quad(0.47, TINT_NONE)],
            block: false,
            frame_turned: false,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        }
    }

    fn quads_in_rows(mesh: &EntityMesh, top: u32, height: u32) -> usize {
        mesh.batches[Layer::Model as usize]
            .vertices
            .chunks(4)
            .filter(|quad| {
                quad.iter().all(|v| {
                    let y = (v.uv[1] * SHEET_HEIGHT as f32).round() as u32;
                    (top..=top + height).contains(&y)
                })
            })
            .count()
    }

    #[test]
    fn a_sleeping_player_lies_flat_with_the_head_at_the_pillow() {
        let at = Vec3::new(0.5, 64.6875, 0.5);
        for (head, axis, sign) in [
            ([0.0, 1.0], 2, 1.0),
            ([0.0, -1.0], 2, -1.0),
            ([1.0, 0.0], 0, 1.0),
            ([-1.0, 0.0], 0, -1.0),
        ] {
            let mut mesh = EntityMesh::default();
            let mut instance = player(SkinModel::Classic, true);
            instance.position = at;
            mesh.player_sleeping(&instance, None, head);
            let points: Vec<Vec3> = mesh.positions().collect();
            let along = |p: &Vec3| (p[axis] - at[axis]) * sign;
            let top = points.iter().map(along).fold(f32::MIN, f32::max);
            let bottom = points.iter().map(along).fold(f32::MAX, f32::min);
            assert!(top < 0.2 && top > -0.1, "{head:?} head end {top}");
            assert!((1.7..2.1).contains(&(top - bottom)), "{head:?} {bottom}");
            let low = points.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            let high = points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
            assert!(high - low < 0.6, "{head:?} thickness {}", high - low);
            assert!(low > at.y - 0.4 && high < at.y + 0.4);
        }
    }

    #[test]
    fn armour_pieces_add_their_boxes_from_the_armour_rows() {
        let mut plain = EntityMesh::default();
        plain.player(&player(SkinModel::Classic, true));
        let base = plain.quad_count();
        for (slot, boxes) in [(0, 2), (1, 3), (2, 3), (3, 1)] {
            let mut mesh = EntityMesh::default();
            let mut armour = [None; ARMOUR_SLOTS];
            armour[slot] = Some(Armour {
                material: 3,
                dye: None,
                enchanted: false,
            });
            mesh.player(&PlayerInstance {
                armour,
                ..player(SkinModel::Classic, true)
            });
            assert_eq!(mesh.quad_count(), base + boxes * 6, "slot {slot}");
            assert_eq!(
                quads_in_rows(&mesh, ARMOUR_TOP, 32),
                boxes * 6,
                "slot {slot}"
            );
        }
    }

    #[test]
    fn armour_picks_layer_one_or_two_and_the_material_cell() {
        let mut mesh = EntityMesh::default();
        let mut armour = [None; ARMOUR_SLOTS];
        armour[1] = Some(Armour {
            material: 2,
            dye: None,
            enchanted: false,
        });
        mesh.player(&PlayerInstance {
            armour,
            ..player(SkinModel::Classic, true)
        });
        let cell = (2 * 2 + 1) as f32 * 64.0;
        let in_leggings_cell = mesh.batches[Layer::Model as usize]
            .vertices
            .iter()
            .filter(|v| v.uv[1] * SHEET_HEIGHT as f32 >= ARMOUR_TOP as f32)
            .all(|v| {
                let x = v.uv[0] * SHEET_WIDTH as f32;
                (cell..=cell + 64.0).contains(&x)
            });
        assert!(in_leggings_cell);
    }

    #[test]
    fn leather_is_tinted_and_gets_an_overlay_pass() {
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            armour: suit(0, Some(0xff0000)),
            ..player(SkinModel::Classic, true)
        });
        let mut iron = EntityMesh::default();
        iron.player(&PlayerInstance {
            armour: suit(2, None),
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count() - iron.quad_count(), 9 * 6);
        let reds = mesh.batches[Layer::Model as usize]
            .vertices
            .iter()
            .filter(|v| v.uv[1] * SHEET_HEIGHT as f32 >= ARMOUR_TOP as f32)
            .filter(|v| v.color[0] > 0.2 && v.color[1] == 0.0 && v.color[2] == 0.0)
            .count();
        assert!(reds >= 9 * 6 * 4 / 2, "{reds}");
        let mut default_dye = EntityMesh::default();
        default_dye.player(&PlayerInstance {
            armour: suit(0, None),
            ..player(SkinModel::Classic, true)
        });
        let brown = unpack(LEATHER_DEFAULT);
        assert!(
            default_dye.batches[Layer::Model as usize]
                .vertices
                .iter()
                .any(|v| v.color[0] <= brown[0] && v.color[0] > 0.3 && v.color[2] < v.color[0])
        );
    }

    #[test]
    fn armour_follows_the_hurt_tint_only_while_the_old_look_asks_for_it() {
        let hurt_armour = |armour_hurt: bool| {
            let mut mesh = EntityMesh::default();
            mesh.set_old_look(false, armour_hurt);
            mesh.player(&PlayerInstance {
                armour: suit(2, None),
                hurt: true,
                ..player(SkinModel::Classic, true)
            });
            let vertices = &mesh.batches[Layer::Model as usize].vertices;
            let armour = |v: &&EntityVertex| v.uv[1] * SHEET_HEIGHT as f32 >= ARMOUR_TOP as f32;
            let body = |v: &&EntityVertex| !armour(v);
            let tinted = |vertices: Vec<&EntityVertex>| {
                !vertices.is_empty() && vertices.iter().all(|v| v.extra[1] > 0.0)
            };
            (
                tinted(vertices.iter().filter(armour).collect()),
                tinted(vertices.iter().filter(body).collect()),
            )
        };
        assert_eq!(hurt_armour(true), (true, true));
        assert_eq!(hurt_armour(false), (false, true));
        assert!(!EntityMesh::default().armour_hurt);
    }

    #[test]
    fn unknown_materials_draw_nothing() {
        let mut plain = EntityMesh::default();
        plain.player(&player(SkinModel::Classic, true));
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            armour: suit(9, None),
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count(), plain.quad_count());
    }

    #[test]
    fn a_held_item_adds_its_quads_tinted_by_layer() {
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0, 0.0, 0.0, 1.0]; 5],
        };
        let mut plain = EntityMesh::default();
        plain.player(&player(SkinModel::Classic, true));
        let mut mesh = EntityMesh::default();
        mesh.player_held(&player(SkinModel::Classic, true), Some(&held));
        assert_eq!(mesh.quad_count(), plain.quad_count() + 2);
        let vertices = &mesh.batches[Layer::Model as usize].vertices;
        let added = &vertices[vertices.len() - 8..];
        assert!(
            added[..4]
                .iter()
                .all(|v| v.color[1] == 0.0 && v.color[0] > 0.0)
        );
        assert!(added[4..].iter().all(|v| v.color[1] > 0.0));
        assert!(
            added
                .iter()
                .all(|v| v.uv[1] * SHEET_HEIGHT as f32 > GUI_TOP as f32)
        );
        assert!(added.iter().all(|v| v.extra == [1.0, 0.0]));
    }

    #[test]
    fn the_old_held_look_moves_only_the_held_item() {
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let draw = |old: bool| {
            let mut mesh = EntityMesh::default();
            mesh.set_old_look(old, true);
            mesh.player_held(&player(SkinModel::Classic, true), Some(&held));
            mesh.batches[Layer::Model as usize]
                .vertices
                .iter()
                .map(|v| v.pos)
                .collect::<Vec<_>>()
        };
        let (new, old) = (draw(false), draw(true));
        assert_eq!(new.len(), old.len());
        let split = new.len() - 8;
        assert_eq!(new[..split], old[..split]);
        assert_ne!(new[split..], old[split..]);
    }

    #[test]
    fn a_held_item_follows_the_right_hand() {
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let centre = |p: &PlayerInstance| {
            let mut mesh = EntityMesh::default();
            mesh.player_held(p, Some(&held));
            let vertices = &mesh.batches[Layer::Model as usize].vertices;
            let added = &vertices[vertices.len() - 8..];
            added.iter().map(|v| Vec3::from(v.pos)).sum::<Vec3>() / 8.0
        };
        let at_rest = centre(&PlayerInstance {
            body_yaw: 0.0,
            ..player(SkinModel::Classic, true)
        });
        let raised = centre(&PlayerInstance {
            body_yaw: 0.0,
            pose: PlayerPose {
                arm: crate::ArmPose::Blocking,
                ..PlayerPose::default()
            },
            ..player(SkinModel::Classic, true)
        });
        assert!((at_rest - raised).length() > 0.05);
        let feet = Vec3::new(0.5, 64.0, 0.5);
        assert!(at_rest.x < feet.x, "{at_rest}");
        assert!(at_rest.y > feet.y && at_rest.y < feet.y + 1.6, "{at_rest}");
    }

    #[test]
    fn the_first_person_arm_is_one_box_with_an_optional_sleeve() {
        let arm = |model, sleeve| HandArm {
            model,
            skin: None,
            textured: true,
            sleeve,
            light: Mat3::IDENTITY,
        };
        let mut mesh = EntityMesh::default();
        mesh.hand_arm(Mat4::IDENTITY, &arm(SkinModel::Classic, false));
        assert_eq!(mesh.quad_count(), 6);
        mesh.clear();
        mesh.hand_arm(Mat4::IDENTITY, &arm(SkinModel::Slim, true));
        assert_eq!(mesh.quad_count(), 12);
        let vertices = &mesh.batches[Layer::Model as usize].vertices;
        assert!(vertices.iter().all(|v| v.extra[0] == 1.0));
        mesh.clear();
        let untextured = HandArm {
            textured: false,
            ..arm(SkinModel::Classic, true)
        };
        mesh.hand_arm(Mat4::IDENTITY, &untextured);
        assert_eq!(mesh.quad_count(), 6);
    }

    #[test]
    fn map_arms_apply_the_holding_pitch_to_the_right_arm_only() {
        let arm = HandArm {
            model: SkinModel::Classic,
            skin: None,
            textured: true,
            sleeve: false,
            light: Mat3::IDENTITY,
        };
        let mut empty = EntityMesh::default();
        empty.hand_arm(Mat4::IDENTITY, &arm);
        let mut map = EntityMesh::default();
        map.hand_map_arms(
            MapArms {
                right: Mat4::IDENTITY,
                left: Mat4::IDENTITY,
            },
            &arm,
        );
        assert_eq!(map.quad_count(), 12);
        let empty_pos: Vec<Vec3> = empty.positions().collect();
        let map_pos: Vec<Vec3> = map.positions().collect();
        let right_diff = empty_pos
            .iter()
            .zip(&map_pos[..empty_pos.len()])
            .map(|(a, b)| (*a - *b).length())
            .fold(0.0f32, f32::max);
        assert!(right_diff > 0.1, "{right_diff}");
    }

    #[test]
    fn map_card_icons_follow_vanilla_axes_and_cardinal_rotations() {
        let icons = [
            MapCardIcon {
                kind: 0,
                rotation: 0,
                x: 0,
                z: 0,
            },
            MapCardIcon {
                kind: 3,
                rotation: 4,
                x: 40,
                z: -30,
            },
            MapCardIcon {
                kind: 1,
                rotation: 8,
                x: -40,
                z: 30,
            },
        ];
        let mut mesh = EntityMesh::default();
        mesh.map_card(
            Mat4::IDENTITY,
            &MapCard {
                slot: 0,
                icons: &icons,
            },
            [1.0; 3],
        );
        let verts = &mesh.batches[Layer::Model as usize].vertices;
        let icon_verts = |i: usize| &verts[(2 + i) * 4..(3 + i) * 4];
        let south = icon_verts(0);
        assert!(south[0].pos[1] < south[2].pos[1]);
        let west = icon_verts(1);
        let west_center_y = (west[0].pos[1] + west[2].pos[1]) * 0.5;
        assert!(
            west_center_y > 75.0 && west_center_y < 82.0,
            "{west_center_y}"
        );
        assert!(west[0].pos[0] < west[2].pos[0]);
        let north = icon_verts(2);
        let north_center_y = (north[0].pos[1] + north[2].pos[1]) * 0.5;
        assert!(
            north_center_y > 46.0 && north_center_y < 52.0,
            "{north_center_y}"
        );
        assert!(north[0].pos[1] > north[2].pos[1]);
    }

    fn model_colors(mesh: &EntityMesh) -> Vec<[f32; 4]> {
        mesh.batches[Layer::Model as usize]
            .vertices
            .iter()
            .map(|v| v.color)
            .collect()
    }

    #[test]
    fn the_lamp_darkens_the_first_person_arm_and_item() {
        let arm = HandArm {
            model: SkinModel::Classic,
            skin: None,
            textured: true,
            sleeve: false,
            light: Mat3::IDENTITY,
        };
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut lit = EntityMesh::default();
        lit.hand_arm(Mat4::IDENTITY, &arm);
        lit.hand_item(Mat4::IDENTITY, &held, Mat3::IDENTITY);
        let mut dark = EntityMesh::default();
        dark.set_lamp([0.25, 0.5, 0.125]);
        dark.hand_arm(Mat4::IDENTITY, &arm);
        dark.hand_item(Mat4::IDENTITY, &held, Mat3::IDENTITY);
        let (lit, dark) = (model_colors(&lit), model_colors(&dark));
        assert_eq!(lit.len(), dark.len());
        assert!(!lit.is_empty());
        for (l, d) in lit.iter().zip(&dark) {
            assert!((d[0] - l[0] * 0.25).abs() < 1e-6);
            assert!((d[1] - l[1] * 0.5).abs() < 1e-6);
            assert!((d[2] - l[2] * 0.125).abs() < 1e-6);
            assert_eq!(d[3], l[3]);
        }
    }

    #[test]
    fn the_lamp_darkens_a_player_with_armour_and_a_held_item() {
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let instance = PlayerInstance {
            armour: suit(2, None),
            ..player(SkinModel::Classic, true)
        };
        let mut lit = EntityMesh::default();
        lit.player_held(&instance, Some(&held));
        let mut dark = EntityMesh::default();
        dark.set_lamp([0.5; 3]);
        dark.player_held(&instance, Some(&held));
        let (lit, dark) = (model_colors(&lit), model_colors(&dark));
        assert_eq!(lit.len(), dark.len());
        for (l, d) in lit.iter().zip(&dark) {
            assert!((d[0] - l[0] * 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn the_inventory_preview_and_name_tags_ignore_the_lamp() {
        let instance = player(SkinModel::Classic, true);
        let mut lit = EntityMesh::default();
        lit.inventory_player(&instance, (0.0, 0.0), (0.0, 0.0), 1.0);
        let mut dark = EntityMesh::default();
        dark.set_lamp([0.1; 3]);
        dark.inventory_player(&instance, (0.0, 0.0), (0.0, 0.0), 1.0);
        assert_eq!(model_colors(&lit), model_colors(&dark));
        let mut tag = EntityMesh::default();
        tag.set_lamp([0.1; 3]);
        tag.label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            10.0,
            std::iter::once((b'a', 0.0)),
            false,
        );
        let mut reference = EntityMesh::default();
        reference.label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            10.0,
            std::iter::once((b'a', 0.0)),
            false,
        );
        for layer in 0..LAYERS {
            assert_eq!(
                tag.batches[layer]
                    .vertices
                    .iter()
                    .map(|v| v.color)
                    .collect::<Vec<_>>(),
                reference.batches[layer]
                    .vertices
                    .iter()
                    .map(|v| v.color)
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn the_shader_knows_the_sheet_layout() {
        let wgsl = include_str!("entities.wgsl");
        assert!(wgsl.contains(&format!("vec2<f32>({}.0, {}.0)", SHEET_WIDTH, SHEET_HEIGHT)));
        assert!(wgsl.contains(&format!("vec2<f32>(0.0, {}.0)", GLINT_TOP)));
        assert!(wgsl.contains(&format!(
            "BORDER_ORIGIN: vec2<f32> = vec2<f32>(0.0, {}.0)",
            BORDER_ORIGIN.1
        )));
        assert_eq!(SHEET_WIDTH, 2048);
    }

    #[test]
    fn every_map_slot_has_its_own_cell_above_the_border_art() {
        let mut seen = std::collections::HashSet::new();
        for slot in 0..MAP_SLOTS {
            let (x, y) = map_slot_origin(slot);
            assert!(seen.insert((x, y)));
            assert!(x + MAP_PIXELS <= SHEET_WIDTH);
            assert!(y >= MAP_TOP && y + MAP_PIXELS <= BORDER_ORIGIN.1);
        }
        const { assert!(MAP_SLOTS >= 64) };
    }

    #[test]
    fn the_sheet_height_matches_the_shader_constant() {
        assert_eq!(SHEET_HEIGHT, 8064);
    }

    #[test]
    fn held_banner_textures_come_from_the_banner_band_below_the_maps() {
        let band = BANNER_BAND_TOP as f32;
        let [_, v] = held_uv(192.0, band + 64.0);
        assert_eq!((v * SHEET_HEIGHT as f32).round(), (BANNER_TOP + 64) as f32);
        let [_, v] = held_uv(10.0, 384.0);
        assert_eq!((v * SHEET_HEIGHT as f32).round(), (GUI_TOP + 384) as f32);
        const { assert!(BANNER_TOP + BANNER_BAND_HEIGHT == ENTITY_ICONS_TOP) };
        const { assert!(ENTITY_ICONS_TOP + GUI_ICONS_EXTRA_HEIGHT == SHEET_HEIGHT) };
        const { assert!(BANNER_BAND_TOP >= GUI_ATLAS_SIZE) };
    }
    #[test]
    fn the_sheet_leaves_room_for_armour_and_the_gui_copy() {
        const { assert!(ARMOUR_TOP + 32 <= GUI_TOP) };
        assert_eq!(MOB_TOP, GUI_TOP + GUI_ATLAS_SIZE);
        assert_eq!(GLINT_TOP, MOB_TOP + MOB_AREA_HEIGHT);
        assert_eq!(MAP_TOP, GLINT_TOP + GLINT_SIZE);
        assert_eq!(BANNER_TOP, MAP_TOP + MAP_AREA_HEIGHT);
        assert_eq!(ENTITY_ICONS_TOP, BANNER_TOP + BANNER_BAND_HEIGHT);
        assert_eq!(SHEET_HEIGHT, ENTITY_ICONS_TOP + GUI_ICONS_EXTRA_HEIGHT);
        assert!(BORDER_ORIGIN.1 + BORDER_TEXTURE_SIZE <= SHEET_HEIGHT);
        assert!(MAP_ICONS_ORIGIN.0 + MAP_PIXELS <= SHEET_WIDTH);
        assert!(armour_origin(ARMOUR_TEXTURES - 1).0 + ARMOUR_WIDTH <= SHEET_WIDTH);
        assert_eq!(SKIN_SLOTS, 184);
    }

    #[test]
    fn entity_shader_parses_and_validates() {
        use wgpu::naga::valid::{Capabilities, ValidationFlags, Validator};
        let module = wgpu::naga::front::wgsl::parse_str(include_str!("entities.wgsl")).unwrap();
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .unwrap();
        assert!(module.entry_points.iter().any(|e| e.name == "fs_emissive"));
    }

    #[test]
    fn glowing_eyes_ignore_the_lamp_and_shading() {
        let p = crate::mob_model::MobInstance::new(
            crate::mob_model::MobKind::Enderman,
            crate::mob_model::MobLook::default(),
            glam::Vec3::ZERO,
        );
        let mut mesh = EntityMesh::default();
        mesh.set_lamp([0.2; 3]);
        mesh.mob(&p);
        let glow = &mesh.batches[Layer::Emissive as usize].vertices;
        assert!(!glow.is_empty());
        assert!(glow.iter().all(|v| v.color == [1.0, 1.0, 1.0, 1.0]));
    }

    #[test]
    fn glint_quads_carry_the_tint_and_fall_back_to_vanilla() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y];
        let mut mesh = EntityMesh::default();
        mesh.item_glint(corners, [[0.0; 2]; 4], [[0.0; 2]; 4]);
        let vertices = &mesh.batches[Layer::Glint as usize].vertices;
        assert!(vertices.iter().all(|v| v.color == [0.5, 0.25, 0.8, 1.0]));
        mesh.clear();
        mesh.set_glint_tint([0.1, 0.9, 0.3]);
        mesh.item_glint(corners, [[0.0; 2]; 4], [[0.0; 2]; 4]);
        let vertices = &mesh.batches[Layer::Glint as usize].vertices;
        assert!(vertices.iter().all(|v| v.color == [0.1, 0.9, 0.3, 1.0]));
        mesh.set_glint_tint([f32::NAN, 0.0, 0.0]);
        assert_eq!(mesh.glint_tint, GLINT_VANILLA_TINT);
    }

    #[test]
    fn glint_offsets_move_with_time_like_the_inventory_glint() {
        let still = glint_offsets(0.0);
        assert_eq!(still, [0.0; 4]);
        let later = glint_offsets(1.0);
        assert_ne!(later, still);
        // ui.wgsl: first layer t / 3, second -t / 4.873, in tiles.
        assert!((later[0] - 1.0 / 3.0).abs() < 1e-6);
        assert!((later[2] - (1.0 - 1.0 / 4.873)).abs() < 1e-6);
        assert_ne!(glint_offsets(1.5), later);
        // Wrapped to one tile, also deep into the clock, and safe on bad input.
        for t in [0.25, 59.9, 3599.0] {
            assert!(glint_offsets(t).iter().all(|o| (0.0..1.0).contains(o)));
        }
        assert_eq!(glint_offsets(f32::NAN), [0.0; 4]);
    }

    #[test]
    fn glint_quads_are_static_and_the_shader_scrolls_them() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y];
        let texels = [[0.0, 16.0], [16.0, 16.0], [16.0, 32.0], [0.0, 32.0]];
        let mut mesh = EntityMesh::default();
        mesh.item_glint(corners, texels, [[0.0; 2]; 4]);
        mesh.armour_glint(corners, texels, [[0.0; 2]; 4]);
        let vertices = &mesh.batches[Layer::Glint as usize].vertices;
        assert_eq!(vertices[2].uv, [0.25, 0.5]);
        assert_eq!(vertices[6].uv, [0.25, 1.0]);
        assert_eq!(vertices[2].color, [0.5, 0.25, 0.8, 1.0]);
        assert_eq!(vertices[6].color, [0.38, 0.19, 0.608, WORN_GLINT]);
        assert_eq!(
            ENTITY_FRAME_SIZE,
            crate::frame_uniforms::VIEW_UNIFORM_SIZE + 32
        );
        let wgsl = include_str!("entities.wgsl");
        let glint = &wgsl[wgsl.find("fn fs_glint").unwrap()..];
        assert!(glint.contains("vec2<f32>(-50.0, 10.0), vec2<f32>(30.0, -30.0)"));
        assert!(glint.contains("select(1.0, 1.0 / 3.0, worn)"));
    }

    #[test]
    fn the_glint_is_lit_like_what_it_lies_on() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y];
        let mut mesh = EntityMesh::default();
        mesh.set_lamp([0.5, 0.25, 0.5]);
        mesh.item_glint(corners, [[0.0; 2]; 4], [[0.0; 2]; 4]);
        let vertices = &mesh.batches[Layer::Glint as usize].vertices;
        assert!(vertices.iter().all(|v| v.color == [0.25, 0.0625, 0.4, 1.0]));
    }

    #[test]
    fn armour_glint_runs_down_the_armour_texture_at_the_measured_speeds() {
        // Along the glint's first coordinate the layers move -0.4 / 6 and 1.6 / 6 tiles a second.
        let [u0, v0, u1, v1] = worn_glint_offsets(1.0);
        assert!((u0 - (1.0 - 0.4 / 6.0)).abs() < 1e-6);
        assert!((u1 - 1.6 / 6.0).abs() < 1e-6);
        assert!((v0 - 0.4 * 30f32.to_radians().cos() / 3.0).abs() < 1e-6);
        assert!((v1 - 1.6 * 30f32.to_radians().cos() / 3.0).abs() < 1e-6);
        assert!(
            worn_glint_offsets(3599.0)
                .iter()
                .all(|o| (0.0..1.0).contains(o))
        );
        assert_eq!(worn_glint_offsets(f32::NAN), [0.0; 4]);
    }

    fn in_cell(vertices: &[EntityVertex], origin: (u32, u32), width: f32, height: f32) -> bool {
        let (x0, y0) = (origin.0 as f32, origin.1 as f32);
        vertices.iter().all(|v| {
            let (x, y) = (v.uv[0] * SHEET_WIDTH as f32, v.uv[1] * SHEET_HEIGHT as f32);
            (x0 - 0.01..=x0 + width + 0.01).contains(&x)
                && (y0 - 0.01..=y0 + height + 0.01).contains(&y)
        })
    }

    #[test]
    fn a_skinned_player_has_twelve_boxes() {
        let mut mesh = EntityMesh::default();
        mesh.player(&player(SkinModel::Classic, true));
        assert_eq!(mesh.batches[Layer::Model as usize].vertices.len(), 12 * 24);
        assert_eq!(mesh.quad_count(), 12 * 6);
        mesh.clear();
        assert!(mesh.is_empty());
        mesh.player(&player(SkinModel::Slim, false));
        assert_eq!(mesh.quad_count(), 6 * 6);
        let v = mesh.batches[0].vertices[0];
        assert_eq!(v.extra, [0.0, 0.0]);
    }

    #[test]
    fn skin_parts_hide_outer_layers() {
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            layers: 0,
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count(), 6 * 6);
        mesh.clear();
        mesh.player(&PlayerInstance {
            layers: LAYER_HAT | LAYER_LEFT_PANTS,
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count(), 8 * 6);
    }

    #[test]
    fn skin_uvs_land_in_the_right_sheet_cell() {
        let size = SKIN_SIZE as f32;
        let mut mesh = EntityMesh::default();
        mesh.player(&player(SkinModel::Slim, true));
        assert!(in_cell(&mesh.batches[0].vertices, ALEX_ORIGIN, size, size));
        mesh.clear();
        mesh.player(&PlayerInstance {
            hurt: true,
            ..player(SkinModel::Classic, true)
        });
        assert!(in_cell(&mesh.batches[0].vertices, STEVE_ORIGIN, size, size));
        assert_eq!(mesh.batches[0].vertices[0].extra, [1.0, HURT_TINT]);
        mesh.clear();
        mesh.player(&PlayerInstance {
            skin: Some(30),
            ..player(SkinModel::Slim, false)
        });
        assert_eq!(mesh.quad_count(), 12 * 6, "a downloaded skin is textured");
        assert!(in_cell(
            &mesh.batches[0].vertices,
            slot_origin(30),
            size,
            size
        ));
    }

    #[test]
    fn slots_fill_the_sheet_without_overlap() {
        let mut seen = std::collections::HashSet::new();
        for slot in 0..SKIN_SLOTS {
            let (x, y) = slot_origin(slot);
            assert!(x + SKIN_SIZE <= SHEET_WIDTH && y + SKIN_SIZE <= SHEET_HEIGHT);
            assert!(seen.insert((x, y)), "{slot}");
            assert!(x >= FONT_ORIGIN.0 + 128 || y >= 128, "{slot}");
        }
        assert_eq!(SKIN_SLOTS, 184);
    }

    #[test]
    fn capes_add_one_box_from_their_slot() {
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            layers: 0,
            cape: Some(Cape {
                slot: 3,
                shape: Default::default(),
            }),
            ..player(SkinModel::Classic, true)
        });
        assert_eq!(mesh.quad_count(), 6 * 6 + 4 * CAPE_SEGMENTS + 2);
        let cape = &mesh.batches[0].vertices[6 * 24..];
        assert!(in_cell(cape, slot_origin(3), 22.0, 17.0));
    }

    #[test]
    fn no_skin_slot_overlaps_the_hd_cape_band() {
        for slot in 0..SKIN_SLOTS {
            let (x, y) = slot_origin(slot);
            assert!(y + SKIN_SIZE <= HD_CAPE_TOP, "slot {slot} at {x},{y}");
            assert!(hd_cape_index(slot).is_none());
        }
        const { assert!(HD_CAPE_TOP + HD_CAPE_HEIGHT <= SKIN_AREA_HEIGHT) };
        for index in 0..HD_CAPES {
            assert_eq!(hd_cape_index(hd_cape_slot(index)), Some(index));
        }
        assert_eq!(hd_cape_index(u16::MAX - HD_CAPES), None);
    }

    #[test]
    fn an_hd_cape_reads_the_hd_band_at_its_scale() {
        let mut mesh = EntityMesh::default();
        assert!(!mesh.uses_hd_cape(1));
        mesh.player(&PlayerInstance {
            layers: 0,
            cape: Some(Cape {
                slot: hd_cape_slot(1),
                shape: Default::default(),
            }),
            ..player(SkinModel::Classic, true)
        });
        assert!(mesh.uses_hd_cape(1) && !mesh.uses_hd_cape(0));
        let cape = &mesh.batches[0].vertices[6 * 24..];
        assert!(in_cell(
            cape,
            hd_cape_origin(1),
            HD_CAPE_WIDTH as f32,
            HD_CAPE_HEIGHT as f32
        ));
        assert!(!in_cell(cape, hd_cape_origin(1), 22.0, 17.0));
        mesh.clear();
        assert!(!mesh.uses_hd_cape(1));
    }

    #[test]
    fn the_inventory_model_faces_the_viewer_and_stands_on_its_anchor() {
        let mut mesh = EntityMesh::default();
        mesh.inventory_player(
            &PlayerInstance {
                layers: 0,
                ..player(SkinModel::Classic, true)
            },
            (100.0, 200.0),
            (0.0, 0.0),
            30.0,
        );
        let vertices = &mesh.batches[0].vertices;
        let lowest = vertices.iter().map(|v| v.pos[1]).fold(f32::MIN, f32::max);
        let highest = vertices.iter().map(|v| v.pos[1]).fold(f32::MAX, f32::min);
        assert!((lowest - 200.0).abs() < 1.0, "{lowest}");
        assert!((200.0 - highest - 60.0 * 0.9375).abs() < 1.0, "{highest}");
        let center = |quad: &[EntityVertex]| quad.iter().map(|v| v.pos[2]).sum::<f32>() / 4.0;
        assert!(center(&vertices[0..4]) > center(&vertices[4..8]));
        assert!(vertices[0].color[0] > 0.5);
    }

    #[test]
    fn health_labels_only_use_the_depth_tested_layers() {
        for sneaking in [false, true] {
            let mut mesh = EntityMesh::default();
            mesh.health_label(
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                HealthLabel::Text {
                    width: 12.0,
                    glyphs: [(b'1', 0.0), (b'2', 6.0)].into_iter(),
                },
                [1.0; 4],
                sneaking,
            );
            mesh.health_label(
                Vec3::ZERO,
                Vec3::X,
                Vec3::Y,
                HealthLabel::Hearts::<std::iter::Empty<(u8, f32)>>(HeartBar::new(
                    3.0,
                    20.0,
                    0.0,
                    hearts::HeartColor::Normal,
                )),
                [1.0; 4],
                sneaking,
            );
            for (index, batch) in mesh.batches.iter().enumerate() {
                let allowed = index == Layer::DepthOnly as usize || index == Layer::Label as usize;
                assert!(allowed || batch.is_empty(), "layer {index}");
            }
            assert!(!mesh.batches[Layer::DepthOnly as usize].is_empty());
            assert!(!mesh.batches[Layer::Label as usize].is_empty());
        }
    }

    #[test]
    fn heart_coloring_only_tints_filled_normal_icons() {
        let mut mesh = EntityMesh::default();
        let colour = [1.0, 0.0, 0.0, 1.0];
        mesh.health_label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            HealthLabel::Hearts::<std::iter::Empty<(u8, f32)>>(HeartBar::new(
                2.0,
                2.0,
                0.0,
                hearts::HeartColor::Normal,
            )),
            colour,
            false,
        );
        let label = &mesh.batches[Layer::Label as usize];
        assert_eq!(label.vertices.len(), 8);
        assert!(
            label.vertices[..4]
                .iter()
                .all(|v| v.color == [1.0; 4] && v.extra[0] == 1.0)
        );
        assert!(
            label.vertices[4..]
                .iter()
                .all(|v| v.color == colour && v.extra[0] == 2.0)
        );
    }

    /// A practice arena far from 0,0 (eu.minemen.club arenas sit here).
    const FAR_FEET: glam::DVec3 = glam::DVec3::new(898_700.3, 93.0, 898_745.7);
    const NEAR_FEET: glam::DVec3 = glam::DVec3::new(0.3, 93.0, 0.7);

    /// Builds a name tag over a player at `feet` the way the client does:
    /// relative to the render origin of a camera a few blocks away, with the
    /// subtraction done in f64. Returns the text vertices as offsets from the
    /// player's feet.
    fn tag_offsets(feet: glam::DVec3) -> Vec<Vec3> {
        let eye = feet + glam::DVec3::new(2.4, 1.62, -3.1);
        let origin = eye.floor().as_ivec3();
        let mut mesh = EntityMesh::default();
        mesh.set_origin(origin);
        let anchor = (feet + glam::DVec3::Y * 2.3 - origin.as_dvec3()).as_vec3();
        let glyphs = [(b'M', 0.0), (b'a', 6.0), (b'k', 12.0), (b'o', 17.0)];
        mesh.label(anchor, Vec3::X, Vec3::Y, 23.0, glyphs.into_iter(), false);
        let feet = (feet - origin.as_dvec3()).as_vec3();
        mesh.batches[Layer::Label as usize]
            .vertices
            .iter()
            .map(|v| Vec3::from(v.pos) - feet)
            .collect()
    }

    #[test]
    fn far_name_tags_keep_the_glyph_spacing_they_have_at_zero() {
        let near = tag_offsets(NEAR_FEET);
        let far = tag_offsets(FAR_FEET);
        assert_eq!(near.len(), 4 * 4);
        assert_eq!(near.len(), far.len());
        for (a, b) in near.iter().zip(&far) {
            assert!((*a - *b).abs().max_element() < 1e-3, "{a} vs {b}");
        }
        // The same tag in absolute f32 world positions, as before: a glyph
        // pixel (~0.026 blocks) is below the 1/16 block f32 step out there.
        let mut absolute = EntityMesh::default();
        let glyphs = [(b'M', 0.0), (b'a', 6.0), (b'k', 12.0), (b'o', 17.0)];
        let anchor = (FAR_FEET + glam::DVec3::Y * 2.3).as_vec3();
        absolute.label(anchor, Vec3::X, Vec3::Y, 23.0, glyphs.into_iter(), false);
        let feet = FAR_FEET.as_vec3();
        let worst = absolute.batches[Layer::Label as usize]
            .vertices
            .iter()
            .zip(&near)
            .map(|(v, n)| ((Vec3::from(v.pos) - feet) - *n).abs().max_element())
            .fold(0.0, f32::max);
        assert!(worst > 1e-3, "absolute positions lost {worst}");
    }

    #[test]
    fn labels_use_vanilla_layers() {
        let glyphs = [(b'H', 0.0), (b' ', 6.0), (b'i', 10.0)];
        let mut mesh = EntityMesh::default();
        mesh.label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            12.0,
            glyphs.into_iter(),
            false,
        );
        assert_eq!(
            mesh.batches[Layer::SeeThrough as usize].index_count(),
            3 * 6
        );
        assert_eq!(mesh.batches[Layer::Label as usize].index_count(), 2 * 6);
        assert!(mesh.batches[Layer::DepthOnly as usize].is_empty());
        let bg = &mesh.batches[Layer::SeeThrough as usize].vertices[0..4];
        let s = NAME_TAG_SCALE;
        assert!((bg[0].pos[0] + 7.0 * s).abs() < 1e-6);
        assert!((bg[0].pos[1] - s).abs() < 1e-6);
        assert!((bg[2].pos[1] + 8.0 * s).abs() < 1e-6);

        mesh.clear();
        mesh.label(Vec3::ZERO, Vec3::X, Vec3::Y, 12.0, glyphs.into_iter(), true);
        assert!(mesh.batches[Layer::SeeThrough as usize].is_empty());
        assert_eq!(mesh.batches[Layer::DepthOnly as usize].index_count(), 6);
        assert_eq!(mesh.batches[Layer::Label as usize].index_count(), 2 * 6);
        let text = mesh.batches[Layer::Label as usize].vertices[0];
        assert_eq!(text.color, [1.0, 1.0, 1.0, LABEL_FAINT_ALPHA]);
        assert!((text.pos[1] + SNEAK_LABEL_SHIFT * s).abs() < 1e-6);
    }

    fn styled(style: LabelStyle) -> EntityMesh {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0, 1.0, 1.0, 1.0], false)];
        mesh.label_styled(
            Vec3::ZERO,
            (Vec3::X, Vec3::Y),
            8.0,
            (glyphs.into_iter(), std::iter::empty()),
            (false, false),
            style,
        );
        mesh
    }

    #[test]
    fn the_modern_box_pads_one_unit_either_side_of_the_exact_width_and_one_more_below() {
        // Measured on the real 1.21.11 client (`22_tag_light`, `28_tag_riding`): the box ends one
        // unit after the text and is one unit taller than the 1.8.9 one.
        let old = styled(LabelStyle::default());
        let modern = styled(LabelStyle {
            modern_box: true,
            ..LabelStyle::default()
        });
        let s = NAME_TAG_SCALE;
        let old_bg = &old.batches[Layer::SeeThrough as usize].vertices[0..4];
        let new_bg = &modern.batches[Layer::SeeThrough as usize].vertices[0..4];
        // Width 8: 1.8.9 spans -5 to 5, the modern box -5 to 4; the bottom is at 8 and 9.
        assert!((old_bg[0].pos[0] + 5.0 * s).abs() < 1e-6);
        assert!((old_bg[1].pos[0] - 5.0 * s).abs() < 1e-6);
        assert!((new_bg[0].pos[0] + 5.0 * s).abs() < 1e-6);
        assert!((new_bg[1].pos[0] - 4.0 * s).abs() < 1e-6);
        assert!((old_bg[2].pos[1] + 8.0 * s).abs() < 1e-6);
        assert!((new_bg[2].pos[1] + 9.0 * s).abs() < 1e-6);
    }

    #[test]
    fn the_default_label_style_is_vanilla() {
        let plain = styled(LabelStyle::default());
        let mut vanilla = EntityMesh::default();
        vanilla.label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            8.0,
            std::iter::once((b'a', 0.0)),
            false,
        );
        for layer in 0..LAYERS {
            assert_eq!(
                plain.batches[layer].vertices.len(),
                vanilla.batches[layer].vertices.len()
            );
            for (a, b) in plain.batches[layer]
                .vertices
                .iter()
                .zip(&vanilla.batches[layer].vertices)
            {
                assert_eq!(a.pos, b.pos);
                assert_eq!(a.color, b.color);
            }
        }
    }

    #[test]
    fn a_label_without_background_draws_only_text() {
        let mesh = styled(LabelStyle {
            background: false,
            ..LabelStyle::default()
        });
        assert_eq!(mesh.batches[Layer::SeeThrough as usize].index_count(), 6);
        assert_eq!(mesh.batches[Layer::Label as usize].index_count(), 6);
    }

    #[test]
    fn a_label_shadow_is_a_dark_copy_one_unit_down_and_right() {
        let mesh = styled(LabelStyle {
            shadow: true,
            ..LabelStyle::default()
        });
        let solid = &mesh.batches[Layer::Label as usize].vertices;
        assert_eq!(solid.len(), 8);
        assert_eq!(solid[0].color, [0.25, 0.25, 0.25, 1.0]);
        assert_eq!(solid[4].color, [1.0, 1.0, 1.0, 1.0]);
        let s = NAME_TAG_SCALE;
        assert!((solid[0].pos[0] - solid[4].pos[0] - s).abs() < 1e-6);
        assert!((solid[4].pos[1] - solid[0].pos[1] - s).abs() < 1e-6);
    }

    #[test]
    fn a_scaled_label_keeps_its_bottom_edge() {
        let bottom = |scale: f32| {
            let mesh = styled(LabelStyle {
                scale,
                ..LabelStyle::default()
            });
            let background = &mesh.batches[Layer::SeeThrough as usize].vertices[0..4];
            (
                background[2].pos[1],
                background[2].pos[0] - background[0].pos[0],
            )
        };
        let (base, base_width) = bottom(1.0);
        for scale in [0.5, 1.5, 2.0] {
            let (low, width) = bottom(scale);
            assert!((low - base).abs() < 1e-6, "{scale}");
            assert!((width - base_width * scale).abs() < 1e-5, "{scale}");
        }
    }

    #[test]
    fn a_label_scale_is_limited_and_ignores_nan() {
        let wide = styled(LabelStyle {
            scale: 100.0,
            ..LabelStyle::default()
        });
        let capped = styled(LabelStyle {
            scale: LABEL_SCALE_RANGE.1,
            ..LabelStyle::default()
        });
        let nan = styled(LabelStyle {
            scale: f32::NAN,
            ..LabelStyle::default()
        });
        let plain = styled(LabelStyle::default());
        let layer = Layer::SeeThrough as usize;
        assert_eq!(
            wide.batches[layer].vertices[0].pos,
            capped.batches[layer].vertices[0].pos
        );
        assert_eq!(
            nan.batches[layer].vertices[0].pos,
            plain.batches[layer].vertices[0].pos
        );
    }

    #[test]
    fn coloured_labels_tint_both_passes() {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0, 0.0, 0.0, 1.0])];
        mesh.label_colored(Vec3::ZERO, Vec3::X, Vec3::Y, 8.0, glyphs.into_iter(), false);
        let faint = mesh.batches[Layer::SeeThrough as usize]
            .vertices
            .last()
            .unwrap();
        assert_eq!(faint.color, [1.0, 0.0, 0.0, LABEL_FAINT_ALPHA]);
        let solid = mesh.batches[Layer::Label as usize].vertices.last().unwrap();
        assert_eq!(solid.color, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn label_lines_are_flat_quads_in_both_passes() {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0; 4], false)];
        let lines = vec![LabelLine {
            from: 0.0,
            to: 6.0,
            y: 8.0,
            color: [0.0, 1.0, 0.0, 1.0],
        }];
        mesh.label_decorated(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            8.0,
            (glyphs.into_iter(), lines.into_iter()),
            false,
        );
        let s = NAME_TAG_SCALE;
        let solid = &mesh.batches[Layer::Label as usize].vertices;
        assert_eq!(solid.len(), 2 * 4);
        let line = &solid[4..];
        assert!(line.iter().all(|v| v.color == [0.0, 1.0, 0.0, 1.0]));
        assert!((line[0].pos[0] - (-4.0 * s)).abs() < 1e-6);
        assert!((line[1].pos[0] - (2.0 * s)).abs() < 1e-6);
        assert!((line[0].pos[1] + 8.0 * s).abs() < 1e-6);
        assert!((line[2].pos[1] + 9.0 * s).abs() < 1e-6);
        let faint = &mesh.batches[Layer::SeeThrough as usize].vertices;
        let last = faint.last().unwrap();
        assert_eq!(last.color, [0.0, 1.0, 0.0, LABEL_FAINT_ALPHA]);
    }

    #[test]
    fn a_badged_label_draws_the_badge_left_of_the_shifted_name() {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0; 4], false)];
        mesh.label_badged(
            Vec3::ZERO,
            (Vec3::X, Vec3::Y),
            8.0,
            (glyphs.into_iter(), std::iter::empty()),
            false,
            true,
        );
        let s = NAME_TAG_SCALE;
        let half = ((8.0 + BADGE_ADVANCE) / 2.0_f32).trunc();
        let background = &mesh.batches[Layer::SeeThrough as usize].vertices[0..4];
        assert!((background[0].pos[0] + (half + 1.0) * s).abs() < 1e-6);
        assert!((background[1].pos[0] - (half + 1.0) * s).abs() < 1e-6);
        let solid = &mesh.batches[Layer::Label as usize].vertices;
        assert_eq!(solid.len(), (BADGE_RUNS.len() + 1) * 4);
        let first = &solid[0..4];
        assert!((first[0].pos[0] - (-half + BADGE_RUNS[0].x) * s).abs() < 1e-6);
        assert_eq!(first[0].color, BADGE_RUNS[0].color);
        let text = &solid[BADGE_RUNS.len() * 4..];
        assert!((text[0].pos[0] - (-half + BADGE_ADVANCE) * s).abs() < 1e-6);

        mesh.clear();
        mesh.label_badged(
            Vec3::ZERO,
            (Vec3::X, Vec3::Y),
            8.0,
            (
                vec![(b'a', 0.0, [1.0; 4], false)].into_iter(),
                std::iter::empty(),
            ),
            true,
            true,
        );
        let faint = &mesh.batches[Layer::Label as usize].vertices;
        assert_eq!(faint.len(), (BADGE_RUNS.len() + 1) * 4);
        assert_eq!(
            faint[0].color[3],
            BADGE_RUNS[0].color[3] * LABEL_FAINT_ALPHA
        );
    }

    #[test]
    fn italic_label_glyphs_lean_one_pixel_each_way() {
        let mut mesh = EntityMesh::default();
        let glyphs = vec![(b'a', 0.0, [1.0; 4], false), (b'a', 8.0, [1.0; 4], true)];
        mesh.label_decorated(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            16.0,
            (glyphs.into_iter(), std::iter::empty()),
            false,
        );
        let s = NAME_TAG_SCALE;
        let solid = &mesh.batches[Layer::Label as usize].vertices;
        let (upright, italic) = (&solid[0..4], &solid[4..8]);
        assert!((upright[0].pos[0] - upright[3].pos[0]).abs() < 1e-6);
        assert!((italic[0].pos[0] - s).abs() < 1e-6);
        assert!((italic[1].pos[0] - (8.0 + 1.0) * s).abs() < 1e-6);
        assert!((italic[2].pos[0] - (8.0 - 1.0) * s).abs() < 1e-6);
        assert!((italic[3].pos[0] + s).abs() < 1e-6);
    }

    #[test]
    fn the_half_heart_uses_the_gui_icon_sheet() {
        let mut mesh = EntityMesh::default();
        mesh.health_label(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            HealthLabel::Hearts::<std::iter::Empty<(u8, f32)>>(HeartBar::new(
                1.0,
                20.0,
                0.0,
                hearts::HeartColor::Normal,
            )),
            [1.0; 4],
            false,
        );
        let expected = sheet_uv((0, GUI_TOP), 317.0, 0.0);
        let hearts = &mesh.batches[Layer::Label as usize].vertices;
        assert!(hearts.iter().any(|v| v.extra[0] > 0.5 && v.uv == expected));
    }

    #[test]
    fn non_finite_positions_are_dropped() {
        let mut mesh = EntityMesh::default();
        mesh.player(&PlayerInstance {
            position: Vec3::splat(f32::NAN),
            ..player(SkinModel::Classic, true)
        });
        assert!(mesh.is_empty());
    }

    const HAT: &str = r#"{"format_version":"1.12.0","minecraft:geometry":[{"description":{"identifier":"geometry.t","texture_width":32,"texture_height":32},"bones":[{"name":"hat","cubes":[{"origin":[-4,32,-4],"size":[8,2,8],"uv":[0,0]}]}]}]}"#;

    fn hat(over_armour: bool, texture: u16) -> WornModel {
        let model = CosmeticModel::parse(HAT.as_bytes(), Attach::Head, (32, 32)).unwrap();
        WornModel {
            model: std::sync::Arc::new(model),
            texture,
            over_armour,
            replaces_helmet: false,
            phase: 0.0,
        }
    }

    fn top(mesh: &EntityMesh) -> f32 {
        mesh.positions().map(|p| p.y).fold(f32::MIN, f32::max)
    }

    #[test]
    fn the_cosmetic_band_sits_between_the_skin_slots_and_the_hd_cape_band() {
        let mut seen = std::collections::HashSet::new();
        for index in 0..COSMETIC_TEXTURES {
            let (x, y) = cosmetic_origin(index);
            assert!(x + COSMETIC_TEXTURE_SIZE <= SHEET_WIDTH);
            assert!(y + COSMETIC_TEXTURE_SIZE <= HD_CAPE_TOP);
            assert!(seen.insert((x, y)), "{index}");
        }
        for slot in 0..SKIN_SLOTS {
            let (_, y) = slot_origin(slot);
            assert!(y + SKIN_SIZE <= COSMETIC_TOP, "slot {slot}");
        }
    }

    #[test]
    fn a_worn_hat_rides_on_top_of_the_head_and_reads_the_cosmetic_band() {
        let mut bare = EntityMesh::default();
        bare.player(&player(SkinModel::Classic, true));
        let mut mesh = EntityMesh::default();
        mesh.wear(hat(false, 5));
        mesh.player(&player(SkinModel::Classic, true));
        assert_eq!(mesh.quad_count(), bare.quad_count() + 6);
        let rise = top(&mesh) - top(&bare);
        assert!((0.05..0.16).contains(&rise), "{rise}");
        let (_, y) = cosmetic_origin(5);
        assert_eq!(quads_in_rows(&mesh, y, COSMETIC_TEXTURE_SIZE), 6);
    }

    #[test]
    fn a_worn_hat_is_used_once() {
        let mut mesh = EntityMesh::default();
        mesh.wear(hat(false, 0));
        mesh.player(&player(SkinModel::Classic, true));
        let first = mesh.quad_count();
        mesh.player(&player(SkinModel::Classic, true));
        let mut bare = EntityMesh::default();
        bare.player(&player(SkinModel::Classic, true));
        assert_eq!(mesh.quad_count(), first + bare.quad_count());
    }

    #[test]
    fn with_the_setting_off_a_helmet_or_a_ghost_hides_the_hat() {
        let dressed = PlayerInstance {
            armour: suit(1, None),
            ..player(SkinModel::Classic, true)
        };
        let mut plain = EntityMesh::default();
        plain.player(&dressed);
        let mut covered = EntityMesh::default();
        covered.wear(hat(false, 0));
        covered.player(&dressed);
        assert_eq!(covered.quad_count(), plain.quad_count());
        let mut over = EntityMesh::default();
        over.wear(hat(true, 0));
        over.player(&dressed);
        assert_eq!(over.quad_count(), plain.quad_count() + 6);

        let mut ghost = EntityMesh::default();
        ghost.set_ghost(true);
        ghost.wear(hat(false, 0));
        ghost.player(&player(SkinModel::Classic, true));
        let mut faint = EntityMesh::default();
        faint.set_ghost(true);
        faint.player(&player(SkinModel::Classic, true));
        assert_eq!(ghost.quad_count(), faint.quad_count());
    }

    fn helmeted() -> PlayerInstance {
        PlayerInstance {
            armour: suit(1, None),
            ..player(SkinModel::Classic, true)
        }
    }

    fn headless(mut player: PlayerInstance) -> PlayerInstance {
        player.armour[3] = None;
        player
    }

    fn replacing(over_armour: bool) -> WornModel {
        WornModel {
            replaces_helmet: true,
            ..hat(over_armour, 0)
        }
    }

    fn drawn(item: Option<WornModel>, player: &PlayerInstance) -> EntityMesh {
        let mut mesh = EntityMesh::default();
        if let Some(item) = item {
            mesh.wear(item);
        }
        mesh.player(player);
        mesh
    }

    fn same(a: &EntityMesh, b: &EntityMesh) -> bool {
        a.quad_count() == b.quad_count() && a.positions().zip(b.positions()).all(|(a, b)| a == b)
    }

    #[test]
    fn with_the_setting_on_a_hat_replaces_the_helmet_and_keeps_the_rest() {
        let mut leather = PlayerInstance {
            armour: suit(LEATHER_MATERIAL, Some(0x123456)),
            ..player(SkinModel::Classic, true)
        };
        if let Some(helmet) = &mut leather.armour[3] {
            helmet.enchanted = true;
        }
        let sneaking = PlayerInstance {
            pose: PlayerPose {
                sneaking: true,
                head_pitch: 25.0,
                head_yaw: 40.0,
                ..PlayerPose::default()
            },
            ..helmeted()
        };
        for wearer in [helmeted(), leather, sneaking] {
            let with_hat = drawn(Some(replacing(false)), &wearer);
            let bare_head = drawn(Some(replacing(false)), &headless(wearer));
            assert!(same(&with_hat, &bare_head));
            let armour_only = drawn(None, &headless(wearer));
            assert_eq!(with_hat.quad_count(), armour_only.quad_count() + 6);
        }
    }

    #[test]
    fn the_helmet_is_back_when_the_hat_is_hidden() {
        let plain = drawn(None, &helmeted());
        assert!(same(&drawn(Some(hat(false, 0)), &helmeted()), &plain));

        let model = sword();
        let crowned = HeadItem {
            held: HeldItem {
                model: &model,
                enchanted: false,
                uv_shift: [0.0; 2],
                skull_skin: None,
                tints: [[1.0; 4]; 5],
            },
            skull: true,
        };
        let mut blocked = EntityMesh::default();
        blocked.player_dressed(&helmeted(), None, Some(&crowned));
        let mut hidden = EntityMesh::default();
        hidden.wear(replacing(false));
        hidden.player_dressed(&helmeted(), None, Some(&crowned));
        assert!(same(&hidden, &blocked));

        let mut faint = EntityMesh::default();
        faint.set_ghost(true);
        faint.player(&helmeted());
        let mut ghost = EntityMesh::default();
        ghost.set_ghost(true);
        ghost.wear(replacing(false));
        ghost.player(&helmeted());
        assert!(same(&ghost, &faint));

        let mut next = drawn(Some(replacing(false)), &helmeted());
        let first = next.quad_count();
        next.player(&helmeted());
        assert_eq!(next.quad_count() - first, plain.quad_count());
    }

    #[test]
    fn an_over_armour_hat_or_another_cosmetic_keeps_the_helmet() {
        let plain = drawn(None, &helmeted());
        let over = drawn(Some(replacing(true)), &helmeted());
        assert_eq!(over.quad_count(), plain.quad_count() + 6);
        let shoulder = WornModel {
            model: std::sync::Arc::new(
                CosmeticModel::parse(HAT.as_bytes(), Attach::Back, (32, 32)).unwrap(),
            ),
            ..replacing(false)
        };
        let back = drawn(Some(shoulder), &helmeted());
        assert_eq!(back.quad_count(), plain.quad_count() + 6);
    }

    fn halo(phase: f32) -> WornModel {
        let mut model = CosmeticModel::parse(HAT.as_bytes(), Attach::Head, (32, 32)).unwrap();
        model.animate_by_default(Animation::HALO);
        WornModel {
            model: std::sync::Arc::new(model),
            phase,
            replaces_helmet: true,
            ..hat(false, 0)
        }
    }

    #[test]
    fn an_animated_model_moves_glows_and_sparkles_and_loops() {
        let bare = drawn(None, &headless(helmeted()));
        let still = drawn(Some(replacing(false)), &headless(helmeted()));
        let moving = drawn(Some(halo(0.2)), &headless(helmeted()));
        assert!(moving.quad_count() > still.quad_count() + 12);
        assert!(!moving.batches[Layer::Emissive as usize].vertices.is_empty());
        assert!(still.batches[Layer::Emissive as usize].vertices.is_empty());
        assert!(same(
            &drawn(Some(halo(0.0)), &headless(helmeted())),
            &drawn(Some(halo(1.0)), &headless(helmeted()))
        ));
        assert!(!same(
            &drawn(Some(halo(0.2)), &headless(helmeted())),
            &drawn(Some(halo(0.3)), &headless(helmeted()))
        ));
        assert!(bare.batches[Layer::Emissive as usize].vertices.is_empty());
    }

    #[test]
    fn sparks_are_small_bright_cubes() {
        let still = drawn(Some(replacing(false)), &headless(helmeted()));
        assert!(
            still.batches[Layer::Translucent as usize]
                .vertices
                .is_empty()
        );
        for step in 0..48 {
            let moving = drawn(Some(halo(step as f32 / 48.0)), &headless(helmeted()));
            let sparks = &moving.batches[Layer::Translucent as usize].vertices;
            assert!(!sparks.is_empty());
            assert!(sparks.len() <= usize::from(Animation::HALO.sparkles) * 6 * 4);
            for cube in sparks.chunks(6 * 4) {
                let first = Vec3::from(cube[0].pos);
                for vertex in cube {
                    let across = (Vec3::from(vertex.pos) - first).length();
                    assert!(across <= SPARKLE_EDGE * PIXEL * 1.8, "{across}");
                    assert!(vertex.color[..3].iter().all(|c| *c > 0.6));
                    assert!(vertex.color[3] > 0.1 && vertex.color[3] <= 1.0);
                    assert_eq!(vertex.extra[0], 0.0);
                }
            }
        }
    }

    #[test]
    fn a_glowing_model_ignores_the_light_of_the_world() {
        let lit = |lamp: f32| {
            let mut mesh = EntityMesh::default();
            mesh.set_lamp([lamp; 3]);
            let worn = halo(0.1);
            mesh.cosmetic_model(&worn, Mat4::IDENTITY, Mat3::IDENTITY, 0.0);
            mesh.batches[Layer::Model as usize].vertices[0].color
        };
        assert_eq!(lit(1.0), lit(0.1));
        assert!(lit(0.1)[0] > 0.5);
    }

    #[test]
    fn packs_get_a_glowing_model_and_its_sparks_fully_lit() {
        let made = |lamp: Lamp| {
            let mut mesh = EntityMesh::default();
            mesh.clear_for_pack(true);
            mesh.set_lamp(lamp);
            mesh.cosmetic_model(&halo(0.1), Mat4::IDENTITY, Mat3::IDENTITY, 0.0);
            own_pack(&mesh)
        };
        let dark = made(Lamp {
            rgb: [0.1; 3],
            block: 1,
            sky: 0,
        });
        assert!(!dark.is_empty());
        assert!(dark.iter().all(|v| v.light == [255, 255, 0, 0]));
        assert_eq!(dark, made(Lamp::FULL));
    }

    #[test]
    fn a_hidden_animated_model_leaves_nothing_behind() {
        let mut faint = EntityMesh::default();
        faint.set_ghost(true);
        faint.player(&helmeted());
        let mut ghost = EntityMesh::default();
        ghost.set_ghost(true);
        ghost.wear(halo(0.3));
        ghost.player(&helmeted());
        assert!(same(&ghost, &faint));
        assert!(ghost.batches[Layer::Emissive as usize].vertices.is_empty());
        assert!(
            ghost.batches[Layer::Translucent as usize]
                .vertices
                .is_empty()
        );

        let model = sword();
        let crowned = HeadItem {
            held: HeldItem {
                model: &model,
                enchanted: false,
                uv_shift: [0.0; 2],
                skull_skin: None,
                tints: [[1.0; 4]; 5],
            },
            skull: true,
        };
        let mut blocked = EntityMesh::default();
        blocked.player_dressed(&helmeted(), None, Some(&crowned));
        let mut hidden = EntityMesh::default();
        hidden.wear(halo(0.3));
        hidden.player_dressed(&helmeted(), None, Some(&crowned));
        assert!(same(&hidden, &blocked));
        assert!(hidden.batches[Layer::Emissive as usize].vertices.is_empty());
        assert!(
            hidden.batches[Layer::Translucent as usize]
                .vertices
                .is_empty()
        );
    }

    #[test]
    fn stuck_arrows_add_a_fixed_number_of_shafts_per_entity() {
        let body = player(SkinModel::Classic, true);
        let mut none = EntityMesh::default();
        none.stuck_arrows(&body, 0, 7);
        assert_eq!(none.quad_count(), 0);
        let mut a = EntityMesh::default();
        a.stuck_arrows(&body, 6, 7);
        let mut b = EntityMesh::default();
        b.stuck_arrows(&body, 6, 7);
        let mut other = EntityMesh::default();
        other.stuck_arrows(&body, 6, 8);
        assert_eq!(a.quad_count(), 6 * 8);
        assert_eq!(a.quad_count(), b.quad_count());
        let mut more = EntityMesh::default();
        more.stuck_arrows(&body, 200, 7);
        assert_eq!(more.quad_count(), 32 * 8);
        assert_eq!(other.quad_count(), a.quad_count());
    }

    #[test]
    fn a_worn_hat_follows_a_sneaking_head() {
        let sneaking = PlayerInstance {
            pose: PlayerPose {
                sneaking: true,
                ..PlayerPose::default()
            },
            ..player(SkinModel::Classic, true)
        };
        let mut bare = EntityMesh::default();
        bare.player(&sneaking);
        let mut mesh = EntityMesh::default();
        mesh.wear(hat(false, 0));
        mesh.player(&sneaking);
        let rise = top(&mesh) - top(&bare);
        assert!((0.05..0.16).contains(&rise), "{rise}");
    }

    /// A pig, a sheep's dyed wool, a held item and an arrow in the light of `lamp`.
    fn lit_by(lamp: Lamp, hurt: bool) -> EntityMesh {
        use crate::mob_model::{MobInstance, MobKind, MobLook};
        let model = sword();
        let held = HeldItem {
            model: &model,
            enchanted: true,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[0.5, 0.25, 1.0, 1.0]; 5],
        };
        let mut mesh = EntityMesh::default();
        mesh.clear_for_pack(true);
        for kind in [MobKind::Pig, MobKind::Sheep, MobKind::Slime] {
            let look = MobLook {
                color: 14,
                ..MobLook::default()
            };
            let mut mob = MobInstance::new(kind, look, Vec3::ZERO);
            mob.light = lamp;
            mob.hurt = hurt;
            mesh.mob(&mob);
        }
        mesh.item_entity(Vec3::ZERO, 0.3, 0.0, 1, &held, lamp);
        mesh.arrow(Vec3::ZERO, Vec3::X, lamp);
        mesh.set_lamp(lamp);
        let mut body = player(SkinModel::Classic, true);
        body.armour = suit(LEATHER_MATERIAL, Some(0x336699));
        mesh.player_held(&body, Some(&held));
        mesh
    }

    #[test]
    fn packs_get_the_light_of_an_entity_apart_from_its_color() {
        let night = crate::Lighting {
            sun: 0.2,
            ..crate::Lighting::FULL
        };
        let lamp = |block: u8, sky: u8| Lamp {
            rgb: night.light(sky, block),
            block,
            sky,
        };
        let full = own_pack(&lit_by(Lamp::FULL, false));
        assert!(full.iter().all(|v| v.light == [255, 255, 0, 0]));
        assert!(full.iter().any(|v| v.color == [u16::MAX; 4]));
        for (block, sky) in [(0, 0), (4, 0), (14, 3), (0, 15)] {
            let mesh = lit_by(lamp(block, sky), false);
            let made = own_pack(&mesh);
            let bodies = &mesh.batches[..BODY_LAYERS];
            let count: usize = bodies.iter().map(|batch| batch.vertices.len()).sum();
            assert_eq!((made.len(), full.len()), (count, count));
            for (v, bright) in made.iter().zip(&full) {
                // The shader gets these from 0 to 1 and multiplies with 240, which makes 16 for each level.
                let coord = v.light.map(|c| f32::from(c) / 255.0 * 240.0);
                assert!((coord[0] - f32::from(block) * 16.0).abs() < 1e-3);
                assert!((coord[1] - f32::from(sky) * 16.0).abs() < 1e-3);
                assert_eq!(v.normal, bright.normal);
                // The dyes stay, and nothing of the light or the shade of the faces does.
                for (a, b) in v.color.iter().zip(bright.color) {
                    assert!(a.abs_diff(b) <= 1, "{:?} {:?}", v.color, bright.color);
                }
            }
        }
    }

    #[test]
    fn stock_quads_have_no_pack_stream() {
        let mut mesh = EntityMesh::default();
        mesh.quad(
            Layer::Model,
            [Vec3::ZERO; 4],
            [[0.0; 2]; 4],
            [1.0; 4],
            [0.0; 2],
        );
        assert_eq!(mesh.quad_count(), 1);
        assert!(own_pack(&mesh).is_empty());
    }

    #[test]
    fn only_pack_body_layers_record_paints_and_disabling_releases_them() {
        let mut mesh = EntityMesh::default();
        let emit = |mesh: &mut EntityMesh, layer| {
            mesh.quad(layer, [Vec3::ZERO; 4], [[0.0; 2]; 4], [1.0; 4], [0.0; 2]);
        };
        emit(&mut mesh, Layer::Model);
        assert!(mesh.pack.is_none());
        mesh.clear_for_pack(true);
        assert!(mesh.is_empty());
        emit(&mut mesh, Layer::Translucent);
        emit(&mut mesh, Layer::Model);
        emit(&mut mesh, Layer::Label);
        assert_eq!(own_pack(&mesh).len(), 8);
        mesh.clear();
        assert!(own_pack(&mesh).is_empty());
        emit(&mut mesh, Layer::Model);
        assert_eq!(own_pack(&mesh).len(), 4);
        mesh.clear_for_pack(false);
        emit(&mut mesh, Layer::Model);
        assert!(mesh.pack.is_none());
        assert!(own_pack(&mesh).is_empty());
    }

    #[test]
    fn without_a_pack_the_light_stays_in_the_color() {
        let rgb = [0.5, 0.25, 0.125];
        let lamp = Lamp {
            rgb,
            block: 3,
            sky: 2,
        };
        let white = |mesh: &mut EntityMesh| mesh.leash_knot(Vec3::ZERO, lamp);
        let mut mesh = EntityMesh::default();
        white(&mut mesh);
        let quads = mesh.batches[Layer::Model as usize]
            .vertices
            .as_chunks::<4>()
            .0;
        for quad in quads {
            let shade = quad[0].color[0] / rgb[0];
            // A face can take more than full light before its color is cut, as in the real client.
            assert!((0.3..=1.6).contains(&shade), "{shade}");
            assert_eq!(
                quad[0].color,
                [rgb[0] * shade, rgb[1] * shade, rgb[2] * shade, 1.0]
            );
        }
        assert!(mesh.pack.is_none());
        mesh.clear_for_pack(true);
        white(&mut mesh);
        let made = own_pack(&mesh);
        assert!(!made.is_empty());
        assert!(made.iter().all(|v| v.color == [u16::MAX; 4]));
        assert!(made.iter().all(|v| v.light == [51, 34, 0, 0]));
    }

    #[test]
    fn the_hit_flash_is_the_same_for_packs() {
        let (calm, hurt) = (lit_by(Lamp::FULL, false), lit_by(Lamp::FULL, true));
        assert_eq!(own_pack(&calm), own_pack(&hurt));
        let flash = |mesh: &EntityMesh| mesh.batches[0].vertices[0].extra[1];
        assert_eq!((flash(&calm), flash(&hurt) > 0.0), (0.0, true));
    }

    #[test]
    fn a_worn_hat_stays_put_on_the_head_in_every_pose() {
        let on_head = |pose: PlayerPose, position: Vec3, body_yaw: f32| {
            let wearer = PlayerInstance {
                pose,
                position,
                body_yaw,
                ..player(SkinModel::Classic, true)
            };
            let mut bare = EntityMesh::default();
            bare.player(&wearer);
            let bare: Vec<Vec3> = bare.positions().collect();
            let mut mesh = EntityMesh::default();
            mesh.wear(hat(false, 0));
            mesh.player(&wearer);
            let feet = render_feet(position, pose.sneaking);
            let head = root_matrix(feet, body_yaw, pose.sneaking)
                * pose
                    .skeleton(SkinModel::Classic)
                    .joint(PartKind::Head)
                    .matrix();
            let to_head = head.inverse();
            mesh.positions()
                .filter(|corner| !bare.contains(corner))
                .map(|corner| to_head.transform_point3(corner))
                .collect::<Vec<Vec3>>()
        };
        let rest = on_head(PlayerPose::default(), Vec3::ZERO, 0.0);
        assert!(!rest.is_empty());
        for step in 0..300 {
            let t = step as f32;
            let pose = PlayerPose {
                head_yaw: (t * 0.7).sin() * 75.0,
                head_pitch: (t * 0.31).cos() * 90.0,
                limb_swing: t * 0.4,
                limb_amount: (t % 11.0) / 10.0,
                age: t,
                swing: (t % 7.0) / 7.0,
                sneaking: step % 3 == 0,
                sitting: step % 5 == 0,
                ..PlayerPose::default()
            };
            let moved = on_head(pose, Vec3::new(t * 0.1, 3.0, -t * 0.05), t * 17.0);
            assert_eq!(moved.len(), rest.len(), "step {step}");
            for (now, then) in moved.iter().zip(&rest) {
                assert!((*now - *then).length() < 2e-4, "step {step}: {now} {then}");
            }
        }
    }

    #[test]
    fn a_preview_draws_the_model_at_the_given_matrix() {
        let model = CosmeticModel::parse(HAT.as_bytes(), Attach::Head, (32, 32)).unwrap();
        let mut mesh = EntityMesh::default();
        let lift = Vec3::new(1.0, 2.0, 3.0);
        let worn = WornModel {
            model: std::sync::Arc::new(model),
            ..hat(false, 1)
        };
        mesh.cosmetic_model(&worn, Mat4::from_translation(lift), Mat3::IDENTITY, 0.0);
        assert_eq!(mesh.quad_count(), 6);
        let low = mesh.positions().fold(Vec3::splat(f32::MAX), Vec3::min);
        let high = mesh.positions().fold(Vec3::splat(f32::MIN), Vec3::max);
        assert!((low - (lift + Vec3::new(-0.25, -0.625, -0.25))).length() < 1e-4);
        assert!((high - (lift + Vec3::new(0.25, -0.5, 0.25))).length() < 1e-4);
    }

    fn noop_device() -> (wgpu::Device, GatedQueue) {
        noop_device_with(wgpu::Limits::default())
    }

    fn noop_device_with(required_limits: wgpu::Limits) -> (wgpu::Device, GatedQueue) {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions {
                    enable: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_limits,
            ..Default::default()
        }))
        .unwrap();
        (device, GatedQueue::new(queue, Default::default()))
    }

    fn read_back(device: &wgpu::Device, queue: &GatedQueue, from: &wgpu::Buffer) -> Vec<u8> {
        let to = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: from.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(from, 0, &to, 0, from.size());
        queue.raw().submit([encoder.finish()]);
        to.map_async(wgpu::MapMode::Read, .., |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        to.get_mapped_range(..).unwrap().to_vec()
    }

    /// The bytes the draws of each layer would read, in the order they are drawn.
    fn uploaded(device: &wgpu::Device, queue: &GatedQueue, geometry: &Geometry) -> Vec<Vec<u8>> {
        let own = geometry.own.as_ref().map(|own| {
            let bytes = read_back(device, queue, own.buffer());
            (bytes, own.offset() as usize)
        });
        let crowd = geometry
            .crowd
            .as_ref()
            .map(|crowd| (read_back(device, queue, crowd), 0));
        geometry
            .ranges
            .iter()
            .map(|ranges| {
                let mut layer = Vec::new();
                for (i, range) in ranges.iter().enumerate() {
                    if range.count == 0 {
                        continue;
                    }
                    let source = if i == CROWD { &crowd } else { &own };
                    let (bytes, start) = source.as_ref().unwrap();
                    let from = start + range.base_vertex as usize * VERTEX_SIZE;
                    let len = range.count as usize / 6 * 4 * VERTEX_SIZE;
                    layer.extend_from_slice(&bytes[from..from + len]);
                }
                layer
            })
            .collect()
    }

    fn mobs(count: usize, turn: f32) -> Vec<crate::MobDraw<'static>> {
        (0..count)
            .map(|i| {
                let kind = if i % 2 == 0 {
                    crate::MobKind::Sheep
                } else {
                    crate::MobKind::Slime
                };
                let at = Vec3::new(i as f32, 64.0, 0.0);
                let mut mob = crate::MobInstance::new(kind, Default::default(), at);
                mob.body_yaw = turn + i as f32;
                crate::MobDraw::new(mob)
            })
            .collect()
    }

    fn crowd_frame(mesh: &mut EntityMesh, builder: &mut crate::MobCrowd, turn: f32) {
        mesh.clear();
        mesh.player(&player(SkinModel::Classic, true));
        builder.draw(mesh, &mobs(200, turn));
        mesh.player(&player(SkinModel::Slim, true));
    }

    fn expected(mesh: &EntityMesh) -> Vec<Vec<u8>> {
        (0..LAYERS)
            .map(|layer| {
                mesh.runs(layer)
                    .flat_map(|run| bytemuck::cast_slice::<_, u8>(run).to_vec())
                    .collect()
            })
            .collect()
    }

    /// The pack vertices the draws of each body layer read, in drawing order.
    fn uploaded_pack(
        device: &wgpu::Device,
        queue: &GatedQueue,
        geometry: &Geometry,
    ) -> Vec<Vec<PackVertex>> {
        let size = std::mem::size_of::<PackVertex>();
        let own = geometry.pack_own.as_ref().map(|own| {
            let bytes = read_back(device, queue, own.buffer());
            (bytes, own.offset() as usize)
        });
        let crowd = geometry
            .pack_crowd
            .as_ref()
            .map(|crowd| (read_back(device, queue, crowd), 0));
        geometry.ranges[..BODY_LAYERS]
            .iter()
            .map(|ranges| {
                let mut layer = Vec::new();
                for (i, range) in ranges.iter().enumerate() {
                    if range.count == 0 {
                        continue;
                    }
                    let source = if i == CROWD { &crowd } else { &own };
                    let (bytes, start) = source.as_ref().unwrap();
                    let from = start + range.base_vertex as usize * size;
                    let len = range.count as usize / 6 * 4 * size;
                    layer.extend_from_slice(bytemuck::cast_slice(&bytes[from..from + len]));
                }
                layer
            })
            .collect()
    }

    #[test]
    fn a_crowd_built_on_other_threads_gives_packs_the_same_vertices_in_draw_order() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut builder = crate::MobCrowd::with_threads(2);
        let night = Lamp {
            rgb: [0.3, 0.3, 0.4],
            block: 2,
            sky: 9,
        };
        let frame = |mesh: &mut EntityMesh, builder: &mut crate::MobCrowd| {
            mesh.clear_for_pack(true);
            mesh.set_lamp(night);
            mesh.player(&player(SkinModel::Classic, true));
            let mut list = mobs(200, 0.0);
            for (i, mob) in list.iter_mut().enumerate() {
                mob.mob.light = Lamp {
                    block: (i % 16) as u8,
                    ..night
                };
            }
            builder.draw(mesh, &list);
            mesh.player(&player(SkinModel::Slim, true));
        };
        let mut threaded = EntityMesh::default();
        frame(&mut threaded, &mut builder);
        assert!(
            !threaded.parts().is_empty(),
            "the mobs were built on other threads"
        );
        // The same frame on one thread, which is what the pack has to see.
        let mut alone = EntityMesh::default();
        frame(&mut alone, &mut crate::MobCrowd::with_threads(1));
        assert!(alone.parts().is_empty());
        let (one, none) = pack_vertices(&alone);
        assert!(none.is_empty());
        let split = alone.batches[0].vertices.len();
        let want = vec![one[..split].to_vec(), one[split..].to_vec()];
        assert!(want.iter().all(|layer| !layer.is_empty()));
        assert!(want[0].iter().any(|v| v.light[0] == 15 * 17));

        geometry.upload((&device, &queue), &mut arena, &threaded, true);
        arena.flush(&device, &queue);
        assert!(uploaded_pack(&device, &queue, &geometry) == want);
        // And its vertices are where the stock ones are.
        let drawn = uploaded(&device, &queue, &geometry);
        for (layer, pack) in want.iter().enumerate() {
            assert_eq!(drawn[layer].len() / VERTEX_SIZE, pack.len());
        }
        // Without a pack, nothing of this is made or uploaded.
        threaded.clear_for_pack(false);
        builder.draw(&mut threaded, &mobs(200, 0.0));
        assert!(threaded.parts().iter().all(|part| part.pack.is_none()));
        let mut stock = Geometry::default();
        stock.upload((&device, &queue), &mut arena, &threaded, false);
        assert!(stock.pack_own.is_none() && stock.pack_crowd.is_none());
    }

    #[test]
    fn a_crowd_reaches_the_buffers_in_draw_order_while_two_frames_wait_to_be_written() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut builder = crate::MobCrowd::with_threads(2);
        let mut mesh = EntityMesh::default();
        queue.set_deferred(true);
        for round in 0..3 {
            // Two frames are built and encoded before the render thread writes either.
            let waiting = [0.0, 45.0].map(|turn| {
                crowd_frame(&mut mesh, &mut builder, turn + round as f32);
                let want = expected(&mesh);
                geometry.upload((&device, &queue), &mut arena, &mesh, false);
                arena.flush(&device, &queue);
                (
                    want,
                    geometry.clone(),
                    queue.take_deferred(Default::default()),
                )
            });
            // And a third is being built while they wait.
            crowd_frame(&mut mesh, &mut builder, 123.0);
            for (want, geometry, mut writes) in waiting {
                writes.apply(queue.raw());
                assert!(
                    uploaded(&device, &queue, &geometry) == want,
                    "round {round}"
                );
            }
        }
    }

    #[test]
    fn crowd_writes_still_waiting_are_applied_when_a_resize_flushes_the_queue() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut builder = crate::MobCrowd::with_threads(2);
        let mut mesh = EntityMesh::default();
        queue.set_deferred(true);
        crowd_frame(&mut mesh, &mut builder, 0.0);
        geometry.upload((&device, &queue), &mut arena, &mesh, false);
        arena.flush(&device, &queue);
        queue.flush_deferred();
        assert!(uploaded(&device, &queue, &geometry) == expected(&mesh));
    }

    #[test]
    fn a_crowd_larger_than_the_arena_starts_is_drawn_in_its_first_frame() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut mesh = EntityMesh::default();
        crate::MobCrowd::with_threads(2).draw(&mut mesh, &mobs(2000, 0.0));
        assert!(mesh.quad_count() * 4 * VERTEX_SIZE > 8 << 20);
        let quads = geometry.upload((&device, &queue), &mut arena, &mesh, false);
        assert!(quads > 0 && geometry.own.is_none());
        assert!(uploaded(&device, &queue, &geometry) == expected(&mesh));
    }

    #[test]
    fn a_crowd_beyond_the_largest_buffer_is_left_out_without_an_error() {
        let (device, queue) = noop_device_with(wgpu::Limits {
            max_buffer_size: 1 << 20,
            ..Default::default()
        });
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut mesh = EntityMesh::default();
        crate::MobCrowd::with_threads(2).draw(&mut mesh, &mobs(200, 0.0));
        assert!(mesh.quad_count() * 4 * VERTEX_SIZE > 1 << 20);
        assert_eq!(
            geometry.upload((&device, &queue), &mut arena, &mesh, false),
            0
        );
        assert!(geometry.is_empty());
    }

    #[test]
    fn an_empty_frame_after_a_crowd_draws_nothing() {
        let (device, queue) = noop_device();
        let mut arena = FrameArena::new(&device);
        let mut geometry = Geometry::default();
        let mut builder = crate::MobCrowd::with_threads(2);
        let mut mesh = EntityMesh::default();
        crowd_frame(&mut mesh, &mut builder, 0.0);
        geometry.upload((&device, &queue), &mut arena, &mesh, false);
        mesh.clear();
        assert!(mesh.is_empty());
        assert_eq!(
            geometry.upload((&device, &queue), &mut arena, &mesh, false),
            0
        );
        assert!(geometry.is_empty());
        let mut unseen = mobs(100, 0.0);
        unseen.iter_mut().for_each(|mob| mob.body = false);
        builder.draw(&mut mesh, &unseen);
        assert!(mesh.is_empty());
        assert_eq!(
            geometry.upload((&device, &queue), &mut arena, &mesh, false),
            0
        );
        assert!(geometry.is_empty());
    }
}
