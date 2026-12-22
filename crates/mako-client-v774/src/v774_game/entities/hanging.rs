//! Paintings, item frames (plain and glow) and experience orbs.
//!
//! All their textures come from the player's jar at runtime, the first time a
//! hanging entity is in range: the orb sheet, the frame wood and back (side by
//! side in one cell) and the painting back sit in fixed cells; painting
//! pictures go through a small ring of cells, one per variant in view.

use glam::{Mat4, Vec3};
use mako_assets::{Image, decode_png};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::slot::{RegistryHolder, Slot};
use mako_render::v774::hanging::{
    FRAME_TEX_SIZE, FrameModel, ORB_ALPHA, ORB_LIFT, ORB_SIZE, ORB_TEX_SIZE, PAINTING_BACK_SIZE,
    frame_item_matrix, frame_map_matrix, orb_quad, orb_tint, painting_quads,
};
use mako_render::v774::{CELL_SIZE, EntityMeshV774, MobQuad, SHEET_SLOTS};
use mako_world_v774::{Entity, World};
use rustc_hash::FxHashMap;

use super::projectile_end;

pub const PAINTING: &str = "minecraft:painting";
pub const ITEM_FRAME: &str = "minecraft:item_frame";
pub const GLOW_ITEM_FRAME: &str = "minecraft:glow_item_frame";
pub const EXPERIENCE_ORB: &str = "minecraft:experience_orb";

const PAINTING_VARIANTS: &str = "minecraft:painting_variant";
const ORB_PATH: &str = "assets/minecraft/textures/entity/experience_orb.png";
const WOOD_PATH: &str = "assets/minecraft/textures/block/birch_planks.png";
const FRAME_BACK_PATH: &str = "assets/minecraft/textures/block/item_frame.png";
const GLOW_BACK_PATH: &str = "assets/minecraft/textures/block/glow_item_frame.png";
const FRAME_MODEL_PATH: &str = "assets/minecraft/models/block/template_item_frame.json";
/// The frame with a map in it: one flat plate and a border all around.
const FRAME_MAP_MODEL_PATH: &str = "assets/minecraft/models/block/template_item_frame_map.json";
const PAINTING_BACK_PATH: &str = "assets/minecraft/textures/painting/back.png";
/// Metadata indices below this belong to the base entity (air supply, name, ...).
const FIRST_OWN_INDEX: u8 = 8;
/// Painting variants in view at once.
pub const PAINTING_RING_SLOTS: usize = 16;
const MAX_VARIANTS: usize = 256;
/// Experience orbs hover a little above their position.
const ORB_CENTRE: f32 = ORB_LIFT + ORB_SIZE * 0.25;
/// What a painting without a variant shows (the protocol's default).
const DEFAULT_VARIANT: &str = "kebab";

const ORB_CELL: u16 = 0;
const FRAME_CELL: u16 = 1;
const GLOW_CELL: u16 = 2;
const BACK_CELL: u16 = 3;
const RING_CELL: u16 = 4;

/// The first texture cell of the hanging entities, after the armour, projectile and fire cells.
pub fn hanging_start() -> u16 {
    projectile_end()
}

/// How many cells the hanging entities use.
pub const CELLS: u16 = RING_CELL + PAINTING_RING_SLOTS as u16;

/// The kind of hanging or orb entity a registry name is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Painting,
    ItemFrame,
    GlowItemFrame,
    Orb,
}

pub fn kind_of(name: &str) -> Option<Kind> {
    match name {
        PAINTING => Some(Kind::Painting),
        ITEM_FRAME => Some(Kind::ItemFrame),
        GLOW_ITEM_FRAME => Some(Kind::GlowItemFrame),
        EXPERIENCE_ORB => Some(Kind::Orb),
        _ => None,
    }
}

/// The facing of a frame or painting: the Direction metadata when the server
/// sends one, else the spawn packet's data.
pub fn direction_of(entity: &Entity) -> i32 {
    entity
        .metadata
        .values()
        .find_map(|v| match v {
            EntityDataValue::Direction(d) => Some(*d),
            _ => None,
        })
        .unwrap_or(entity.data)
}

/// The first VarInt of the entity's own metadata (a frame's rotation, an
/// orb's value), by index so it does not matter which one the version uses.
fn own_int(entity: &Entity) -> Option<i32> {
    entity
        .metadata
        .iter()
        .filter(|(index, _)| **index >= FIRST_OWN_INDEX)
        .filter_map(|(index, v)| match v {
            EntityDataValue::Int(n) => Some((*index, *n)),
            _ => None,
        })
        .min_by_key(|(index, _)| *index)
        .map(|(_, n)| n)
}

/// The stack inside an item frame.
pub fn frame_stack(entity: &Entity) -> Option<&Slot> {
    entity.metadata.values().find_map(|v| match v {
        EntityDataValue::ItemStack(slot) if !slot.is_empty() => Some(&**slot),
        _ => None,
    })
}

pub fn orb_value(entity: &Entity) -> i32 {
    own_int(entity).unwrap_or(0)
}

/// The rotation of an item frame's stack in eighths of a turn: entity data 10, after the facing
/// (8) and the item (9) (measured with the real client, `1.21.11-entity-state` `frames_items`).
const FRAME_ROTATION_INDEX: u8 = 10;

pub fn frame_rotation(entity: &Entity) -> i32 {
    match entity.metadata.get(&FRAME_ROTATION_INDEX) {
        Some(EntityDataValue::Int(n)) => *n,
        _ => 0,
    }
}

/// The map id of a filled map stack.
pub fn map_id_of(stack: &Slot) -> Option<i32> {
    stack.added.iter().find_map(|component| match component {
        mako_protocol::v774::slot::DataComponent::MapId(id) => Some(*id),
        _ => None,
    })
}

/// The matrix of a map in this frame, from the map's pixel space.
pub fn map_matrix(entity: &Entity, position: Vec3) -> Mat4 {
    frame_map_matrix(position, direction_of(entity), frame_rotation(entity))
}

/// A painting's picture and size in blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub width: i32,
    pub height: i32,
}

fn short(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// Reads a painting's variant from its metadata. A registry reference needs
/// the registry's name for the id; the size then comes from [`Hanging`].
enum Looked {
    Direct(Variant),
    Named(String),
}

fn look_up(world: &World, entity: &Entity) -> Option<Looked> {
    let holder = entity.metadata.values().find_map(|v| match v {
        EntityDataValue::PaintingVariant(holder) => Some(&**holder),
        _ => None,
    });
    match holder {
        Some(RegistryHolder::Direct(data)) => Some(Looked::Direct(Variant {
            name: short(&data.asset_id).to_string(),
            width: data.width,
            height: data.height,
        })),
        Some(RegistryHolder::Registry(id)) => world
            .registries
            .name(PAINTING_VARIANTS, *id)
            .map(|name| Looked::Named(short(name).to_string())),
        None => Some(Looked::Named(DEFAULT_VARIANT.to_string())),
    }
}

fn variant_size(json: &[u8]) -> Option<(i32, i32, Option<String>)> {
    let value: serde_json::Value = serde_json::from_slice(json).ok()?;
    let number = |key: &str| value.get(key)?.as_i64().and_then(|n| i32::try_from(n).ok());
    let asset = value
        .get("asset_id")
        .and_then(|a| a.as_str())
        .map(|a| short(a).to_string());
    Some((number("width")?, number("height")?, asset))
}

fn cell_slot(cell: u16) -> u16 {
    hanging_start() + cell
}

fn side_by_side(left: &Image, right: &Image) -> Image {
    let (w, h) = (16u32, 16u32);
    let mut rgba = vec![0u8; (w * 2 * h * 4) as usize];
    for (half, image) in [left, right].into_iter().enumerate() {
        for y in 0..h.min(image.height) {
            for x in 0..w.min(image.width) {
                let from = ((y * image.width + x) * 4) as usize;
                let to = ((y * w * 2 + half as u32 * w + x) * 4) as usize;
                if let (Some(src), Some(dst)) =
                    (image.rgba.get(from..from + 4), rgba.get_mut(to..to + 4))
                {
                    dst.copy_from_slice(src);
                }
            }
        }
    }
    Image {
        width: w * 2,
        height: h,
        rgba,
    }
}

#[derive(Default)]
pub struct Hanging {
    /// The fixed assets were tried once (found or not).
    loaded: bool,
    model: FrameModel,
    map_model: FrameModel,
    /// Variant name (the short asset id) to its size in blocks, once known.
    sizes: FxHashMap<String, Option<(i32, i32)>>,
    /// Painting picture name to its cell and the image size in texels.
    resident: FxHashMap<String, (u16, [u32; 2])>,
    ring: [Option<(String, u64)>; PAINTING_RING_SLOTS],
    frame: u64,
    uploads: Vec<(u16, Image)>,
    front: Vec<MobQuad>,
    back: Vec<MobQuad>,
}

impl Hanging {
    pub fn clear(&mut self) {
        self.sizes.clear();
        self.resident.clear();
        self.ring = Default::default();
        self.uploads.clear();
        self.loaded = false;
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.uploads.drain(..)
    }

    fn load_fixed(&mut self, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) {
        self.loaded = true;
        let mut image = |path: &str| read(path).and_then(|b| decode_png(&b).ok());
        if let Some(orb) = image(ORB_PATH)
            && orb.width == ORB_TEX_SIZE[0]
            && orb.height == ORB_TEX_SIZE[1]
        {
            self.uploads.push((cell_slot(ORB_CELL), orb));
        }
        let wood = image(WOOD_PATH);
        for (cell, path) in [(FRAME_CELL, FRAME_BACK_PATH), (GLOW_CELL, GLOW_BACK_PATH)] {
            if let (Some(wood), Some(back)) = (&wood, image(path)) {
                self.uploads
                    .push((cell_slot(cell), side_by_side(wood, &back)));
            }
        }
        if let Some(back) = image(PAINTING_BACK_PATH)
            && back.width == PAINTING_BACK_SIZE[0]
            && back.height == PAINTING_BACK_SIZE[1]
        {
            self.uploads.push((cell_slot(BACK_CELL), back));
        }
        if let Some(model) = read(FRAME_MODEL_PATH).and_then(|b| FrameModel::from_json(&b)) {
            self.model = model;
        }
        if let Some(model) = read(FRAME_MAP_MODEL_PATH).and_then(|b| FrameModel::from_json(&b)) {
            self.map_model = model;
        }
    }

    /// Loads what the hanging entities within `range` of `center` need.
    pub fn prepare(
        &mut self,
        world: &World,
        center: [f64; 3],
        range: f64,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        debug_assert!(usize::from(hanging_start() + CELLS) <= usize::from(SHEET_SLOTS));
        self.frame += 1;
        for entity in world.entities.iter() {
            let Some(kind) = world.entity_name(entity.id).and_then(kind_of) else {
                continue;
            };
            let distance: f64 = entity
                .position
                .iter()
                .zip(center)
                .map(|(a, b)| (a - b) * (a - b))
                .sum();
            if distance > range * range {
                continue;
            }
            if !self.loaded {
                self.load_fixed(read);
            }
            if kind == Kind::Painting {
                self.ensure_painting(world, entity, read);
            }
        }
    }

    fn ensure_painting(
        &mut self,
        world: &World,
        entity: &Entity,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let Some(looked) = look_up(world, entity) else {
            return;
        };
        let name = match looked {
            Looked::Direct(variant) => {
                self.sizes
                    .entry(variant.name.clone())
                    .or_insert(Some((variant.width, variant.height)));
                variant.name
            }
            Looked::Named(name) => {
                if !self.sizes.contains_key(&name) {
                    if self.sizes.len() >= MAX_VARIANTS {
                        return;
                    }
                    let size = read(&format!("data/minecraft/painting_variant/{name}.json"))
                        .and_then(|json| variant_size(&json))
                        .map(|(w, h, _)| (w, h));
                    self.sizes.insert(name.clone(), size);
                }
                name
            }
        };
        if let Some(&(slot, _)) = self.resident.get(&name) {
            if let Some((_, used)) = &mut self.ring[usize::from(slot - cell_slot(RING_CELL))] {
                *used = self.frame;
            }
            return;
        }
        let frame = self.frame;
        let Some(index) = (0..PAINTING_RING_SLOTS)
            .filter(|&i| self.ring[i].as_ref().is_none_or(|(_, used)| *used < frame))
            .min_by_key(|&i| self.ring[i].as_ref().map_or(0, |(_, used)| *used))
        else {
            return;
        };
        let path = format!("assets/minecraft/textures/painting/{name}.png");
        let Some(image) = read(&path).and_then(|b| decode_png(&b).ok()) else {
            // Remember the miss so a missing texture is not read every frame.
            self.sizes.insert(name, None);
            return;
        };
        if image.width == 0
            || image.height == 0
            || image.width > CELL_SIZE
            || image.height > CELL_SIZE
        {
            self.sizes.insert(name, None);
            return;
        }
        if let Some((old, _)) = self.ring[index].take() {
            self.resident.remove(&old);
        }
        let slot = cell_slot(RING_CELL) + index as u16;
        self.ring[index] = Some((name.clone(), frame));
        self.resident
            .insert(name, (slot, [image.width, image.height]));
        self.uploads.push((slot, image));
    }

    /// Draws a painting centred at `position` (relative to the render origin).
    pub fn draw_painting(
        &mut self,
        world: &World,
        entity: &Entity,
        position: Vec3,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) {
        let Some(name) = (match look_up(world, entity) {
            Some(Looked::Direct(variant)) => Some(variant.name),
            Some(Looked::Named(name)) => Some(name),
            None => None,
        }) else {
            return;
        };
        let (Some(&(slot, size)), Some(Some((w, h)))) =
            (self.resident.get(&name), self.sizes.get(&name))
        else {
            return;
        };
        painting_quads(
            position,
            direction_of(entity),
            *w as f32,
            *h as f32,
            &mut self.front,
            &mut self.back,
        );
        mesh.push(&self.front, false, slot, size, brightness, false);
        mesh.push(
            &self.back,
            false,
            cell_slot(BACK_CELL),
            PAINTING_BACK_SIZE,
            brightness,
            false,
        );
    }

    /// Draws the frame itself; returns the matrix of its item, if there is one.
    pub fn draw_frame(
        &mut self,
        entity: &Entity,
        glow: bool,
        position: Vec3,
        brightness: f32,
        holds_map: bool,
        mesh: &mut EntityMeshV774,
    ) -> Mat4 {
        let direction = direction_of(entity);
        let model = if holds_map && !self.map_model.is_empty() {
            &self.map_model
        } else {
            &self.model
        };
        model.quads(position, direction, &mut self.front);
        let cell = if glow { GLOW_CELL } else { FRAME_CELL };
        mesh.push(
            &self.front,
            false,
            cell_slot(cell),
            FRAME_TEX_SIZE,
            brightness,
            false,
        );
        frame_item_matrix(position, direction, frame_rotation(entity), 0.5)
    }

    /// Draws an orb as a sprite facing the camera.
    pub fn draw_orb(
        &mut self,
        entity: &Entity,
        position: Vec3,
        age: f32,
        axes: (Vec3, Vec3),
        mesh: &mut EntityMeshV774,
    ) {
        orb_quad(
            position + Vec3::Y * ORB_CENTRE,
            axes.0,
            axes.1,
            orb_value(entity),
            &mut self.front,
        );
        mesh.push_alpha(
            &self.front,
            false,
            cell_slot(ORB_CELL),
            ORB_TEX_SIZE,
            1.0,
            false,
            orb_tint(age),
            ORB_ALPHA,
        );
    }
}

/// The right and up axes of a camera looking along `forward`.
pub fn camera_axes(forward: Vec3) -> (Vec3, Vec3) {
    let seed = if forward.y.abs() > 0.99 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let right = forward.cross(seed).normalize_or(Vec3::X);
    (right, right.cross(forward).normalize_or(Vec3::Y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_map_to_kinds() {
        assert_eq!(kind_of("minecraft:painting"), Some(Kind::Painting));
        assert_eq!(
            kind_of("minecraft:glow_item_frame"),
            Some(Kind::GlowItemFrame)
        );
        assert_eq!(kind_of("minecraft:experience_orb"), Some(Kind::Orb));
        assert_eq!(kind_of("minecraft:item"), None);
    }

    #[test]
    fn camera_axes_are_perpendicular_and_right_handed() {
        let (right, up) = camera_axes(Vec3::Z);
        assert!((right - Vec3::NEG_X).length() < 1e-5, "{right}");
        assert!((up - Vec3::Y).length() < 1e-5);
        let (r, u) = camera_axes(Vec3::NEG_Y);
        assert!(r.is_finite() && u.is_finite() && r.dot(u).abs() < 1e-5);
    }

    #[test]
    fn variant_json_gives_size_and_asset() {
        let json = br#"{"asset_id":"minecraft:pigscene","height":4,"width":4,"title":{}}"#;
        assert_eq!(variant_size(json), Some((4, 4, Some("pigscene".into()))));
        assert_eq!(variant_size(b"{}"), None);
        assert_eq!(variant_size(b"x"), None);
    }

    #[test]
    fn wood_and_back_share_one_cell() {
        let flat = |v: u8| Image {
            width: 16,
            height: 16,
            rgba: vec![v; 16 * 16 * 4],
        };
        let cell = side_by_side(&flat(10), &flat(200));
        assert_eq!((cell.width, cell.height), (32, 16));
        assert_eq!(cell.rgba[0], 10);
        assert_eq!(cell.rgba[(16 * 4) as usize], 200);
        let small = Image {
            width: 2,
            height: 2,
            rgba: vec![9; 16],
        };
        assert_eq!(side_by_side(&small, &small).rgba.len(), 32 * 16 * 4);
    }

    #[test]
    fn the_cells_fit_in_the_sheet() {
        assert!(
            usize::from(hanging_start() + CELLS) <= usize::from(mako_render::v774::SHEET_SLOTS)
        );
    }
}
