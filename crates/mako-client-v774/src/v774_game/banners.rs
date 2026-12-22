//! Banners, standing and on a wall: the base colour from the block, the pattern layers from
//! Block Entity Data.
//!
//! A banner's cloth is built per banner: the jar's `entity/banner/base.png` with the flag
//! tinted by the base dye, then each pattern's texture tinted by its dye and blended on top,
//! like the real client does with its layers. The result is uploaded to one cell of the 1.21.11
//! entity sheet; cells are reused least recently used first. Nothing from the jar is kept
//! beyond the decoded patterns in memory. The shape comes from
//! `mako_render::v774::block_entities::banner_quads`. The flag waves with the game time (`banner_wave`).

use std::hash::{Hash, Hasher};

use glam::Vec3;
use mako_assets::{Image, decode_png};
use mako_protocol::v774::nbt::Nbt;
use mako_render::v774::block_entities::{
    DYE_CLOTH, DYE_NAMES, ShapeQuad, banner_of, banner_quads_waving, banner_wave,
};
use mako_render::v774::{EntityMeshV774, MobQuad, SHEET_SLOTS};
use mako_world_v774::{BlockRegistry, World};
use rustc_hash::{FxHashMap, FxHasher};

use super::entities::hanging_end;

const BASE_PATH: &str = "assets/minecraft/textures/entity/banner/base.png";
const PATTERN_DIR: &str = "assets/minecraft/textures/entity/banner/";
const TEXTURE: u32 = 64;
/// The cloth part of the texture: the flag's faces lie inside it.
const CLOTH: (u32, u32) = (42, 41);
/// The front of the flag in the texture: 20 x 40 pixels from (1, 1).
pub const FLAG_WIDTH: u32 = 20;
pub const FLAG_HEIGHT: u32 = 40;
/// Banners within this many blocks are drawn.
const RANGE: f64 = 64.0;
/// Banner textures in memory at once: base colour and patterns make a texture.
pub const RING_SLOTS: usize = 24;
const MAX_LAYERS: usize = 16;
const MAX_PATTERNS_CACHED: usize = 64;

pub fn banner_start() -> u16 {
    hanging_end()
}

#[derive(Debug, Default)]
pub struct Banners {
    base: Option<Image>,
    patterns: FxHashMap<String, Option<Image>>,
    /// The texture key of each cell and the frame it was last drawn.
    ring: [Option<(u64, u64)>; RING_SLOTS],
    resident: FxHashMap<u64, u16>,
    frame: u64,
    uploads: Vec<(u16, Image)>,
    quads: Vec<MobQuad>,
}

struct Layer<'a> {
    pattern: &'a str,
    dye: usize,
}

impl Banners {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.uploads.drain(..)
    }

    /// Adds the banners near `eye` to `mesh`.
    pub fn fill(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        eye: [f64; 3],
        game_ticks: f64,
        mesh: &mut EntityMeshV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        debug_assert!(usize::from(banner_start()) + RING_SLOTS <= usize::from(SHEET_SLOTS));
        self.frame += 1;
        let origin = mesh.origin();
        for (pos, entry) in world.block_entities_near(eye[0], eye[2], RANGE) {
            let Some(state) = world.block(pos[0], pos[1], pos[2]) else {
                continue;
            };
            let (Some(block), Some(info)) = (registry.block(state), registry.state(state)) else {
                continue;
            };
            let Some((base_dye, wall)) = banner_of(&block.short_name) else {
                continue;
            };
            let dy = f64::from(pos[1]) + 0.5 - eye[1];
            let (dx, dz) = (
                f64::from(pos[0]) + 0.5 - eye[0],
                f64::from(pos[2]) + 0.5 - eye[2],
            );
            if dx * dx + dy * dy + dz * dz > RANGE * RANGE {
                continue;
            }
            let layers = layers_of(entry.data.as_ref());
            let key = texture_key(base_dye, &layers);
            let Some(slot) = self.cell(key, base_dye, &layers, read) else {
                continue;
            };
            let wave = banner_wave(pos, game_ticks);
            let quads = banner_quads_waving(wall, &info.properties, wave);
            let corner = Vec3::new(
                (pos[0] - origin.x) as f32,
                (pos[1] - origin.y) as f32,
                (pos[2] - origin.z) as f32,
            );
            self.quads.clear();
            self.quads.extend(quads.iter().map(|q| mob_quad(q, corner)));
            let sky = world.sky_light(pos[0], pos[1], pos[2]).unwrap_or(15);
            let block_light = world.block_light(pos[0], pos[1], pos[2]).unwrap_or(0);
            let brightness = f32::from(sky.max(block_light)) / 15.0;
            mesh.push(&self.quads, false, slot, [TEXTURE; 2], brightness, false);
        }
    }

    fn cell(
        &mut self,
        key: u64,
        base: usize,
        layers: &[Layer<'_>],
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Option<u16> {
        if let Some(&slot) = self.resident.get(&key) {
            let index = usize::from(slot - banner_start());
            if let Some((_, used)) = &mut self.ring[index] {
                *used = self.frame;
            }
            return Some(slot);
        }
        let frame = self.frame;
        let index = (0..RING_SLOTS)
            .filter(|&i| self.ring[i].is_none_or(|(_, used)| used < frame))
            .min_by_key(|&i| self.ring[i].map_or(0, |(_, used)| used))?;
        let image = self.compose(base, layers, read)?;
        if let Some((old, _)) = self.ring[index] {
            self.resident.remove(&old);
        }
        let slot = banner_start() + index as u16;
        self.ring[index] = Some((key, frame));
        self.resident.insert(key, slot);
        self.uploads.push((slot, image));
        Some(slot)
    }

    /// The 20 x 40 front of a banner flag with `base` dye and `layers` (pattern name, dye) on
    /// top, as the loom screen draws it. A pattern name with anything but lower case letters,
    /// digits and underscores is skipped, so it cannot name another file.
    pub fn flag_image(
        &mut self,
        base: usize,
        layers: &[(&str, usize)],
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Option<Image> {
        let layers: Vec<Layer<'_>> = layers
            .iter()
            .take(MAX_LAYERS)
            .filter(|(name, dye)| {
                *dye < DYE_CLOTH.len()
                    && !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            })
            .map(|&(pattern, dye)| Layer { pattern, dye })
            .collect();
        let full = self.compose(base.min(DYE_CLOTH.len() - 1), &layers, read)?;
        let mut rgba = Vec::with_capacity(FLAG_WIDTH as usize * FLAG_HEIGHT as usize * 4);
        for y in 0..FLAG_HEIGHT {
            let at = (((y + 1) * TEXTURE + 1) * 4) as usize;
            rgba.extend_from_slice(&full.rgba[at..at + (FLAG_WIDTH * 4) as usize]);
        }
        Some(Image {
            width: FLAG_WIDTH,
            height: FLAG_HEIGHT,
            rgba,
        })
    }

    fn compose(
        &mut self,
        base: usize,
        layers: &[Layer<'_>],
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Option<Image> {
        if self.base.is_none() {
            let image = decode_png(&read(BASE_PATH)?).ok()?;
            self.base = (image.width == TEXTURE && image.height == TEXTURE).then_some(image);
        }
        let mut image = self.base.clone()?;
        tint(&mut image, DYE_CLOTH[base]);
        for layer in layers {
            if self.patterns.len() >= MAX_PATTERNS_CACHED
                && !self.patterns.contains_key(layer.pattern)
            {
                self.patterns.clear();
            }
            let pattern = self
                .patterns
                .entry(layer.pattern.to_string())
                .or_insert_with(|| {
                    let path = format!("{PATTERN_DIR}{}.png", layer.pattern);
                    read(&path)
                        .and_then(|bytes| decode_png(&bytes).ok())
                        .filter(|p| p.width == TEXTURE && p.height == TEXTURE)
                });
            if let Some(pattern) = pattern {
                blend(&mut image, pattern, DYE_CLOTH[layer.dye]);
            }
        }
        Some(image)
    }
}

/// The pattern layers of a banner's data: the pattern's short name (letters, digits and
/// underscores only, so it cannot name another file) and the dye.
fn layers_of(data: Option<&Nbt>) -> Vec<Layer<'_>> {
    let Some(Nbt::List(list)) = data.and_then(|d| d.get("patterns")) else {
        return Vec::new();
    };
    list.iter()
        .take(MAX_LAYERS)
        .filter_map(|entry| {
            let pattern = entry.get("pattern")?.as_str()?;
            let pattern = pattern.strip_prefix("minecraft:").unwrap_or(pattern);
            if pattern.is_empty()
                || !pattern
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            {
                return None;
            }
            let color = entry.get("color")?.as_str()?;
            let dye = DYE_NAMES.iter().position(|d| *d == color)?;
            Some(Layer { pattern, dye })
        })
        .collect()
}

fn texture_key(base: usize, layers: &[Layer<'_>]) -> u64 {
    let mut hasher = FxHasher::default();
    base.hash(&mut hasher);
    for layer in layers {
        layer.pattern.hash(&mut hasher);
        layer.dye.hash(&mut hasher);
    }
    hasher.finish()
}

fn in_cloth(x: u32, y: u32) -> bool {
    x < CLOTH.0 && y < CLOTH.1
}

fn channels(color: u32) -> [u32; 3] {
    [(color >> 16) & 0xff, (color >> 8) & 0xff, color & 0xff]
}

/// Multiplies the cloth part of `image` by `color`.
fn tint(image: &mut Image, color: u32) {
    let tint = channels(color);
    for y in 0..CLOTH.1 {
        for x in 0..CLOTH.0 {
            let at = ((y * TEXTURE + x) * 4) as usize;
            for (c, factor) in tint.iter().enumerate() {
                image.rgba[at + c] = (u32::from(image.rgba[at + c]) * factor / 255) as u8;
            }
        }
    }
}

/// Lays `pattern`, multiplied by `color`, over the cloth part of `image` by its alpha.
fn blend(image: &mut Image, pattern: &Image, color: u32) {
    let tint = channels(color);
    for y in 0..TEXTURE {
        for x in 0..TEXTURE {
            if !in_cloth(x, y) {
                continue;
            }
            let at = ((y * TEXTURE + x) * 4) as usize;
            let alpha = u32::from(pattern.rgba[at + 3]);
            if alpha == 0 {
                continue;
            }
            for (c, factor) in tint.iter().enumerate() {
                let top = u32::from(pattern.rgba[at + c]) * factor / 255;
                let below = u32::from(image.rgba[at + c]);
                image.rgba[at + c] = ((top * alpha + below * (255 - alpha)) / 255) as u8;
            }
            let below_alpha = u32::from(image.rgba[at + 3]);
            image.rgba[at + 3] = (alpha + below_alpha * (255 - alpha) / 255).min(255) as u8;
        }
    }
}

/// A shape quad (block pixels, counter-clockwise from outside) as an entity quad (blocks,
/// clockwise from outside) with `corner` the block's position in the mesh's space.
fn mob_quad(quad: &ShapeQuad, corner: Vec3) -> MobQuad {
    let at = |i: usize| corner + Vec3::from_array(quad.corners[i]) / 16.0;
    let uv = |i: usize| quad.uvs[i].map(|v| v / TEXTURE as f32);
    let corners = [at(0), at(3), at(2), at(1)];
    let normal = (corners[3] - corners[0])
        .cross(corners[2] - corners[0])
        .normalize_or_zero();
    MobQuad {
        corners,
        uvs: [uv(0), uv(3), uv(2), uv(1)],
        normal,
        part: "banner",
        overlay: false,
        translucent: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(fill: [u8; 4]) -> Image {
        Image {
            width: TEXTURE,
            height: TEXTURE,
            rgba: fill.repeat((TEXTURE * TEXTURE) as usize),
        }
    }

    #[test]
    fn the_base_dye_tints_the_cloth_and_leaves_the_pole() {
        let mut cloth = image([255, 255, 255, 255]);
        tint(&mut cloth, 0xb02e26);
        assert_eq!(&cloth.rgba[0..3], &[0xb0, 0x2e, 0x26]);
        let pole = ((TEXTURE * 10 + 50) * 4) as usize;
        assert_eq!(&cloth.rgba[pole..pole + 3], &[255, 255, 255]);
    }

    #[test]
    fn a_pattern_covers_by_its_alpha() {
        let mut cloth = image([200, 200, 200, 255]);
        let mut pattern = image([255, 255, 255, 0]);
        pattern.rgba[0..4].copy_from_slice(&[255, 255, 255, 255]);
        pattern.rgba[4..8].copy_from_slice(&[255, 255, 255, 128]);
        blend(&mut cloth, &pattern, 0x3c44aa);
        assert_eq!(&cloth.rgba[0..3], &[0x3c, 0x44, 0xaa]);
        let half = &cloth.rgba[4..7];
        assert!(half[0] > 0x3c && half[0] < 200, "{half:?}");
        assert_eq!(&cloth.rgba[8..11], &[200, 200, 200]);
    }

    #[test]
    fn layers_come_from_the_data_and_bad_names_are_dropped() {
        let layer = |pattern: &str, color: &str| {
            Nbt::Compound(vec![
                ("pattern".into(), Nbt::String(pattern.into())),
                ("color".into(), Nbt::String(color.into())),
            ])
        };
        let data = Nbt::Compound(vec![(
            "patterns".into(),
            Nbt::List(vec![
                layer("minecraft:cross", "blue"),
                layer("minecraft:../../x", "red"),
                layer("minecraft:border", "nonsense"),
                layer("stripe_downright", "red"),
            ]),
        )]);
        let layers = layers_of(Some(&data));
        assert_eq!(layers.len(), 2);
        assert_eq!((layers[0].pattern, layers[0].dye), ("cross", 11));
        assert_eq!((layers[1].pattern, layers[1].dye), ("stripe_downright", 14));
        assert!(layers_of(None).is_empty());
    }

    #[test]
    fn the_flag_front_faces_the_way_the_banner_does() {
        let quads = mako_render::v774::block_entities::banner_quads(
            false,
            &[("rotation".into(), "0".into())],
        );
        let flag = quads
            .iter()
            .filter(|q| q.uvs.iter().all(|uv| uv[0] <= 42.0 && uv[1] <= 41.0))
            .map(|q| mob_quad(q, Vec3::ZERO))
            .find(|q| q.normal.z > 0.99)
            .expect("a south face on the cloth");
        assert!(flag.corners.iter().all(|c| c.z > 0.5));
    }

    #[test]
    fn banner_cells_fit_in_the_sheet() {
        assert!(usize::from(banner_start()) + RING_SLOTS <= usize::from(SHEET_SLOTS));
    }
}
