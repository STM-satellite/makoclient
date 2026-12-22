use std::collections::HashMap;
use std::sync::Arc;

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use serde_json::Value;

use crate::{
    Blockstate, DecodedBlocks, GUI_ICONS_EXTRA_HEIGHT, GUI_ICONS_EXTRA_TOP, Image, Result,
    VersionJar, bake_variants, blockstate_path,
};

pub const ICON: u32 = 16;
const MAX_ICON_SIZE: u32 = 128;
const CELL: u32 = ICON + 2;
const MAX_PARENTS: usize = 16;
const MAX_TEXTURE_LINKS: usize = 8;
const ITEM_MODELS: &str = "assets/minecraft/models/item/";
const ICON_DIRS: [(&str, &str); 2] = [
    ("assets/minecraft/textures/items/", "items/"),
    ("assets/minecraft/textures/blocks/", "blocks/"),
];
const ANIMATED_ICONS: [&str; 2] = ["compass", "clock"];
const MAX_FRAMES: u32 = 128;

pub fn frame_key(stem: &str, frame: usize) -> String {
    format!("items/{stem}#{frame}")
}

const AMBIENT: f32 = 0.4;
const DIFFUSE: f32 = 0.6;
const LIGHTS: [[f32; 3]; 2] = [[0.2, 1.0, -0.7], [-0.2, 1.0, 0.7]];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layer {
    pub icon: [f32; 3],
    pub tint: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuiQuad {
    pub pos: [[f32; 2]; 4],
    pub uv: [[f32; 2]; 4],
    pub shade: f32,
    pub tinted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ItemModel {
    Flat(Vec<Layer>),
    Block(Vec<GuiQuad>),
}

pub const TINT_NONE: u8 = 255;
const THICKNESS: f32 = 1.0 / 16.0;
const SLAB_BACK: f32 = 0.5 - THICKNESS / 2.0;
const SLAB_FRONT: f32 = 0.5 + THICKNESS / 2.0;
const OPAQUE_ALPHA: u8 = 25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeldQuad {
    pub corners: [Vec3; 4],
    pub uv: [[f32; 2]; 4],
    pub normal: Vec3,
    pub tint: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeldModel {
    pub quads: Vec<HeldQuad>,
    pub block: bool,
    pub frame_turned: bool,
    pub third_person: ItemDisplay,
    pub first_person: ItemDisplay,
    /// The `head` display: how the item sits on a head (a helmet slot).
    pub head: ItemDisplay,
}

#[derive(Debug, Clone, Default)]
pub struct ItemModels {
    models: HashMap<String, ItemModel>,
    held: HashMap<String, HeldModel>,
}

impl ItemModels {
    pub(crate) fn insert(&mut self, name: &str, model: ItemModel, held: HeldModel) {
        self.models.insert(name.to_string(), model);
        self.held.insert(name.to_string(), held);
    }

    pub fn get(&self, name: &str) -> Option<&ItemModel> {
        self.models.get(name)
    }

    pub fn held(&self, name: &str) -> Option<&HeldModel> {
        self.held.get(name)
    }

    pub fn len(&self) -> usize {
        self.models.len()
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }
}

struct IconPacker {
    size: u32,
    top: u32,
    cols: u32,
    rows: u32,
    index: u32,
    shelf_x: u32,
    shelf_y: u32,
    shelf_h: u32,
    extra_bottom: u32,
}

impl IconPacker {
    fn new(size: u32, top: u32) -> Self {
        Self {
            size,
            top,
            cols: size / CELL,
            rows: (size - top) / CELL,
            index: 0,
            shelf_x: 0,
            shelf_y: GUI_ICONS_EXTRA_TOP,
            shelf_h: 0,
            extra_bottom: GUI_ICONS_EXTRA_TOP + GUI_ICONS_EXTRA_HEIGHT,
        }
    }

    fn place(&mut self, rgba: &mut [u8], image: &Image) -> Option<[f32; 3]> {
        let target = image.width.min(MAX_ICON_SIZE);
        if target > ICON && rgba.len() >= (self.extra_bottom * self.size * 4) as usize {
            let cell = target + 2;
            if self.shelf_x + cell > self.size {
                self.shelf_y += self.shelf_h;
                self.shelf_x = 0;
                self.shelf_h = 0;
            }
            if self.shelf_y + cell <= self.extra_bottom {
                let (x0, y0) = (self.shelf_x, self.shelf_y);
                self.shelf_x += cell;
                self.shelf_h = self.shelf_h.max(cell);
                blit_padded_sized(rgba, self.size, image, x0, y0, target);
                return Some([(x0 + 1) as f32, (y0 + 1) as f32, target as f32]);
            }
        }
        if self.index >= self.cols * self.rows {
            return None;
        }
        let x0 = (self.index % self.cols) * CELL;
        let y0 = self.top + (self.index / self.cols) * CELL;
        self.index += 1;
        blit_padded(rgba, self.size, image, x0, y0);
        Some([(x0 + 1) as f32, (y0 + 1) as f32, ICON as f32])
    }
}

pub(crate) fn place_icons_with_blocks(
    jar: &mut VersionJar,
    rgba: &mut [u8],
    size: u32,
    top: u32,
    decoded_blocks: Option<&DecodedBlocks>,
) -> Result<HashMap<String, [f32; 3]>> {
    let block_map: FxHashMap<&str, &Image> = decoded_blocks
        .map(|decoded| {
            decoded
                .tiles
                .iter()
                .map(|(stem, img)| (stem.as_str(), img))
                .collect()
        })
        .unwrap_or_default();
    let block_dir = decoded_blocks.map(|d| d.dir);

    let mut sorted: Vec<String> = jar
        .entry_names()
        .iter()
        .filter(|n| {
            ICON_DIRS
                .iter()
                .any(|(dir, _)| icon_key(n, dir, "").is_some())
        })
        .cloned()
        .collect();
    sorted.sort();
    let mut icons = HashMap::new();
    let mut packer = IconPacker::new(size, top);
    let mut pending_raw: Vec<(usize, String, Vec<u8>)> = Vec::new();
    let mut entries: Vec<(String, Option<&Image>)> = Vec::with_capacity(sorted.len());

    for name in &sorted {
        let Some(key) = ICON_DIRS
            .iter()
            .find_map(|(dir, prefix)| icon_key(name, dir, prefix))
        else {
            continue;
        };
        let cached = block_dir
            .and_then(|dir| name.strip_prefix(dir))
            .and_then(|rest| rest.strip_suffix(".png"))
            .and_then(|stem| block_map.get(stem).copied());
        let slot = entries.len();
        if cached.is_some() {
            entries.push((key, cached));
        } else {
            let bytes = jar.read(name)?;
            pending_raw.push((slot, name.clone(), bytes));
            entries.push((key, None));
        }
    }

    let decoded_raw: Vec<(usize, Option<Image>)> = pending_raw
        .into_par_iter()
        .map(|(slot, name, bytes)| {
            let img = match crate::decode_png(&bytes) {
                Ok(image) if image.width > 0 && image.height >= image.width => Some(image),
                Ok(_) => None,
                Err(e) => {
                    log::warn!("skipping icon {name}: {e}");
                    None
                }
            };
            (slot, img)
        })
        .collect();
    let mut decoded_slots: Vec<Option<Image>> = vec![None; entries.len()];
    for (slot, img) in decoded_raw {
        decoded_slots[slot] = img;
    }

    let mut animated_sources: [Option<Image>; ANIMATED_ICONS.len()] = [None, None];
    for (slot, (key, cached)) in entries.iter().enumerate() {
        let img = cached.or(decoded_slots[slot].as_ref());
        let Some(image) = img else {
            continue;
        };
        if image.width == 0 || image.height < image.width {
            continue;
        }
        if let Some(pos) = ANIMATED_ICONS
            .iter()
            .position(|stem| key.strip_prefix("items/") == Some(*stem))
        {
            animated_sources[pos] = Some((*image).clone());
        }
        let Some(placed) = packer.place(rgba, image) else {
            log::warn!("gui atlas full, skipping icon {key}");
            continue;
        };
        icons.insert(key.clone(), placed);
    }

    for (pos, stem) in ANIMATED_ICONS.iter().enumerate() {
        let image = match animated_sources[pos].take() {
            Some(img) => img,
            None => {
                let path = format!("assets/minecraft/textures/items/{stem}.png");
                let Ok(bytes) = jar.read(&path) else { continue };
                let Ok(image) = crate::decode_png(&bytes) else {
                    continue;
                };
                image
            }
        };
        if image.width == 0 || image.rgba.len() != (image.width * image.height * 4) as usize {
            continue;
        }
        let frames = (image.height / image.width).min(MAX_FRAMES) as usize;
        let frame_bytes = (image.width * image.width * 4) as usize;
        for frame in 0..frames {
            let Some(pixels) = image
                .rgba
                .get(frame * frame_bytes..(frame + 1) * frame_bytes)
            else {
                break;
            };
            let slice = Image {
                width: image.width,
                height: image.width,
                rgba: pixels.to_vec(),
            };
            let Some(placed) = packer.place(rgba, &slice) else {
                log::warn!("gui atlas full, skipping {stem} frames");
                break;
            };
            icons.insert(frame_key(stem, frame), placed);
        }
    }
    Ok(icons)
}

fn icon_key(name: &str, dir: &str, prefix: &str) -> Option<String> {
    let stem = name.strip_prefix(dir)?.strip_suffix(".png")?;
    (!stem.is_empty() && !stem.contains('/')).then(|| format!("{prefix}{stem}"))
}

fn blit_padded(dst: &mut [u8], size: u32, src: &Image, x0: u32, y0: u32) {
    blit_padded_sized(dst, size, src, x0, y0, ICON);
}

fn blit_padded_sized(dst: &mut [u8], size: u32, src: &Image, x0: u32, y0: u32, icon_size: u32) {
    let frame = src.width;
    let cell = icon_size + 2;
    for y in 0..cell {
        let sy = (y.saturating_sub(1).min(icon_size - 1) * frame / icon_size) as usize;
        for x in 0..cell {
            let sx = (x.saturating_sub(1).min(icon_size - 1) * frame / icon_size) as usize;
            let s = (sy * src.width as usize + sx) * 4;
            let d = ((y0 + y) as usize * size as usize + (x0 + x) as usize) * 4;
            if let (Some(from), Some(to)) = (src.rgba.get(s..s + 4), dst.get_mut(d..d + 4)) {
                to.copy_from_slice(from);
            }
        }
    }
}

impl VersionJar {
    pub fn item_models(
        &mut self,
        icons: &HashMap<String, [f32; 3]>,
        atlas: &[u8],
        atlas_size: u32,
    ) -> ItemModels {
        let names: Vec<String> = self
            .entry_names()
            .iter()
            .filter_map(|n| n.strip_prefix(ITEM_MODELS)?.strip_suffix(".json"))
            .filter(|n| !n.contains('/'))
            .map(str::to_string)
            .collect();
        let mut models = HashMap::new();
        let mut held = HashMap::new();
        let mut json_cache: FxHashMap<String, Arc<Value>> = FxHashMap::default();
        for name in names {
            match self.bake_item(&name, icons, atlas, atlas_size, &mut json_cache) {
                Ok(Some((model, hand))) => {
                    held.insert(name.clone(), hand);
                    models.insert(name, model);
                }
                Ok(None) => {}
                Err(e) => log::warn!("skipping item model {name}: {e}"),
            }
        }
        ItemModels { models, held }
    }

    fn model_json_cached(
        &mut self,
        path: &str,
        cache: &mut FxHashMap<String, Arc<Value>>,
    ) -> Result<Arc<Value>> {
        if let Some(cached) = cache.get(path) {
            return Ok(Arc::clone(cached));
        }
        let bytes = self.read(&format!("assets/minecraft/models/{path}.json"))?;
        let parsed: Arc<Value> = Arc::new(
            serde_json::from_slice(&bytes)
                .map_err(|e| crate::Error::UnsupportedImage(format!("{path}: {e}")))?,
        );
        cache.insert(path.to_string(), Arc::clone(&parsed));
        Ok(parsed)
    }

    fn bake_item(
        &mut self,
        name: &str,
        icons: &HashMap<String, [f32; 3]>,
        atlas: &[u8],
        atlas_size: u32,
        json_cache: &mut FxHashMap<String, Arc<Value>>,
    ) -> Result<Option<(ItemModel, HeldModel)>> {
        let mut chain = vec![self.model_json_cached(&format!("item/{name}"), json_cache)?];
        let mut generated = false;
        while chain.len() < MAX_PARENTS {
            let Some(parent) = chain
                .last()
                .and_then(|m| m.get("parent"))
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                break;
            };
            match parent.as_str() {
                "builtin/generated" | "builtin/compass" | "builtin/clock" => {
                    generated = true;
                    break;
                }
                "builtin/entity" => return Ok(None),
                path => chain.push(self.model_json_cached(path, json_cache)?),
            }
        }
        let textures = merged_textures(&chain);
        let display = |key: &str| {
            ItemDisplay::from_json(chain.iter().find_map(|m| m.get("display")?.get(key)))
        };
        let (third_person, first_person) = (display("thirdperson"), display("firstperson"));
        if generated {
            let layers: Vec<Layer> = (0..5u8)
                .map_while(|i| {
                    let texture = resolve(&textures, &format!("layer{i}"))?;
                    Some(Layer {
                        icon: *icons.get(texture)?,
                        tint: i,
                    })
                })
                .collect();
            if layers.is_empty() {
                return Ok(None);
            }
            let mut quads = Vec::new();
            for layer in &layers {
                extrude_icon(atlas, atlas_size, layer.icon, layer.tint, &mut quads);
            }
            let held = HeldModel {
                quads,
                block: false,
                frame_turned: false,
                third_person,
                first_person,
                head: display("head"),
            };
            return Ok(Some((ItemModel::Flat(layers), held)));
        }
        let Some(elements) = chain
            .iter()
            .find_map(|m| m.get("elements").and_then(Value::as_array))
        else {
            return Ok(None);
        };
        let transform = display("gui");
        let mut quads = Vec::new();
        let mut held_quads = Vec::new();
        for element in elements {
            bake_element(
                element,
                &textures,
                icons,
                &transform,
                ICON as f32,
                &mut quads,
            );
            bake_held_element(element, &textures, icons, ICON as f32, &mut held_quads);
        }
        quads.sort_by(|a, b| a.1.total_cmp(&b.1));
        let held = HeldModel {
            quads: held_quads,
            block: true,
            frame_turned: false,
            third_person,
            first_person,
            head: display("head"),
        };
        Ok(Some((
            ItemModel::Block(quads.into_iter().map(|(q, _)| q).collect()),
            held,
        )))
    }
}

fn merged_textures(chain: &[Arc<Value>]) -> HashMap<String, String> {
    let mut textures = HashMap::new();
    for model in chain.iter().rev() {
        if let Some(map) = model.get("textures").and_then(Value::as_object) {
            for (key, value) in map {
                if let Some(value) = value.as_str() {
                    textures.insert(key.clone(), value.to_string());
                }
            }
        }
    }
    textures
}

fn resolve<'a>(textures: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    let mut current = textures.get(key.strip_prefix('#').unwrap_or(key))?;
    for _ in 0..MAX_TEXTURE_LINKS {
        match current.strip_prefix('#') {
            Some(next) => current = textures.get(next)?,
            None => return Some(current),
        }
    }
    None
}

pub type Vec3 = [f32; 3];

fn rotate_x(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [v[0], v[1] * c - v[2] * s, v[1] * s + v[2] * c]
}

fn rotate_y(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c]
}

fn rotate_z(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c, v[2]]
}

fn normalize(v: Vec3) -> Vec3 {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        v
    }
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemDisplay {
    pub rotation: Vec3,
    pub translation: Vec3,
    pub scale: Vec3,
}

impl Default for ItemDisplay {
    fn default() -> Self {
        Self::from_json(None)
    }
}

impl ItemDisplay {
    pub fn from_json(value: Option<&Value>) -> Self {
        let triple = |key: &str, default: f32| -> Vec3 {
            let read = |i: usize| {
                value
                    .and_then(|v| v.get(key))
                    .and_then(|v| v.get(i))
                    .and_then(Value::as_f64)
                    .map_or(default, |v| v as f32)
            };
            [read(0), read(1), read(2)]
        };
        let t = triple("translation", 0.0);
        let s = triple("scale", 1.0);
        Self {
            rotation: triple("rotation", 0.0),
            translation: t.map(|v| (v / 16.0).clamp(-1.5, 1.5)),
            scale: s.map(|v| v.clamp(-4.0, 4.0)),
        }
    }

    fn rotate(&self, v: Vec3) -> Vec3 {
        let v = rotate_z(v, self.rotation[2]);
        let v = rotate_x(v, self.rotation[0]);
        rotate_y(v, self.rotation[1])
    }

    fn point(&self, p: Vec3) -> Vec3 {
        let q = [
            (p[0] - 0.5) * 0.5 * self.scale[0],
            (p[1] - 0.5) * 0.5 * self.scale[1],
            (p[2] - 0.5) * 0.5 * self.scale[2],
        ];
        let q = self.rotate(q);
        let q = [
            (q[0] + self.translation[0]) * 20.0,
            (q[1] + self.translation[1]) * 20.0,
            (q[2] + self.translation[2]) * 20.0,
        ];
        let q = rotate_x(rotate_y(q, -135.0), 210.0);
        [q[0] + 8.0, q[1] + 8.0, -q[2]]
    }

    fn normal(&self, n: Vec3) -> Vec3 {
        let n = rotate_x(rotate_y(self.rotate(n), -135.0), 210.0);
        normalize([n[0], n[1], -n[2]])
    }
}

fn light_dirs() -> [Vec3; 2] {
    LIGHTS.map(|l| rotate_y(rotate_x(normalize(l), 165.0), -30.0))
}

fn brightness(normal: Vec3) -> f32 {
    let lit: f32 = light_dirs()
        .iter()
        .map(|l| DIFFUSE * dot(normal, *l).max(0.0))
        .sum();
    (AMBIENT + lit).min(1.0)
}

const FACES: [(&str, Vec3); 6] = [
    ("down", [0.0, -1.0, 0.0]),
    ("up", [0.0, 1.0, 0.0]),
    ("north", [0.0, 0.0, -1.0]),
    ("south", [0.0, 0.0, 1.0]),
    ("west", [-1.0, 0.0, 0.0]),
    ("east", [1.0, 0.0, 0.0]),
];

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn face_point(face: &str, from: Vec3, to: Vec3, s: f32, t: f32) -> Vec3 {
    let [fx, fy, fz] = from;
    let [tx, ty, tz] = to;
    match face {
        "down" => [lerp(fx, tx, s), fy, lerp(tz, fz, t)],
        "up" => [lerp(fx, tx, s), ty, lerp(fz, tz, t)],
        "north" => [lerp(tx, fx, s), lerp(ty, fy, t), fz],
        "south" => [lerp(fx, tx, s), lerp(ty, fy, t), tz],
        "west" => [fx, lerp(ty, fy, t), lerp(fz, tz, s)],
        _ => [tx, lerp(ty, fy, t), lerp(tz, fz, s)],
    }
}

fn default_uv(face: &str, from: Vec3, to: Vec3) -> [f32; 4] {
    let [fx, fy, fz] = from;
    let [tx, ty, tz] = to;
    match face {
        "down" => [fx, 16.0 - tz, tx, 16.0 - fz],
        "up" => [fx, fz, tx, tz],
        "north" => [16.0 - tx, 16.0 - ty, 16.0 - fx, 16.0 - fy],
        "south" => [fx, 16.0 - ty, tx, 16.0 - fy],
        "west" => [fz, 16.0 - ty, tz, 16.0 - fy],
        _ => [16.0 - tz, 16.0 - ty, 16.0 - fz, 16.0 - fy],
    }
}

fn vec3(value: Option<&Value>) -> Option<Vec3> {
    let v = value?.as_array()?;
    let get = |i: usize| v.get(i).and_then(Value::as_f64).map(|x| x as f32);
    Some([get(0)?, get(1)?, get(2)?])
}

fn element_rotation(element: &Value, p: Vec3) -> Vec3 {
    let Some(rotation) = element.get("rotation") else {
        return p;
    };
    let origin = vec3(rotation.get("origin")).unwrap_or([8.0, 8.0, 8.0]);
    let angle = rotation.get("angle").and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let axis = rotation.get("axis").and_then(Value::as_str).unwrap_or("y");
    let rescale = rotation
        .get("rescale")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let mut r = match axis {
        "x" => rotate_x(d, angle),
        "z" => rotate_z(d, angle),
        _ => rotate_y(d, angle),
    };
    if rescale {
        let k = 1.0 / angle.to_radians().cos();
        let keep = match axis {
            "x" => 0,
            "z" => 2,
            _ => 1,
        };
        for (i, v) in r.iter_mut().enumerate() {
            if i != keep {
                *v *= k;
            }
        }
    }
    [r[0] + origin[0], r[1] + origin[1], r[2] + origin[2]]
}

pub(crate) fn bake_element(
    element: &Value,
    textures: &HashMap<String, String>,
    icons: &HashMap<String, [f32; 3]>,
    transform: &ItemDisplay,
    _span: f32,
    out: &mut Vec<(GuiQuad, f32)>,
) {
    let (Some(from), Some(to)) = (vec3(element.get("from")), vec3(element.get("to"))) else {
        return;
    };
    let Some(faces) = element.get("faces").and_then(Value::as_object) else {
        return;
    };
    for (face, normal) in FACES {
        let Some(spec) = faces.get(face) else {
            continue;
        };
        let rotated_normal =
            element_rotation(element, [8.0 + normal[0], 8.0 + normal[1], 8.0 + normal[2]]);
        let pivot = element_rotation(element, [8.0, 8.0, 8.0]);
        let local = normalize([
            rotated_normal[0] - pivot[0],
            rotated_normal[1] - pivot[1],
            rotated_normal[2] - pivot[2],
        ]);
        let n = transform.normal(local);
        if n[2] <= 1e-4 {
            continue;
        }
        let Some(texture) = spec
            .get("texture")
            .and_then(Value::as_str)
            .and_then(|t| resolve(textures, t))
        else {
            continue;
        };
        let Some(icon) = icons.get(texture) else {
            continue;
        };
        let uv = match spec.get("uv").and_then(Value::as_array) {
            Some(uv) if uv.len() == 4 => {
                let get = |i: usize| uv[i].as_f64().map_or(0.0, |v| v as f32);
                [get(0), get(1), get(2), get(3)]
            }
            _ => default_uv(face, from, to),
        };
        let turns = spec.get("rotation").and_then(Value::as_i64).unwrap_or(0) / 90;
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        let mut pos = [[0.0; 2]; 4];
        let mut tex = [[0.0; 2]; 4];
        let mut depth = 0.0;
        for (i, &(s, t)) in corners.iter().enumerate() {
            let p = element_rotation(element, face_point(face, from, to, s, t));
            let q = transform.point([p[0] / 16.0, p[1] / 16.0, p[2] / 16.0]);
            pos[i] = [q[0], q[1]];
            depth += q[2];
            let (su, tv) = match turns.rem_euclid(4) {
                1 => (t, 1.0 - s),
                2 => (1.0 - s, 1.0 - t),
                3 => (1.0 - t, s),
                _ => (s, t),
            };
            let u = lerp(uv[0], uv[2], su).clamp(0.0, 16.0) / 16.0 * icon[2];
            let v = lerp(uv[1], uv[3], tv).clamp(0.0, 16.0) / 16.0 * icon[2];
            tex[i] = [icon[0] + u, icon[1] + v];
        }
        out.push((
            GuiQuad {
                pos,
                uv: tex,
                shade: brightness(n),
                tinted: spec.get("tintindex").is_some(),
            },
            depth / 4.0,
        ));
    }
}

pub(crate) fn bake_held_element(
    element: &Value,
    textures: &HashMap<String, String>,
    icons: &HashMap<String, [f32; 3]>,
    _span: f32,
    out: &mut Vec<HeldQuad>,
) {
    let (Some(from), Some(to)) = (vec3(element.get("from")), vec3(element.get("to"))) else {
        return;
    };
    let Some(faces) = element.get("faces").and_then(Value::as_object) else {
        return;
    };
    for (face, normal) in FACES {
        let Some(spec) = faces.get(face) else {
            continue;
        };
        let Some(icon) = spec
            .get("texture")
            .and_then(Value::as_str)
            .and_then(|t| resolve(textures, t))
            .and_then(|t| icons.get(t))
        else {
            continue;
        };
        let uv = match spec.get("uv").and_then(Value::as_array) {
            Some(uv) if uv.len() == 4 => {
                let get = |i: usize| uv[i].as_f64().map_or(0.0, |v| v as f32);
                [get(0), get(1), get(2), get(3)]
            }
            _ => default_uv(face, from, to),
        };
        let turns = spec.get("rotation").and_then(Value::as_i64).unwrap_or(0) / 90;
        let pivot = element_rotation(element, [8.0, 8.0, 8.0]);
        let pushed = element_rotation(element, [8.0 + normal[0], 8.0 + normal[1], 8.0 + normal[2]]);
        let normal = normalize([
            pushed[0] - pivot[0],
            pushed[1] - pivot[1],
            pushed[2] - pivot[2],
        ]);
        let mut corners = [[0.0; 3]; 4];
        let mut tex = [[0.0; 2]; 4];
        for (i, &(s, t)) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            .iter()
            .enumerate()
        {
            let p = element_rotation(element, face_point(face, from, to, s, t));
            corners[i] = p.map(|v| v / 16.0);
            let (su, tv) = match turns.rem_euclid(4) {
                1 => (t, 1.0 - s),
                2 => (1.0 - s, 1.0 - t),
                3 => (1.0 - t, s),
                _ => (s, t),
            };
            let u = lerp(uv[0], uv[2], su).clamp(0.0, 16.0) / 16.0 * icon[2];
            let v = lerp(uv[1], uv[3], tv).clamp(0.0, 16.0) / 16.0 * icon[2];
            tex[i] = [icon[0] + u, icon[1] + v];
        }
        out.push(HeldQuad {
            corners,
            uv: tex,
            normal,
            tint: if spec.get("tintindex").is_some() {
                0
            } else {
                TINT_NONE
            },
        });
    }
}

fn extrude_icon(atlas: &[u8], size: u32, icon: [f32; 3], tint: u8, out: &mut Vec<HeldQuad>) {
    let (ix, iy) = (icon[0] as u32, icon[1] as u32);
    let span = icon[2].max(1.0);
    let n = span as i32;
    let solid = |px: i32, py: i32| -> bool {
        if !(0..n).contains(&px) || !(0..n).contains(&py) {
            return false;
        }
        let at = (((iy + py as u32) * size + ix + px as u32) * 4 + 3) as usize;
        atlas.get(at).is_some_and(|a| *a > OPAQUE_ALPHA)
    };
    let corner = |x: f32, y: f32, z: f32| -> [f32; 3] { [x, y, z] };
    let (left, top) = (ix as f32, iy as f32);
    out.push(HeldQuad {
        corners: [
            corner(0.0, 1.0, SLAB_FRONT),
            corner(1.0, 1.0, SLAB_FRONT),
            corner(1.0, 0.0, SLAB_FRONT),
            corner(0.0, 0.0, SLAB_FRONT),
        ],
        uv: [
            [left, top],
            [left + span, top],
            [left + span, top + span],
            [left, top + span],
        ],
        normal: [0.0, 0.0, 1.0],
        tint,
    });
    out.push(HeldQuad {
        corners: [
            corner(1.0, 1.0, SLAB_BACK),
            corner(0.0, 1.0, SLAB_BACK),
            corner(0.0, 0.0, SLAB_BACK),
            corner(1.0, 0.0, SLAB_BACK),
        ],
        uv: [
            [left + span, top],
            [left, top],
            [left, top + span],
            [left + span, top + span],
        ],
        normal: [0.0, 0.0, -1.0],
        tint,
    });
    let (b, f) = (SLAB_BACK, SLAB_FRONT);
    for py in 0..n {
        for px in 0..n {
            if !solid(px, py) {
                continue;
            }
            let x0 = px as f32 / span;
            let x1 = (px + 1) as f32 / span;
            let y1 = 1.0 - py as f32 / span;
            let y0 = 1.0 - (py + 1) as f32 / span;
            let center = [left + px as f32 + 0.5, top + py as f32 + 0.5];
            let mut edge = |open: bool, corners: [[f32; 3]; 4], normal: [f32; 3]| {
                if open {
                    out.push(HeldQuad {
                        corners,
                        uv: [center; 4],
                        normal,
                        tint,
                    });
                }
            };
            edge(
                !solid(px - 1, py),
                [
                    corner(x0, y1, b),
                    corner(x0, y1, f),
                    corner(x0, y0, f),
                    corner(x0, y0, b),
                ],
                [-1.0, 0.0, 0.0],
            );
            edge(
                !solid(px + 1, py),
                [
                    corner(x1, y1, f),
                    corner(x1, y1, b),
                    corner(x1, y0, b),
                    corner(x1, y0, f),
                ],
                [1.0, 0.0, 0.0],
            );
            edge(
                !solid(px, py - 1),
                [
                    corner(x0, y1, b),
                    corner(x1, y1, b),
                    corner(x1, y1, f),
                    corner(x0, y1, f),
                ],
                [0.0, 1.0, 0.0],
            );
            edge(
                !solid(px, py + 1),
                [
                    corner(x0, y0, f),
                    corner(x1, y0, f),
                    corner(x1, y0, b),
                    corner(x0, y0, b),
                ],
                [0.0, -1.0, 0.0],
            );
        }
    }
}

const ITEM_DEFINITIONS: &str = "assets/minecraft/items/";
const HELD_COLUMNS: u32 = 6;
/// Edge of the private texture atlas of a held 1.21 item, in pixels.
pub const HELD_ATLAS: u32 = HELD_COLUMNS * CELL;
const MAX_DEFINITION_DEPTH: u8 = 8;

/// A 1.21 item baked for first person: its quads and the small texture atlas
/// they sample (`HELD_ATLAS` pixels square, RGBA).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldSprite {
    pub model: HeldModel,
    /// Set for items the game draws with an entity model (a skull) rather than quads of a model
    /// file: `model` then has no quads and only its displays.
    pub special: Option<SpecialItem>,
    pub atlas: Image,
    /// The model's own first-person left-hand display, when it has one (`firstperson_lefthand`).
    pub first_person_left: Option<ItemDisplay>,
    pub contexts: Box<ContextDisplays>,
}

/// The model's `ground`, `fixed`, `gui` and `thirdperson_lefthand` displays, for item displays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContextDisplays {
    pub ground: ItemDisplay,
    pub fixed: ItemDisplay,
    pub gui: ItemDisplay,
    pub third_person_left: Option<ItemDisplay>,
}

/// An item drawn by a special renderer: what it draws and its display transforms for the contexts
/// the baked [`HeldModel`] does not carry.
#[derive(Debug, Clone, PartialEq)]
pub struct SpecialItem {
    /// The special model's type, `head` or `player_head`, and for `head` its `kind` (`zombie`).
    pub kind: String,
    pub ground: ItemDisplay,
    pub fixed: ItemDisplay,
    pub gui: ItemDisplay,
}

fn without_namespace(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// The model an item definition (`items/<name>.json`) shows by default:
/// plain models, the fallback or first case of selects, conditions and range
/// dispatches, and the first part of composites. Special (entity-drawn)
/// models have none.
fn definition_model(value: &Value, depth: u8) -> Option<&str> {
    if depth > MAX_DEFINITION_DEPTH {
        return None;
    }
    match value.get("model") {
        Some(Value::String(model)) => return Some(model),
        Some(nested @ Value::Object(_)) => {
            if let Some(model) = definition_model(nested, depth + 1) {
                return Some(model);
            }
        }
        _ => {}
    }
    for key in ["fallback", "on_false", "on_true"] {
        if let Some(model) = value
            .get(key)
            .and_then(|nested| definition_model(nested, depth + 1))
        {
            return Some(model);
        }
    }
    ["cases", "entries", "models"].iter().find_map(|key| {
        value
            .get(key)?
            .as_array()?
            .iter()
            .find_map(|entry| definition_model(entry, depth + 1))
    })
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'/'))
        && !name.contains("//")
}

/// Bakes the first-person model of a 1.21 item through `read`, which returns
/// the bytes of a jar file by path. Item textures come from the same jar.
fn bake_held_v774(read: &mut dyn FnMut(&str) -> Option<Vec<u8>>, item: &str) -> Option<HeldSprite> {
    let item = without_namespace(item);
    if !safe_name(item) {
        return None;
    }
    // Shields have no model file; `shield_blocking` is the raised one.
    if matches!(item, "shield" | "shield_blocking") {
        return bake_shield(read, item == "shield_blocking");
    }
    // A trident in the hand is a model of its own, not the flat sprite of the slot.
    if matches!(item, "trident_in_hand" | "trident_throwing") {
        return bake_held_trident(read, item);
    }
    // A spear is a large sprite of its own in the hand and the usual flat one everywhere else,
    // which its definition lists as its fallback.
    if item.ends_with("_spear") || item.ends_with("_spear_in_hand") {
        return bake_model_v774(read, &format!("item/{item}"));
    }
    // The models an item definition picks while its item is in use or loaded.
    if matches!(
        item,
        "bow_pulling_0"
            | "bow_pulling_1"
            | "bow_pulling_2"
            | "crossbow_pulling_0"
            | "crossbow_pulling_1"
            | "crossbow_pulling_2"
            | "crossbow_arrow"
            | "crossbow_firework"
            | "brush_brushing_0"
            | "brush_brushing_1"
            | "brush_brushing_2"
            | "tooting_goat_horn"
    ) {
        return bake_model_v774(read, &format!("item/{item}"));
    }
    let definition: Value =
        serde_json::from_slice(&read(&format!("{ITEM_DEFINITIONS}{item}.json"))?).ok()?;
    if let Some(sprite) = bake_special_head(read, &definition) {
        return Some(sprite);
    }
    let model = without_namespace(definition_model(&definition, 0)?).to_string();
    let mut sprite = bake_model_v774(read, &model)?;
    tint_map_layers(&mut sprite.atlas, &definition);
    Some(sprite)
}

/// A filled map's markings layer is grey in the jar: the item definition gives its map colour.
/// Layer `n` of a flat item sits in atlas cell `n`.
fn tint_map_layers(atlas: &mut Image, definition: &Value) {
    let tints = definition
        .pointer("/model/tints")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    for (layer, tint) in (0..HELD_COLUMNS * HELD_COLUMNS).zip(tints) {
        let kind = tint.get("type").and_then(Value::as_str);
        let Some(colour) = tint.get("default").and_then(Value::as_i64) else {
            continue;
        };
        if kind.map(without_namespace) != Some("map_color") {
            continue;
        }
        let (x0, y0) = (layer % HELD_COLUMNS * CELL, layer / HELD_COLUMNS * CELL);
        let [_, red, green, blue] = (colour as u32).to_be_bytes();
        for y in y0..y0 + CELL {
            for x in x0..x0 + CELL {
                let at = (y * atlas.width + x) as usize * 4;
                let Some(pixel) = atlas.rgba.get_mut(at..at + 3) else {
                    continue;
                };
                for (channel, by) in pixel.iter_mut().zip([red, green, blue]) {
                    *channel = (u32::from(*channel) * u32::from(by) / 255) as u8;
                }
            }
        }
    }
}

/// The held trident: the display transforms of `item/trident_in_hand` or `item/trident_throwing`
/// and the trident's own texture at the corner of the sheet.
fn bake_held_trident(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    model: &str,
) -> Option<HeldSprite> {
    let model: Value = serde_json::from_slice(&read(&format!(
        "assets/minecraft/models/item/{model}.json"
    ))?)
    .ok()?;
    let texture = crate::decode_png(&read("assets/minecraft/textures/entity/trident.png")?).ok()?;
    if texture.width > HELD_ATLAS || texture.height > HELD_ATLAS {
        return None;
    }
    let mut rgba = vec![0u8; (HELD_ATLAS * HELD_ATLAS * 4) as usize];
    let row = texture.width as usize * 4;
    for (y, from) in texture.rgba.chunks_exact(row).enumerate() {
        let at = y * HELD_ATLAS as usize * 4;
        rgba[at..at + row].copy_from_slice(from);
    }
    let display =
        |key: &str| ItemDisplay::from_json(model.get("display").and_then(|table| table.get(key)));
    Some(HeldSprite {
        model: HeldModel {
            quads: Vec::new(),
            block: false,
            frame_turned: false,
            third_person: display("thirdperson_righthand"),
            first_person: display("firstperson_righthand"),
            head: display("head"),
        },
        special: Some(SpecialItem {
            kind: "trident".to_string(),
            ground: display("ground"),
            fixed: display("fixed"),
            gui: display("gui"),
        }),
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba,
        },
        first_person_left: model
            .get("display")
            .and_then(|table| table.get("firstperson_lefthand"))
            .map(|value| ItemDisplay::from_json(Some(value))),
        contexts: Box::new(ContextDisplays {
            ground: display("ground"),
            fixed: display("fixed"),
            gui: display("gui"),
            third_person_left: model
                .get("display")
                .and_then(|table| table.get("thirdperson_lefthand"))
                .map(|value| ItemDisplay::from_json(Some(value))),
        }),
    })
}

/// A skull item (`type: special` with a `head` or `player_head` model): no quads, the display
/// transforms of its `base` model (`item/template_skull`, `item/dragon_head`) and the kind.
fn bake_special_head(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    definition: &Value,
) -> Option<HeldSprite> {
    let node = definition.get("model")?;
    if node.get("type")?.as_str()? != "minecraft:special" {
        return None;
    }
    let drawn = node.get("model")?;
    let kind = match without_namespace(drawn.get("type")?.as_str()?) {
        "player_head" => "player_head".to_string(),
        "head" => format!("head:{}", drawn.get("kind")?.as_str()?),
        _ => return None,
    };
    let mut chain: Vec<Value> = Vec::new();
    let mut next = Some(without_namespace(node.get("base")?.as_str()?).to_string());
    while let Some(path) = next.take() {
        if chain.len() >= MAX_PARENTS || !safe_name(&path) {
            break;
        }
        let model: Value =
            serde_json::from_slice(&read(&format!("assets/minecraft/models/{path}.json"))?).ok()?;
        next = model
            .get("parent")
            .and_then(Value::as_str)
            .map(|p| without_namespace(p).to_string());
        chain.push(model);
    }
    let display = |keys: &[&str]| {
        ItemDisplay::from_json(chain.iter().find_map(|m| {
            let table = m.get("display")?;
            keys.iter().find_map(|key| table.get(key))
        }))
    };
    Some(HeldSprite {
        model: HeldModel {
            quads: Vec::new(),
            block: true,
            frame_turned: false,
            third_person: display(&["thirdperson_righthand", "thirdperson"]),
            first_person: display(&["firstperson_righthand", "firstperson"]),
            head: display(&["head"]),
        },
        special: Some(SpecialItem {
            kind,
            ground: display(&["ground"]),
            fixed: display(&["fixed"]),
            gui: display(&["gui"]),
        }),
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba: vec![0; (HELD_ATLAS * HELD_ATLAS * 4) as usize],
        },
        first_person_left: None,
        contexts: Box::default(),
    })
}

/// A model file (`block/hopper`) baked like a held item: its quads and the atlas of its textures.
fn bake_model_v774(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    model: &str,
) -> Option<HeldSprite> {
    let model = model.to_string();
    if !safe_name(&model) {
        return None;
    }
    let mut model_json = |path: &str| -> Option<Arc<Value>> {
        let bytes = read(&format!("assets/minecraft/models/{path}.json"))?;
        serde_json::from_slice(&bytes).ok().map(Arc::new)
    };
    let mut chain = vec![model_json(&model)?];
    while chain.len() < MAX_PARENTS {
        let Some(parent) = chain
            .last()
            .and_then(|m| m.get("parent"))
            .and_then(Value::as_str)
            .map(|p| without_namespace(p).to_string())
        else {
            break;
        };
        match parent.as_str() {
            "builtin/generated" => break,
            "builtin/entity" => return None,
            path if safe_name(path) => chain.push(model_json(path)?),
            _ => return None,
        }
    }
    let mut textures = merged_textures(&chain);
    for value in textures.values_mut() {
        if !value.starts_with('#') {
            *value = without_namespace(value).to_string();
        }
    }
    let elements = chain
        .iter()
        .find_map(|m| m.get("elements").and_then(Value::as_array));
    let layers: Vec<&str> = (0..5)
        .map_while(|i| resolve(&textures, &format!("layer{i}")))
        .collect();
    let mut wanted: Vec<&str> = Vec::new();
    match elements {
        Some(elements) => {
            for face in elements
                .iter()
                .filter_map(|e| e.get("faces")?.as_object())
                .flat_map(|faces| faces.values())
            {
                if let Some(texture) = face
                    .get("texture")
                    .and_then(Value::as_str)
                    .and_then(|t| resolve(&textures, t))
                    && !wanted.contains(&texture)
                {
                    wanted.push(texture);
                }
            }
        }
        None => {
            for layer in &layers {
                if !wanted.contains(layer) {
                    wanted.push(layer);
                }
            }
        }
    }
    if wanted.is_empty() || wanted.len() > (HELD_COLUMNS * HELD_COLUMNS) as usize {
        return None;
    }
    let mut rgba = vec![0u8; (HELD_ATLAS * HELD_ATLAS * 4) as usize];
    let mut icons = HashMap::new();
    for (index, name) in wanted.iter().enumerate() {
        let Some(image) = read(&format!("assets/minecraft/textures/{name}.png"))
            .and_then(|bytes| crate::decode_png(&bytes).ok())
            .filter(|image| image.width > 0 && image.height >= image.width)
        else {
            continue;
        };
        let x0 = (index as u32 % HELD_COLUMNS) * CELL;
        let y0 = (index as u32 / HELD_COLUMNS) * CELL;
        // The spears' in-hand textures are twice the usual size. Only they keep it: whoever
        // reads an item's icon from the sheet takes 16 by 16.
        let large = elements.is_none() && wanted.len() == 1 && model.ends_with("_spear_in_hand");
        let span = if large {
            image.width.clamp(ICON, 2 * ICON)
        } else {
            ICON
        };
        blit_padded_sized(&mut rgba, HELD_ATLAS, &image, x0, y0, span);
        icons.insert(
            (*name).to_string(),
            [(x0 + 1) as f32, (y0 + 1) as f32, span as f32],
        );
    }
    let mut quads = Vec::new();
    match elements {
        Some(elements) => {
            for element in elements {
                bake_held_element(element, &textures, &icons, ICON as f32, &mut quads);
            }
        }
        None => {
            for (index, layer) in layers.iter().enumerate() {
                if let Some(icon) = icons.get(*layer) {
                    extrude_icon(&rgba, HELD_ATLAS, *icon, index as u8, &mut quads);
                }
            }
        }
    }
    if quads.is_empty() {
        return None;
    }
    let display = |keys: [&str; 2]| {
        ItemDisplay::from_json(chain.iter().find_map(|m| {
            let table = m.get("display")?;
            keys.iter().find_map(|key| table.get(key))
        }))
    };
    let contexts = Box::new(ContextDisplays {
        ground: display(["ground", "ground"]),
        fixed: display(["fixed", "fixed"]),
        gui: display(["gui", "gui"]),
        third_person_left: chain
            .iter()
            .find_map(|m| m.get("display")?.get("thirdperson_lefthand"))
            .map(|value| ItemDisplay::from_json(Some(value))),
    });
    Some(HeldSprite {
        contexts,
        model: HeldModel {
            quads,
            block: elements.is_some(),
            frame_turned: false,
            third_person: display(["thirdperson_righthand", "thirdperson"]),
            first_person: display(["firstperson_righthand", "firstperson"]),
            head: display(["head", "head"]),
        },
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba,
        },
        special: None,
        first_person_left: chain
            .iter()
            .find_map(|m| m.get("display")?.get("firstperson_lefthand"))
            .map(|value| ItemDisplay::from_json(Some(value))),
    })
}

/// A block state (`blockstates/<name>.json`, its variants or parts picked by `properties`) baked
/// like a held item, with the turns the block state gives its models.
fn bake_state_v774(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    block: &str,
    properties: &[(&str, &str)],
) -> Option<HeldSprite> {
    let block = without_namespace(block);
    if !safe_name(block) {
        return None;
    }
    let state = Blockstate::parse(&read(&blockstate_path(block))?)?;
    let baked = bake_variants(read, &state.resolve(properties))?;
    let tint = default_block_tint(block, properties);
    let mut wanted: Vec<(&str, bool)> = Vec::new();
    for quad in &baked.quads {
        let key = (quad.texture.as_str(), quad.tint_index >= 0);
        if !wanted.contains(&key) {
            wanted.push(key);
        }
    }
    if wanted.is_empty() || wanted.len() > (HELD_COLUMNS * HELD_COLUMNS) as usize {
        return None;
    }
    let mut rgba = vec![0u8; (HELD_ATLAS * HELD_ATLAS * 4) as usize];
    let mut icons = Vec::with_capacity(wanted.len());
    for (index, &(name, tinted)) in wanted.iter().enumerate() {
        let image = safe_name(name)
            .then(|| read(&format!("assets/minecraft/textures/block/{name}.png")))
            .flatten()
            .and_then(|bytes| crate::decode_png(&bytes).ok())
            .filter(|image| image.width > 0 && image.height >= image.width);
        let Some(mut image) = image else {
            icons.push(None);
            continue;
        };
        if let Some(colour) = tint.filter(|_| tinted) {
            for texel in image.rgba.as_chunks_mut::<4>().0 {
                for (channel, factor) in texel.iter_mut().zip(colour) {
                    *channel = (u16::from(*channel) * u16::from(factor) / 255) as u8;
                }
            }
        }
        let x0 = (index as u32 % HELD_COLUMNS) * CELL;
        let y0 = (index as u32 / HELD_COLUMNS) * CELL;
        blit_padded(&mut rgba, HELD_ATLAS, &image, x0, y0);
        icons.push(Some([(x0 + 1) as f32, (y0 + 1) as f32]));
    }
    let quads: Vec<HeldQuad> = baked
        .quads
        .iter()
        .filter_map(|quad| {
            let key = (quad.texture.as_str(), quad.tint_index >= 0);
            let icon = (*icons.get(wanted.iter().position(|w| *w == key)?)?)?;
            let d = quad.normal.normal();
            // The held quads go round the other way from the block baker's.
            let order = [0, 3, 2, 1];
            Some(HeldQuad {
                corners: order.map(|i| quad.positions[i].map(|v| v / 16.0)),
                uv: order.map(|i| {
                    let [u, v] = quad.uvs[i].map(|c| c.clamp(0.0, 16.0) / 16.0 * ICON as f32);
                    [icon[0] + u, icon[1] + v]
                }),
                normal: d,
                tint: TINT_NONE,
            })
        })
        .collect();
    if quads.is_empty() {
        return None;
    }
    Some(HeldSprite {
        model: HeldModel {
            quads,
            block: true,
            frame_turned: false,
            third_person: ItemDisplay::default(),
            first_person: ItemDisplay::default(),
            head: ItemDisplay::default(),
        },
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba,
        },
        special: None,
        first_person_left: None,
        contexts: Box::default(),
    })
}

/// The colour a tinted face has away from any biome, the colours of the block's inventory icon
/// (Minecraft Wiki, "Block colors").
fn default_block_tint(block: &str, properties: &[(&str, &str)]) -> Option<[u8; 3]> {
    Some(match block {
        "grass_block" | "short_grass" | "tall_grass" | "fern" | "large_fern" | "potted_fern"
        | "sugar_cane" | "bush" => [0x7c, 0xbd, 0x6b],
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves" | "vine"
        | "mangrove_leaves" => [0x48, 0xb5, 0x18],
        "birch_leaves" => [0x80, 0xa7, 0x55],
        "spruce_leaves" => [0x61, 0x99, 0x61],
        "lily_pad" => [0x20, 0x80, 0x30],
        "redstone_wire" => {
            let power = properties
                .iter()
                .find(|(key, _)| *key == "power")
                .and_then(|(_, value)| value.parse::<u8>().ok())
                .unwrap_or(0)
                .min(15);
            let f = f32::from(power) / 15.0;
            let red = f * 0.6 + if power > 0 { 0.4 } else { 0.3 };
            let green = (f * f * 0.7 - 0.5).clamp(0.0, 1.0);
            let blue = (f * f * 0.6 - 0.7).clamp(0.0, 1.0);
            [red, green, blue].map(|c| (c * 255.0).round() as u8)
        }
        _ => return None,
    })
}

/// The shield is drawn by its own renderer, not from a model file: a plate and a handle with the
/// texture's layout (the plate's front and back faces side by side, the handle's net after them).
/// Only the base shield texture is used, without banner patterns.
fn bake_shield(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    blocking: bool,
) -> Option<HeldSprite> {
    let texture = crate::decode_png(&read(
        "assets/minecraft/textures/entity/shield_base_nopattern.png",
    )?)
    .ok()?;
    if texture.width != 64 || texture.height != 64 {
        return None;
    }
    let mut rgba = vec![0u8; (HELD_ATLAS * HELD_ATLAS * 4) as usize];
    for y in 0..64usize {
        let from = y * 64 * 4;
        let to = y * HELD_ATLAS as usize * 4;
        rgba[to..to + 64 * 4].copy_from_slice(&texture.rgba[from..from + 64 * 4]);
    }
    let model: Value = serde_json::from_slice(&read(&format!(
        "{ITEM_MODELS}{}.json",
        if blocking {
            "shield_blocking"
        } else {
            "shield"
        }
    ))?)
    .ok()?;
    let display = |key: &str| model.get("display").and_then(|d| d.get(key));
    // Boxes of the entity model in its own pixel units (x right, y down, z toward the viewer):
    // origin, size and the texture corner they unfold from.
    let boxes: [([f32; 3], [f32; 3], [f32; 2]); 2] = [
        ([-6.0, -11.0, -2.0], [12.0, 22.0, 1.0], [0.0, 0.0]),
        ([-1.0, -3.0, -1.0], [2.0, 6.0, 6.0], [26.0, 0.0]),
    ];
    let mut quads = Vec::new();
    for (origin, size, uv) in boxes {
        push_box(origin, size, uv, &mut quads);
    }
    Some(HeldSprite {
        model: HeldModel {
            quads,
            block: true,
            frame_turned: false,
            third_person: ItemDisplay::from_json(display("thirdperson_righthand")),
            first_person: ItemDisplay::from_json(display("firstperson_righthand")),
            head: ItemDisplay::default(),
        },
        atlas: Image {
            width: HELD_ATLAS,
            height: HELD_ATLAS,
            rgba,
        },
        special: None,
        first_person_left: display("firstperson_lefthand").map(|v| ItemDisplay::from_json(Some(v))),
        contexts: Box::new(ContextDisplays {
            ground: ItemDisplay::from_json(display("ground")),
            fixed: ItemDisplay::from_json(display("fixed")),
            gui: ItemDisplay::from_json(display("gui")),
            third_person_left: display("thirdperson_lefthand")
                .map(|v| ItemDisplay::from_json(Some(v))),
        }),
    })
}

/// The six faces of an entity-model box as held quads. The renderer turns the model over
/// (scale 1, -1, -1) and a pixel is 1/16, so a point (x, y, z) lands at (x, -y, -z) / 16.
fn push_box(origin: Vec3, size: Vec3, uv: [f32; 2], out: &mut Vec<HeldQuad>) {
    let (x0, y0, z0) = (origin[0], origin[1], origin[2]);
    let (x1, y1, z1) = (x0 + size[0], y0 + size[1], z0 + size[2]);
    let [u, v] = uv;
    let (w, h, d) = (size[0], size[1], size[2]);
    let p = |x: f32, y: f32, z: f32| [x, y, z];
    let faces: [([Vec3; 4], [f32; 4], Vec3); 6] = [
        (
            [p(x0, y0, z0), p(x1, y0, z0), p(x1, y1, z0), p(x0, y1, z0)],
            [u + d, v + d, u + d + w, v + d + h],
            [0.0, 0.0, -1.0],
        ),
        (
            [p(x1, y0, z1), p(x0, y0, z1), p(x0, y1, z1), p(x1, y1, z1)],
            [u + 2.0 * d + w, v + d, u + 2.0 * d + 2.0 * w, v + d + h],
            [0.0, 0.0, 1.0],
        ),
        (
            [p(x0, y0, z1), p(x0, y0, z0), p(x0, y1, z0), p(x0, y1, z1)],
            [u, v + d, u + d, v + d + h],
            [-1.0, 0.0, 0.0],
        ),
        (
            [p(x1, y0, z0), p(x1, y0, z1), p(x1, y1, z1), p(x1, y1, z0)],
            [u + d + w, v + d, u + 2.0 * d + w, v + d + h],
            [1.0, 0.0, 0.0],
        ),
        (
            [p(x0, y0, z1), p(x1, y0, z1), p(x1, y0, z0), p(x0, y0, z0)],
            [u + d, v, u + d + w, v + d],
            [0.0, -1.0, 0.0],
        ),
        (
            [p(x0, y1, z0), p(x1, y1, z0), p(x1, y1, z1), p(x0, y1, z1)],
            [u + d + w, v, u + d + 2.0 * w, v + d],
            [0.0, 1.0, 0.0],
        ),
    ];
    for (corners, [u0, v0, u1, v1], normal) in faces {
        out.push(HeldQuad {
            corners: corners.map(|c| [c[0] / 16.0, -c[1] / 16.0, -c[2] / 16.0]),
            uv: [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            normal: [normal[0], -normal[1], -normal[2]],
            tint: TINT_NONE,
        });
    }
}

impl VersionJar {
    /// The first-person model of a 1.21 item (`minecraft:apple` or `apple`),
    /// or `None` for items drawn by special renderers and unknown items.
    pub fn held_state_v774(
        &mut self,
        block: &str,
        properties: &[(&str, &str)],
    ) -> Option<HeldSprite> {
        bake_state_v774(&mut |path| self.read(path).ok(), block, properties)
    }

    pub fn held_item_v774(&mut self, item: &str) -> Option<HeldSprite> {
        bake_held_v774(&mut |path| self.read(path).ok(), item)
    }

    /// A model file of the jar (`block/hopper`) baked the same way, for blocks an entity carries.
    pub fn held_model_v774(&mut self, model: &str) -> Option<HeldSprite> {
        bake_model_v774(&mut |path| self.read(path).ok(), without_namespace(model))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_state_takes_its_variant_and_turns_it() {
        let files = [
            (
                "assets/minecraft/blockstates/oak_slab.json",
                r#"{"variants":{"type=bottom":{"model":"block/slab"},"type=top":{"model":"block/slab","x":180}}}"#,
            ),
            (
                "assets/minecraft/models/block/slab.json",
                r##"{"textures":{"all":"block/oak_planks"},"elements":[{"from":[0,0,0],"to":[16,8,16],"faces":{"up":{"texture":"#all"}}}]}"##,
            ),
        ];
        let png = crate::encode_png(&Image {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        })
        .unwrap();
        let mut read = |path: &str| {
            if path == "assets/minecraft/textures/block/oak_planks.png" {
                return Some(png.clone());
            }
            files
                .iter()
                .find(|(name, _)| *name == path)
                .map(|(_, json)| json.as_bytes().to_vec())
        };
        let face = |sprite: HeldSprite| {
            let quad = &sprite.model.quads[0];
            (quad.corners[0][1], quad.normal[1])
        };
        let bottom = bake_state_v774(&mut read, "oak_slab", &[("type", "bottom")]).unwrap();
        let top = bake_state_v774(&mut read, "oak_slab", &[("type", "top")]).unwrap();
        assert_eq!(face(bottom), (0.5, 1.0));
        assert_eq!(face(top), (0.5, -1.0));
    }

    #[test]
    fn redstone_dust_is_tinted_by_its_power() {
        let off = default_block_tint("redstone_wire", &[("power", "0")]);
        let full = default_block_tint("redstone_wire", &[("power", "15")]);
        assert_eq!(off, Some([77, 0, 0]));
        assert_eq!(full, Some([255, 51, 0]));
        assert_eq!(default_block_tint("stone", &[]), None);
    }

    fn sub(a: Vec3, b: Vec3) -> Vec3 {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn cross(a: Vec3, b: Vec3) -> Vec3 {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn sprite(solid: &[(u32, u32)]) -> Vec<u8> {
        let size = 32u32;
        let mut rgba = vec![0u8; (size * size * 4) as usize];
        for &(x, y) in solid {
            let at = (((8 + y) * size + 4 + x) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&[200, 100, 50, 255]);
        }
        rgba
    }

    #[test]
    fn a_single_pixel_extrudes_to_a_slab_with_four_edges() {
        let rgba = sprite(&[(3, 5)]);
        let mut quads = Vec::new();
        extrude_icon(&rgba, 32, [4.0, 8.0, 16.0], 2, &mut quads);
        assert_eq!(quads.len(), 2 + 4);
        assert!(quads.iter().all(|q| q.tint == 2));
        for q in &quads {
            let [tl, tr, _, bl] = q.corners;
            let inward = cross(sub(tr, tl), sub(bl, tl));
            let dot = inward[0] * q.normal[0] + inward[1] * q.normal[1] + inward[2] * q.normal[2];
            assert!(dot < 0.0, "{q:?}");
            for c in q.corners {
                assert!(
                    (0.0..=1.0).contains(&c[0]) && (0.0..=1.0).contains(&c[1]),
                    "{c:?}"
                );
                assert!((SLAB_BACK - 1e-6..=SLAB_FRONT + 1e-6).contains(&c[2]));
            }
        }
        let edge = quads.last().unwrap();
        assert_eq!(edge.uv, [[4.0 + 3.5, 8.0 + 5.5]; 4]);
    }

    #[test]
    fn shared_edges_between_neighbouring_pixels_are_skipped() {
        let mut quads = Vec::new();
        extrude_icon(
            &sprite(&[(1, 1), (2, 1)]),
            32,
            [4.0, 8.0, 16.0],
            0,
            &mut quads,
        );
        assert_eq!(quads.len(), 2 + 6);
        let mut empty = Vec::new();
        extrude_icon(&sprite(&[]), 32, [4.0, 8.0, 16.0], 0, &mut empty);
        assert_eq!(empty.len(), 2);
        let mut outside = Vec::new();
        extrude_icon(&[], 32, [4.0, 8.0, 16.0], 0, &mut outside);
        assert_eq!(outside.len(), 2);
    }

    #[test]
    fn pixels_on_the_icon_border_get_edges_facing_out() {
        let mut quads = Vec::new();
        extrude_icon(&sprite(&[(0, 0)]), 32, [4.0, 8.0, 16.0], 0, &mut quads);
        assert_eq!(quads.len(), 2 + 4);
        assert!(
            quads
                .iter()
                .any(|q| q.normal == [-1.0, 0.0, 0.0] && q.corners[0][0] == 0.0)
        );
    }

    #[test]
    fn held_cubes_keep_all_six_faces_inside_the_unit_block() {
        let (textures, icons) = cube_textures();
        let mut quads = Vec::new();
        bake_held_element(&cube(), &textures, &icons, ICON as f32, &mut quads);
        assert_eq!(quads.len(), 6);
        for q in &quads {
            assert_eq!(q.tint, TINT_NONE);
            let [tl, tr, _, bl] = q.corners;
            let inward = cross(sub(tr, tl), sub(bl, tl));
            let dot = inward[0] * q.normal[0] + inward[1] * q.normal[1] + inward[2] * q.normal[2];
            assert!(dot < 0.0, "{q:?}");
            for c in q.corners {
                assert!(c.iter().all(|v| (0.0..=1.0).contains(v)), "{c:?}");
            }
            for uv in q.uv {
                assert!((100.0..=116.0).contains(&uv[0]) && (200.0..=216.0).contains(&uv[1]));
            }
        }
        let top = quads.iter().find(|q| q.normal == [0.0, 1.0, 0.0]).unwrap();
        assert!(top.corners.iter().all(|c| c[1] == 1.0));
    }

    #[test]
    fn display_defaults_are_the_identity() {
        let d = ItemDisplay::default();
        assert_eq!(d.rotation, [0.0; 3]);
        assert_eq!(d.translation, [0.0; 3]);
        assert_eq!(d.scale, [1.0; 3]);
        let v = serde_json::json!({
            "rotation": [0, 90, -35], "translation": [0, 1.25, -3.5], "scale": [0.85, 0.85, 0.85]
        });
        let parsed = ItemDisplay::from_json(Some(&v));
        assert_eq!(parsed.rotation, [0.0, 90.0, -35.0]);
        assert!((parsed.translation[2] + 3.5 / 16.0).abs() < 1e-6);
        assert_eq!(parsed.scale, [0.85; 3]);
    }

    fn cube_textures() -> (HashMap<String, String>, HashMap<String, [f32; 3]>) {
        let mut textures = HashMap::new();
        textures.insert("all".to_string(), "blocks/stone".to_string());
        let mut icons = HashMap::new();
        icons.insert("blocks/stone".to_string(), [100.0, 200.0, 16.0]);
        (textures, icons)
    }

    fn cube() -> Value {
        let face = serde_json::json!({ "texture": "#all" });
        serde_json::json!({
            "from": [0, 0, 0],
            "to": [16, 16, 16],
            "faces": {
                "down": face, "up": face, "north": face,
                "south": face, "west": face, "east": face
            }
        })
    }

    #[test]
    fn a_cube_shows_three_faces_inside_the_slot() {
        let (textures, icons) = cube_textures();
        let mut quads = Vec::new();
        bake_element(
            &cube(),
            &textures,
            &icons,
            &ItemDisplay::from_json(None),
            ICON as f32,
            &mut quads,
        );
        assert_eq!(quads.len(), 3);
        let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
        for (q, _) in &quads {
            for p in q.pos {
                for i in 0..2 {
                    min[i] = min[i].min(p[i]);
                    max[i] = max[i].max(p[i]);
                }
            }
            for uv in q.uv {
                assert!((100.0..=116.0).contains(&uv[0]) && (200.0..=216.0).contains(&uv[1]));
            }
        }
        let width = max[0] - min[0];
        let height = max[1] - min[1];
        assert!((width - 14.142).abs() < 0.01, "{width}");
        assert!((height - 15.731).abs() < 0.01, "{height}");
        assert!((min[0] + max[0] - 16.0).abs() < 0.01);
        let top = quads
            .iter()
            .map(|(q, _)| q)
            .max_by(|a, b| a.shade.total_cmp(&b.shade))
            .unwrap();
        assert_eq!(top.shade, 1.0);
        let mut shades: Vec<f32> = quads.iter().map(|(q, _)| q.shade).collect();
        shades.sort_by(f32::total_cmp);
        assert!(shades[0] < shades[1] && shades[1] < shades[2]);
    }

    #[test]
    fn display_rotation_turns_the_model() {
        let (textures, icons) = cube_textures();
        let mut slab = cube();
        slab["to"] = serde_json::json!([16, 16, 8]);
        let mut plain = Vec::new();
        bake_element(
            &slab,
            &textures,
            &icons,
            &ItemDisplay::from_json(None),
            ICON as f32,
            &mut plain,
        );
        let turned = serde_json::json!({ "rotation": [0, 90, 0] });
        let mut quads = Vec::new();
        bake_element(
            &slab,
            &textures,
            &icons,
            &ItemDisplay::from_json(Some(&turned)),
            ICON as f32,
            &mut quads,
        );
        assert_eq!(quads.len(), 3);
        let brightest = |q: &[(GuiQuad, f32)]| {
            q.iter()
                .max_by(|a, b| a.0.shade.total_cmp(&b.0.shade))
                .map(|(q, _)| q.pos.iter().map(|p| p[0]).sum::<f32>() / 4.0)
                .unwrap_or(0.0)
        };
        let side = |q: &[(GuiQuad, f32)]| {
            q.iter()
                .min_by(|a, b| a.0.shade.total_cmp(&b.0.shade))
                .map(|(q, _)| q.pos.iter().map(|p| p[0]).sum::<f32>() / 4.0)
                .unwrap_or(0.0)
        };
        assert!((brightest(&plain) - brightest(&quads)).abs() < 0.01);
        assert!((side(&plain) - side(&quads)).abs() > 1.0);
    }

    #[test]
    fn texture_links_resolve_and_loops_stop() {
        let mut textures = HashMap::new();
        textures.insert("side".to_string(), "#all".to_string());
        textures.insert("all".to_string(), "blocks/dirt".to_string());
        textures.insert("a".to_string(), "#b".to_string());
        textures.insert("b".to_string(), "#a".to_string());
        assert_eq!(resolve(&textures, "#side"), Some("blocks/dirt"));
        assert_eq!(resolve(&textures, "side"), Some("blocks/dirt"));
        assert_eq!(resolve(&textures, "#a"), None);
        assert_eq!(resolve(&textures, "#missing"), None);
    }

    #[test]
    fn padded_blit_repeats_edges() {
        let mut src = Image {
            width: 16,
            height: 32,
            rgba: vec![0; 16 * 32 * 4],
        };
        src.rgba[0..4].copy_from_slice(&[9, 8, 7, 6]);
        let size = 64;
        let mut dst = vec![0u8; (size * size * 4) as usize];
        blit_padded(&mut dst, size, &src, 0, 0);
        let px = |x: u32, y: u32| {
            let i = ((y * size + x) * 4) as usize;
            [dst[i], dst[i + 1], dst[i + 2], dst[i + 3]]
        };
        assert_eq!(px(0, 0), [9, 8, 7, 6]);
        assert_eq!(px(1, 1), [9, 8, 7, 6]);
        assert_eq!(px(2, 2), [0, 0, 0, 0]);
    }

    fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(rgba)
            .unwrap();
        out
    }

    fn files(entries: &[(&str, &str)]) -> HashMap<String, Vec<u8>> {
        let mut map: HashMap<String, Vec<u8>> = entries
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.as_bytes().to_vec()))
            .collect();
        map.insert(
            "assets/minecraft/textures/item/stick.png".into(),
            png(16, 16, &[255; 16 * 16 * 4]),
        );
        map.insert(
            "assets/minecraft/textures/block/stone.png".into(),
            png(16, 16, &[128; 16 * 16 * 4]),
        );
        map
    }

    fn bake(map: &HashMap<String, Vec<u8>>, item: &str) -> Option<HeldSprite> {
        bake_held_v774(&mut |path| map.get(path).cloned(), item)
    }

    #[test]
    fn definitions_resolve_plain_fallback_and_first_case_models() {
        let parse = |text: &str| serde_json::from_str::<Value>(text).unwrap();
        let plain = parse(r#"{"model":{"type":"minecraft:model","model":"minecraft:item/stick"}}"#);
        assert_eq!(definition_model(&plain, 0), Some("minecraft:item/stick"));
        let select = parse(
            r#"{"model":{"type":"minecraft:select","cases":[{"when":"a","model":{"type":"minecraft:model","model":"item/a"}}],"fallback":{"type":"minecraft:model","model":"item/b"}}}"#,
        );
        assert_eq!(definition_model(&select, 0), Some("item/b"));
        let cases = parse(
            r#"{"model":{"type":"minecraft:select","cases":[{"when":"a","model":{"type":"minecraft:model","model":"item/a"}}]}}"#,
        );
        assert_eq!(definition_model(&cases, 0), Some("item/a"));
        let special = parse(r#"{"model":{"type":"minecraft:special","base":"item/chest"}}"#);
        assert_eq!(definition_model(&special, 0), None);
    }

    #[test]
    fn a_dropped_or_carried_maps_markings_take_the_map_colour() {
        let mut map = files(&[
            (
                "assets/minecraft/items/filled_map.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:item/filled_map","tints":[{"type":"minecraft:constant","value":-1},{"type":"minecraft:map_color","default":4603950}]}}"#,
            ),
            (
                "assets/minecraft/models/item/filled_map.json",
                r#"{"parent":"builtin/generated","textures":{"layer0":"item/filled_map","layer1":"item/filled_map_markings"}}"#,
            ),
        ]);
        let white = png(16, 16, &[255; 16 * 16 * 4]);
        for name in ["filled_map", "filled_map_markings"] {
            map.insert(
                format!("assets/minecraft/textures/item/{name}.png"),
                white.clone(),
            );
        }
        let sprite = bake(&map, "filled_map").expect("a map bakes");
        let pixel = |cell: u32| {
            let at = ((sprite.atlas.width + cell * CELL + 1) * 4) as usize;
            sprite.atlas.rgba[at..at + 4].to_vec()
        };
        assert_eq!(pixel(0), [255; 4]);
        assert_eq!(pixel(1), [0x46, 0x40, 0x2e, 255]);
    }

    #[test]
    fn a_skull_item_has_no_quads_but_its_kind_and_displays() {
        let map = files(&[
            (
                "assets/minecraft/items/dragon_head.json",
                r#"{"model":{"type":"minecraft:special","base":"minecraft:item/dragon_head","model":{"type":"minecraft:head","kind":"dragon"}}}"#,
            ),
            (
                "assets/minecraft/items/player_head.json",
                r#"{"model":{"type":"minecraft:special","base":"minecraft:item/template_skull","model":{"type":"minecraft:player_head"}}}"#,
            ),
            (
                "assets/minecraft/models/item/dragon_head.json",
                r#"{"parent":"item/template_skull","display":{"gui":{"translation":[-2,2,0],"rotation":[30,45,0],"scale":[0.6,0.6,0.6]}}}"#,
            ),
            (
                "assets/minecraft/models/item/template_skull.json",
                r#"{"display":{"gui":{"rotation":[30,45,0],"translation":[0,3,0],"scale":[1,1,1]},"ground":{"rotation":[0,0,0],"translation":[0,3,0],"scale":[0.5,0.5,0.5]},"fixed":{"rotation":[0,180,0],"translation":[0,4,0],"scale":[1,1,1]},"thirdperson_righthand":{"rotation":[45,45,0],"translation":[0,3,0],"scale":[0.5,0.5,0.5]}}}"#,
            ),
        ]);
        let player = bake(&map, "minecraft:player_head").expect("a player head bakes");
        assert!(player.model.quads.is_empty());
        let special = player.special.expect("special");
        assert_eq!(special.kind, "player_head");
        assert_eq!(special.ground.scale, [0.5; 3]);
        assert!((special.ground.translation[1] - 3.0 / 16.0).abs() < 1e-6);
        assert_eq!(special.fixed.rotation, [0.0, 180.0, 0.0]);
        assert_eq!(player.model.third_person.rotation, [45.0, 45.0, 0.0]);
        // The dragon head's own model replaces the gui display and keeps the rest.
        let dragon = bake(&map, "dragon_head").unwrap().special.unwrap();
        assert_eq!(dragon.kind, "head:dragon");
        assert_eq!(dragon.gui.scale, [0.6; 3]);
        assert_eq!(dragon.ground.scale, [0.5; 3]);
    }

    #[test]
    fn a_generated_item_extrudes_its_texture() {
        let map = files(&[
            (
                "assets/minecraft/items/stick.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:item/stick"}}"#,
            ),
            (
                "assets/minecraft/models/item/stick.json",
                r##"{"parent":"minecraft:item/generated","textures":{"layer0":"minecraft:item/stick"}}"##,
            ),
            (
                "assets/minecraft/models/item/generated.json",
                r#"{"parent":"builtin/generated","display":{"firstperson_righthand":{"rotation":[0,-90,25],"translation":[1.13,3.2,1.13],"scale":[0.68,0.68,0.68]}}}"#,
            ),
        ]);
        let sprite = bake(&map, "minecraft:stick").expect("stick");
        assert!(!sprite.model.block);
        assert_eq!(sprite.model.quads.len(), 2 + 4 * 16);
        assert_eq!(sprite.model.first_person.rotation, [0.0, -90.0, 25.0]);
        assert_eq!(sprite.model.first_person.scale, [0.68; 3]);
        assert_eq!(sprite.atlas.width, HELD_ATLAS);
        assert_eq!(
            sprite.atlas.rgba.len(),
            (HELD_ATLAS * HELD_ATLAS * 4) as usize
        );
    }

    #[test]
    fn a_block_item_bakes_every_face_of_its_elements() {
        let map = files(&[
            (
                "assets/minecraft/items/stone.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:block/stone"}}"#,
            ),
            (
                "assets/minecraft/models/block/stone.json",
                r##"{"parent":"minecraft:block/cube_all","textures":{"all":"minecraft:block/stone"}}"##,
            ),
            (
                "assets/minecraft/models/block/cube_all.json",
                r##"{"parent":"minecraft:block/cube","textures":{"particle":"#all","down":"#all","up":"#all","north":"#all","east":"#all","south":"#all","west":"#all"}}"##,
            ),
            (
                "assets/minecraft/models/block/cube.json",
                r##"{"parent":"minecraft:block/block","elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"down":{"texture":"#down"},"up":{"texture":"#up"},"north":{"texture":"#north"},"south":{"texture":"#south"},"west":{"texture":"#west"},"east":{"texture":"#east"}}}]}"##,
            ),
            (
                "assets/minecraft/models/block/block.json",
                r#"{"display":{"firstperson_righthand":{"rotation":[0,45,0],"scale":[0.4,0.4,0.4]}}}"#,
            ),
        ]);
        let sprite = bake(&map, "stone").expect("stone");
        assert!(sprite.model.block);
        assert_eq!(sprite.model.quads.len(), 6);
        assert_eq!(sprite.model.first_person.scale, [0.4; 3]);
    }

    #[test]
    fn special_unknown_and_unsafe_items_have_no_model() {
        let map = files(&[
            (
                "assets/minecraft/items/chest.json",
                r#"{"model":{"type":"minecraft:special","base":"minecraft:item/chest"}}"#,
            ),
            (
                "assets/minecraft/items/shield.json",
                r#"{"model":{"type":"minecraft:model","model":"minecraft:item/shield"}}"#,
            ),
            (
                "assets/minecraft/models/item/shield.json",
                r#"{"parent":"builtin/entity"}"#,
            ),
        ]);
        assert_eq!(bake(&map, "chest"), None);
        assert_eq!(bake(&map, "shield"), None);
        assert_eq!(bake(&map, "missing"), None);
        assert_eq!(bake(&map, "../chest"), None);
        assert_eq!(bake(&map, ""), None);
    }

    #[test]
    fn high_res_icons_pack_into_extra_band_without_downscaling() {
        let width = 1024;
        let height = GUI_ICONS_EXTRA_TOP + GUI_ICONS_EXTRA_HEIGHT;
        let mut atlas = vec![0u8; (width * height * 4) as usize];
        let mut packer = IconPacker::new(width, 768);

        let small = Image {
            width: 16,
            height: 16,
            rgba: vec![255; 16 * 16 * 4],
        };
        let large = Image {
            width: 32,
            height: 32,
            rgba: vec![255; 32 * 32 * 4],
        };

        let p_small = packer.place(&mut atlas, &small).unwrap();
        let p_large = packer.place(&mut atlas, &large).unwrap();

        assert_eq!(p_small, [1.0, 769.0, 16.0]);
        assert_eq!(p_large, [1.0, (GUI_ICONS_EXTRA_TOP + 1) as f32, 32.0]);
    }
}
