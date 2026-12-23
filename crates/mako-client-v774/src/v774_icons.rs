//! Item icons for the 1.21.11 HUD, built at runtime from the player's own jar.
//!
//! An item resolves through `items/<name>.json` to a model. Flat models
//! (`item/generated`) composite their `layerN` textures, block models with a
//! full cube draw an isometric cube, and anything else falls back to its
//! `particle` texture. Icons are 64x64 and live in the UI icon atlas.

use std::collections::HashMap;

use mako_assets::{Image, decode_png};
use mako_render::ui::{ICON_SIZE, ICON_SLOTS};
use mako_render::v774::block_entities::{
    DOWN, DRAGON_TEXTURE, EAST, NORTH, SOUTH, ShapeQuad, UP, skull_of, worn_dragon_quads,
    worn_skull_quads,
};
use serde_json::Value;

const SIZE: usize = ICON_SIZE as usize;
const MAX_PARENTS: usize = 16;
const WHITE: u32 = 0xff_ffff;
const DEFAULT_GRASS: u32 = 0x7c_bd6b;
const DEFAULT_FOLIAGE: u32 = 0x59_ae30;
type Reader = Box<dyn FnMut(&str) -> Option<Vec<u8>> + Send>;

struct Canvas {
    rgba: Vec<u8>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            rgba: vec![0; SIZE * SIZE * 4],
        }
    }

    fn over(&mut self, x: usize, y: usize, src: [u8; 4]) {
        let at = (y * SIZE + x) * 4;
        let alpha = f32::from(src[3]) / 255.0;
        let dst_alpha = f32::from(self.rgba[at + 3]) / 255.0;
        let out = alpha + dst_alpha * (1.0 - alpha);
        if out <= 0.0 {
            return;
        }
        for (offset, value) in src.iter().take(3).enumerate() {
            let below = f32::from(self.rgba[at + offset]) * dst_alpha * (1.0 - alpha);
            let blended = f32::from(*value) * alpha + below;
            self.rgba[at + offset] = (blended / out).round() as u8;
        }
        self.rgba[at + 3] = (out * 255.0).round() as u8;
    }

    fn into_image(self) -> Image {
        Image {
            width: ICON_SIZE,
            height: ICON_SIZE,
            rgba: self.rgba,
        }
    }
}

fn asset_path(id: &str, folder: &str, extension: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("assets/{namespace}/{folder}/{path}.{extension}")
}

fn read_json(read: &mut Reader, path: &str) -> Option<Value> {
    serde_json::from_slice(&read(path)?).ok()
}

fn strip_namespace(id: &str) -> &str {
    id.strip_prefix("minecraft:").unwrap_or(id)
}

/// Picks one model of an item definition: the model itself, or the first
/// plausible branch of a conditional, select, range or composite node.
fn pick_model(node: &Value) -> Option<(String, Vec<Value>)> {
    if node
        .get("type")
        .and_then(Value::as_str)
        .map(strip_namespace)
        == Some("model")
    {
        let tints = node
            .get("tints")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        return Some((node.get("model")?.as_str()?.to_string(), tints));
    }
    if let Some(base) = node.get("base").and_then(Value::as_str) {
        return Some((base.to_string(), Vec::new()));
    }
    if let Some(found) = gui_case(node).and_then(pick_model) {
        return Some(found);
    }
    for key in ["fallback", "on_false", "on_true"] {
        if let Some(found) = node.get(key).and_then(pick_model) {
            return Some(found);
        }
    }
    for key in ["entries", "cases", "models"] {
        for entry in node
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(found) = pick_model(entry.get("model").unwrap_or(entry)) {
                return Some(found);
            }
        }
    }
    None
}

/// The case of a select on `display_context` that applies to a slot.
fn gui_case(node: &Value) -> Option<&Value> {
    let property = node.get("property")?.as_str()?;
    if strip_namespace(property) != "display_context" {
        return None;
    }
    let is_gui = |when: &Value| match when {
        Value::Array(values) => values.iter().any(|value| value == "gui"),
        value => value == "gui",
    };
    node.get("cases")?
        .as_array()?
        .iter()
        .find(|case| case.get("when").is_some_and(is_gui))?
        .get("model")
}

fn json_color(value: &Value) -> Option<u32> {
    if let Some(number) = value.as_i64() {
        return Some(number as u32 & WHITE);
    }
    let channels = value.as_array()?;
    let mut color = 0;
    for channel in channels.iter().take(3) {
        let byte = (channel.as_f64()?.clamp(0.0, 1.0) * 255.0).round() as u32;
        color = (color << 8) | byte;
    }
    (channels.len() >= 3).then_some(color)
}

fn tint_color(tint: &Value) -> u32 {
    let kind = tint
        .get("type")
        .and_then(Value::as_str)
        .map_or("", strip_namespace);
    let found = match kind {
        "constant" => tint.get("value").and_then(json_color),
        "grass" => Some(DEFAULT_GRASS),
        "foliage" => Some(DEFAULT_FOLIAGE),
        _ => tint.get("default").and_then(json_color),
    };
    found.unwrap_or(WHITE)
}

struct Model {
    textures: HashMap<String, String>,
    elements: Vec<Value>,
    generated: bool,
    /// The `display.gui` transform: rotation, translation (sixteenths) and scale.
    gui: Option<Gui>,
    /// `gui_light` is `front`: flat lighting instead of the side lights of block items.
    front_light: bool,
}

#[derive(Clone, Copy)]
struct Gui {
    rotation: [f32; 3],
    translation: [f32; 3],
    scale: [f32; 3],
}

/// What `block/block` gives every block item: the usual isometric view.
const BLOCK_GUI: Gui = Gui {
    rotation: [30.0, 225.0, 0.0],
    translation: [0.0; 3],
    scale: [0.625; 3],
};

fn vec3(value: Option<&Value>, default: [f32; 3]) -> [f32; 3] {
    let Some(values) = value.and_then(Value::as_array) else {
        return default;
    };
    let mut out = default;
    for (slot, v) in out.iter_mut().zip(values) {
        *slot = v.as_f64().map_or(*slot, |v| v as f32);
    }
    out
}

fn resolve_model(read: &mut Reader, id: &str, depth: usize) -> Option<Model> {
    let id = strip_namespace(id);
    if matches!(id, "builtin/generated" | "item/generated") {
        return Some(Model {
            textures: HashMap::new(),
            elements: Vec::new(),
            generated: true,
            gui: None,
            front_light: false,
        });
    }
    if id.starts_with("builtin/") || depth > MAX_PARENTS {
        return None;
    }
    let json = read_json(read, &asset_path(id, "models", "json"))?;
    let mut model = match json.get("parent").and_then(Value::as_str) {
        Some(parent) => resolve_model(read, parent, depth + 1).unwrap_or(Model {
            textures: HashMap::new(),
            elements: Vec::new(),
            generated: false,
            gui: None,
            front_light: false,
        }),
        None => Model {
            textures: HashMap::new(),
            elements: Vec::new(),
            generated: false,
            gui: None,
            front_light: false,
        },
    };
    if let Some(textures) = json.get("textures").and_then(Value::as_object) {
        for (key, value) in textures {
            if let Some(value) = value.as_str() {
                model.textures.insert(key.clone(), value.to_string());
            }
        }
    }
    if let Some(elements) = json.get("elements").and_then(Value::as_array) {
        model.elements = elements.clone();
    }
    if let Some(gui) = json.get("display").and_then(|d| d.get("gui")) {
        model.gui = Some(Gui {
            rotation: vec3(gui.get("rotation"), [0.0; 3]),
            translation: vec3(gui.get("translation"), [0.0; 3]),
            scale: vec3(gui.get("scale"), [1.0; 3]),
        });
    }
    if let Some(light) = json.get("gui_light").and_then(Value::as_str) {
        model.front_light = light == "front";
    }
    Some(model)
}

impl Model {
    fn texture<'a>(&'a self, reference: &'a str) -> Option<&'a str> {
        let mut current = reference;
        for _ in 0..MAX_PARENTS {
            match current.strip_prefix('#') {
                Some(key) => current = self.textures.get(key)?,
                None => return Some(current),
            }
        }
        None
    }
}

fn load_texture(read: &mut Reader, id: &str) -> Option<Image> {
    let image = decode_png(&read(&asset_path(id, "textures", "png"))?).ok()?;
    if image.height <= image.width {
        return Some(image);
    }
    let frame = (image.width as usize) * (image.width as usize) * 4;
    Some(Image {
        width: image.width,
        height: image.width,
        rgba: image.rgba[..frame].to_vec(),
    })
}

fn sample(image: &Image, u: f32, v: f32) -> [u8; 4] {
    let x = ((u * image.width as f32) as usize).min(image.width as usize - 1);
    let y = ((v * image.height as f32) as usize).min(image.height as usize - 1);
    let at = (y * image.width as usize + x) * 4;
    [
        image.rgba[at],
        image.rgba[at + 1],
        image.rgba[at + 2],
        image.rgba[at + 3],
    ]
}

fn modulate(pixel: [u8; 4], tint: u32, shade: f32) -> [u8; 4] {
    let scale = |value: u8, tint: u32| {
        (f32::from(value) * (tint & 0xff) as f32 / 255.0 * shade).round() as u8
    };
    [
        scale(pixel[0], tint >> 16),
        scale(pixel[1], tint >> 8),
        scale(pixel[2], tint),
        pixel[3],
    ]
}

fn draw_flat(canvas: &mut Canvas, image: &Image, tint: u32) {
    for y in 0..SIZE {
        for x in 0..SIZE {
            let pixel = sample(
                image,
                (x as f32 + 0.5) / SIZE as f32,
                (y as f32 + 0.5) / SIZE as f32,
            );
            canvas.over(x, y, modulate(pixel, tint, 1.0));
        }
    }
}

type Vec3 = [f32; 3];

fn rotate_x(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [v[0], c * v[1] - s * v[2], s * v[1] + c * v[2]]
}

fn rotate_y(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [c * v[0] + s * v[2], v[1], -s * v[0] + c * v[2]]
}

fn rotate_z(v: Vec3, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    [c * v[0] - s * v[1], s * v[0] + c * v[1], v[2]]
}

/// The corner of a face and its texture directions inside an element box: the point where
/// the texture's top left is, and the steps along u and v.
fn face_frame(name: &str, from: Vec3, to: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
    let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    Some(match name {
        "north" => ([to[0], to[1], from[2]], [-dx, 0.0, 0.0], [0.0, -dy, 0.0]),
        "south" => ([from[0], to[1], to[2]], [dx, 0.0, 0.0], [0.0, -dy, 0.0]),
        "east" => ([to[0], to[1], to[2]], [0.0, 0.0, -dz], [0.0, -dy, 0.0]),
        "west" => ([from[0], to[1], from[2]], [0.0, 0.0, dz], [0.0, -dy, 0.0]),
        "up" => ([from[0], to[1], from[2]], [dx, 0.0, 0.0], [0.0, 0.0, dz]),
        "down" => ([from[0], from[1], to[2]], [dx, 0.0, 0.0], [0.0, 0.0, -dz]),
        _ => return None,
    })
}

/// The texture rectangle a face shows when the model gives no `uv`.
fn default_uv(name: &str, from: Vec3, to: Vec3) -> [f32; 4] {
    match name {
        "north" => [16.0 - to[0], 16.0 - to[1], 16.0 - from[0], 16.0 - from[1]],
        "south" => [from[0], 16.0 - to[1], to[0], 16.0 - from[1]],
        "east" => [16.0 - to[2], 16.0 - to[1], 16.0 - from[2], 16.0 - from[1]],
        "west" => [from[2], 16.0 - to[1], to[2], 16.0 - from[1]],
        "up" => [from[0], from[2], to[0], to[2]],
        _ => [from[0], 16.0 - to[2], to[0], 16.0 - from[2]],
    }
}

/// How lit a face is, from its normal in view space (x right, y up, z toward the viewer):
/// a fit through what the real client shows on a block item: 0.988 up, 0.643 left, 0.396 right.
fn side_shade(normal: Vec3) -> f32 {
    (0.6555 - 0.1747 * normal[0] + 0.384 * normal[1]).clamp(0.0, 1.0)
}

/// A textured parallelogram in icon pixels with a depth.
struct Patch {
    origin: [f32; 3],
    u: [f32; 3],
    v: [f32; 3],
    uv: [f32; 4],
    /// Clockwise quarter turns of the texture on the face (the face's `rotation` / 90).
    turns: u8,
    image: Image,
    tint: u32,
    shade: f32,
}

/// Where in the uv rectangle (0..1 on both axes) a face point `(s, t)` samples when the
/// texture is turned clockwise by `turns` quarter turns. A turn swaps the axes, so it
/// cannot be expressed by reordering the uv corners (that only mirrors).
fn turn_st(turns: u8, s: f32, t: f32) -> (f32, f32) {
    match turns % 4 {
        1 => (t, 1.0 - s),
        2 => (1.0 - s, 1.0 - t),
        3 => (1.0 - t, s),
        _ => (s, t),
    }
}

fn fill_patch(canvas: &mut Canvas, depth: &mut [f32], patch: &Patch) {
    let det = patch.u[0] * patch.v[1] - patch.u[1] * patch.v[0];
    if det.abs() < 1e-4 {
        return;
    }
    let min_x = [0.0, patch.u[0], patch.v[0], patch.u[0] + patch.v[0]]
        .iter()
        .fold(f32::MAX, |m, d| m.min(patch.origin[0] + d));
    let max_x = [0.0, patch.u[0], patch.v[0], patch.u[0] + patch.v[0]]
        .iter()
        .fold(f32::MIN, |m, d| m.max(patch.origin[0] + d));
    let min_y = [0.0, patch.u[1], patch.v[1], patch.u[1] + patch.v[1]]
        .iter()
        .fold(f32::MAX, |m, d| m.min(patch.origin[1] + d));
    let max_y = [0.0, patch.u[1], patch.v[1], patch.u[1] + patch.v[1]]
        .iter()
        .fold(f32::MIN, |m, d| m.max(patch.origin[1] + d));
    for y in (min_y.floor().max(0.0) as usize)..=(max_y.ceil().min(SIZE as f32 - 1.0) as usize) {
        for x in (min_x.floor().max(0.0) as usize)..=(max_x.ceil().min(SIZE as f32 - 1.0) as usize)
        {
            let px = x as f32 + 0.5 - patch.origin[0];
            let py = y as f32 + 0.5 - patch.origin[1];
            let s = (px * patch.v[1] - py * patch.v[0]) / det;
            let t = (patch.u[0] * py - patch.u[1] * px) / det;
            if !(0.0..1.0).contains(&s) || !(0.0..1.0).contains(&t) {
                continue;
            }
            let z = patch.origin[2] + s * patch.u[2] + t * patch.v[2];
            let at = y * SIZE + x;
            if z < depth[at] {
                continue;
            }
            let (ts, tt) = turn_st(patch.turns, s, t);
            let u = (patch.uv[0] + ts * (patch.uv[2] - patch.uv[0])) / 16.0;
            let v = (patch.uv[1] + tt * (patch.uv[3] - patch.uv[1])) / 16.0;
            let pixel = sample(&patch.image, u.clamp(0.0, 0.999), v.clamp(0.0, 0.999));
            if pixel[3] < 26 {
                continue;
            }
            depth[at] = z;
            canvas.rgba[at * 4..at * 4 + 4].fill(0);
            canvas.over(x, y, modulate(pixel, patch.tint, patch.shade));
        }
    }
}

/// Draws the model's elements the way the GUI does: the `display.gui` turn, an orthographic
/// view and a depth buffer, so slabs, carpets, stairs and fences look like their blocks.
fn draw_elements(
    canvas: &mut Canvas,
    read: &mut Reader,
    model: &Model,
    tints: &[Value],
) -> Option<()> {
    if model.elements.is_empty() {
        return None;
    }
    let gui = model.gui.unwrap_or(BLOCK_GUI);
    let to_view = |p: Vec3| -> Vec3 {
        // Model units to blocks around the middle, then the display transform.
        let mut v = [
            (p[0] - 8.0) / 16.0 * gui.scale[0],
            (p[1] - 8.0) / 16.0 * gui.scale[1],
            (p[2] - 8.0) / 16.0 * gui.scale[2],
        ];
        v = rotate_z(v, gui.rotation[2]);
        v = rotate_y(v, gui.rotation[1]);
        v = rotate_x(v, gui.rotation[0]);
        [
            v[0] + gui.translation[0] / 16.0,
            v[1] + gui.translation[1] / 16.0,
            v[2] + gui.translation[2] / 16.0,
        ]
    };
    let normal_to_view = |n: Vec3| -> Vec3 {
        let v = rotate_z(n, gui.rotation[2]);
        let v = rotate_y(v, gui.rotation[1]);
        rotate_x(v, gui.rotation[0])
    };
    let mut depth = vec![f32::MIN; SIZE * SIZE];
    let mut drawn = false;
    for element in &model.elements {
        let corner = |key: &str| -> Option<Vec3> {
            let values = element.get(key)?.as_array()?;
            Some([
                values.first()?.as_f64()? as f32,
                values.get(1)?.as_f64()? as f32,
                values.get(2)?.as_f64()? as f32,
            ])
        };
        let (Some(from), Some(to)) = (corner("from"), corner("to")) else {
            continue;
        };
        let turn = element.get("rotation").and_then(|r| {
            let origin = vec3(r.get("origin"), [8.0; 3]);
            let angle = r.get("angle")?.as_f64()? as f32;
            let axis = r.get("axis")?.as_str()?.to_string();
            Some((origin, angle, axis))
        });
        let turned = |p: Vec3| -> Vec3 {
            let Some((origin, angle, axis)) = &turn else {
                return p;
            };
            let local = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
            let r = match axis.as_str() {
                "x" => rotate_x(local, *angle),
                "y" => rotate_y(local, *angle),
                _ => rotate_z(local, *angle),
            };
            [r[0] + origin[0], r[1] + origin[1], r[2] + origin[2]]
        };
        let Some(faces) = element.get("faces").and_then(Value::as_object) else {
            continue;
        };
        for (name, face) in faces {
            let frame = face
                .get("frame")
                .and_then(Value::as_array)
                .and_then(|values| {
                    let values: Vec<f32> = values
                        .iter()
                        .filter_map(Value::as_f64)
                        .map(|v| v as f32)
                        .collect();
                    (values.len() == 9).then(|| {
                        (
                            [values[0], values[1], values[2]],
                            [values[3], values[4], values[5]],
                            [values[6], values[7], values[8]],
                        )
                    })
                });
            let Some((corner0, u_step, v_step)) = frame.or_else(|| face_frame(name, from, to))
            else {
                continue;
            };
            let Some(texture) = face
                .get("texture")
                .and_then(Value::as_str)
                .and_then(|t| model.texture(t))
            else {
                continue;
            };
            let Some(image) = load_texture(read, texture) else {
                continue;
            };
            let uv = face
                .get("uv")
                .and_then(Value::as_array)
                .and_then(|values| {
                    let values: Vec<f32> = values
                        .iter()
                        .filter_map(Value::as_f64)
                        .map(|v| v as f32)
                        .collect();
                    <[f32; 4]>::try_from(values).ok()
                })
                .unwrap_or_else(|| default_uv(name, from, to));
            // Face `rotation` turns the texture clockwise in steps of 90 degrees.
            let turns = face
                .get("rotation")
                .and_then(Value::as_i64)
                .map_or(0, |degrees| (degrees.rem_euclid(360) / 90) as u8);
            let tint = match face.get("tintindex").and_then(Value::as_u64) {
                Some(index) => tints.get(index as usize).map_or(WHITE, tint_color),
                None => WHITE,
            };
            let add = |a: Vec3, b: Vec3| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
            let p0 = turned(corner0);
            let pu = turned(add(corner0, u_step));
            let pv = turned(add(corner0, v_step));
            let (a, b, c) = (to_view(p0), to_view(pu), to_view(pv));
            let outward = match name.as_str() {
                "north" => [0.0, 0.0, -1.0],
                "south" => [0.0, 0.0, 1.0],
                "east" => [1.0, 0.0, 0.0],
                "west" => [-1.0, 0.0, 0.0],
                "up" => [0.0, 1.0, 0.0],
                _ => [0.0, -1.0, 0.0],
            };
            let outward = normal_to_view(outward);
            let shade = if model.front_light {
                1.0
            } else {
                side_shade(outward)
            };
            // Screen: x right, y down, z toward the viewer.
            let screen = |p: Vec3| [32.5 + SIZE as f32 * p[0], 32.5 - SIZE as f32 * p[1], p[2]];
            let (sa, sb, sc) = (screen(a), screen(b), screen(c));
            let patch = Patch {
                origin: sa,
                u: [sb[0] - sa[0], sb[1] - sa[1], sb[2] - sa[2]],
                v: [sc[0] - sa[0], sc[1] - sa[1], sc[2] - sa[2]],
                uv,
                turns,
                image,
                tint,
                shade,
            };
            if outward[2] <= 0.0 && !model.front_light {
                continue;
            }
            fill_patch(canvas, &mut depth, &patch);
            drawn = true;
        }
    }
    drawn.then_some(())
}

fn draw_layers(
    canvas: &mut Canvas,
    read: &mut Reader,
    model: &Model,
    tints: &[Value],
) -> Option<()> {
    let mut drawn = false;
    for index in 0.. {
        let Some(texture) = model.textures.get(&format!("layer{index}")) else {
            break;
        };
        let image = load_texture(read, model.texture(texture)?)?;
        let tint = tints.get(index).map_or(WHITE, tint_color);
        draw_flat(canvas, &image, tint);
        drawn = true;
    }
    drawn.then_some(())
}

/// A box of an entity model laid out like `ModelPart.Cube`: `offset` is the texture offset
/// and `size` the box in pixels; faces are the six regions of its texture net.
fn net_box(from: Vec3, to: Vec3, offset: [f32; 2], texture: &str) -> Value {
    net_box_in(from, to, offset, texture, 64.0, false)
}

/// [`net_box`] for a texture `tex_height` pixels high; `turned` is a model drawn turned half a
/// turn about its x axis (the shield's entity model is drawn upside down and back to front):
/// north and south, up and down swap their regions.
fn net_box_in(
    from: Vec3,
    to: Vec3,
    offset: [f32; 2],
    texture: &str,
    tex_height: f32,
    turned: bool,
) -> Value {
    let size = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let (w, h, d) = (size[0], size[1], size[2]);
    let [u, v] = offset;
    let region = |x: f32, y: f32, rw: f32, rh: f32| {
        serde_json::json!({
            "texture": texture,
            "uv": [x * 0.25, y * 16.0 / tex_height, (x + rw) * 0.25, (y + rh) * 16.0 / tex_height],
        })
    };
    let (down, up) = (region(u + d, v, w, d), region(u + d + w, v, w, d));
    let (north, south) = (
        region(u + d, v + d, w, h),
        region(u + d + w + d, v + d, w, h),
    );
    let (down, up, north, south) = if turned {
        (up, down, south, north)
    } else {
        (down, up, north, south)
    };
    serde_json::json!({
        "from": from,
        "to": to,
        "faces": {
            "down": down,
            "up": up,
            "west": region(u, v + d, d, h),
            "north": north,
            "east": region(u + d + w, v + d, d, h),
            "south": south,
        }
    })
}

/// One face with its own frame: the corner of the texture's top left and the steps along u and v.
fn frame_face(rect: [f32; 4], texture: &str, origin: Vec3, u: Vec3, v: Vec3) -> Value {
    serde_json::json!({
        "texture": texture,
        "uv": [rect[0] * 0.25, rect[1] * 0.25, (rect[0] + rect[2]) * 0.25, (rect[1] + rect[3]) * 0.25],
        "frame": [origin[0], origin[1], origin[2], u[0], u[1], u[2], v[0], v[1], v[2]],
    })
}

/// A bed: two mattress halves on four legs, lying along z with the head at low z, from the
/// 64x64 bed texture, centred on the block like the real item renderer does.
fn bed_elements(texture: &str) -> Vec<Value> {
    let t = texture;
    let shift = -16.0;
    let mut elements = Vec::new();
    for (z0, offs_v, head) in [(0.0, 0.0, true), (16.0, 22.0, false)] {
        let (z0, z1) = (z0 + shift, z0 + shift + 16.0);
        let end_z = if head { z0 } else { z1 };
        let end_rect = if head {
            [6.0, offs_v, 16.0, 6.0]
        } else {
            [22.0, offs_v, 16.0, 6.0]
        };
        let mut faces = serde_json::Map::new();
        faces.insert(
            "up".into(),
            frame_face(
                [6.0, offs_v + 6.0, 16.0, 16.0],
                t,
                [0.0, 9.0, z0],
                [16.0, 0.0, 0.0],
                [0.0, 0.0, 16.0],
            ),
        );
        faces.insert(
            "down".into(),
            frame_face(
                [28.0, offs_v + 6.0, 16.0, 16.0],
                t,
                [0.0, 3.0, z0],
                [16.0, 0.0, 0.0],
                [0.0, 0.0, 16.0],
            ),
        );
        faces.insert(
            if head { "north" } else { "south" }.into(),
            frame_face(
                end_rect,
                t,
                [0.0, 3.0, end_z],
                [16.0, 0.0, 0.0],
                [0.0, 6.0, 0.0],
            ),
        );
        faces.insert(
            "west".into(),
            frame_face(
                [0.0, offs_v + 6.0, 6.0, 16.0],
                t,
                [0.0, 3.0, z0],
                [0.0, 6.0, 0.0],
                [0.0, 0.0, 16.0],
            ),
        );
        faces.insert(
            "east".into(),
            frame_face(
                [22.0, offs_v + 6.0, 6.0, 16.0],
                t,
                [16.0, 3.0, z0],
                [0.0, 6.0, 0.0],
                [0.0, 0.0, 16.0],
            ),
        );
        elements.push(serde_json::json!({
            "from": [0.0, 3.0, z0],
            "to": [16.0, 9.0, z1],
            "faces": faces,
        }));
    }
    for (offset, x, z) in [
        ([50.0, 6.0], 0.0, 0.0),
        ([50.0, 18.0], 13.0, 0.0),
        ([50.0, 0.0], 0.0, 29.0),
        ([50.0, 12.0], 13.0, 29.0),
    ] {
        let z = z + shift;
        elements.push(net_box([x, 0.0, z], [x + 3.0, 3.0, z + 3.0], offset, t));
    }
    // The slot shows the pillow at the far end.
    for element in &mut elements {
        turn_about_y(element);
    }
    elements
}

const DRAGON_REST_JAW: f32 = 0.2;
const DRAGON_ITEM_DROP: f32 = 2.0;

/// A skull item: the head as it is worn (front at plus z), which fills the real client's icon to
/// the pixel. The piglin's ears and snout and the dragon's snout and jaw come with the model.
fn head_elements(kind: &str) -> Option<Vec<Value>> {
    let skull = skull_of(&format!("{kind}_head"))?;
    let (width, height) = match kind {
        "dragon" => (DRAGON_TEXTURE, DRAGON_TEXTURE),
        "skeleton" | "wither_skeleton" | "creeper" => (64.0, 32.0),
        _ => (64.0, 64.0),
    };
    let quads = if kind == "dragon" {
        // The jaw is opened by the angle measured for the worn head (`worn_head.rs`), not
        // measured on the icon. The item sits a pixel below the worn head's frame (real
        // icon, run 50592945578).
        let mut quads = worn_dragon_quads(DRAGON_REST_JAW);
        for quad in &mut quads {
            quad.corners = quad.corners.map(|[x, y, z]| [x, y - DRAGON_ITEM_DROP, z]);
        }
        quads
    } else {
        worn_skull_quads(skull, kind == "player")
    };
    Some(
        quads
            .iter()
            .filter_map(|quad| quad_element(quad, skull.tile, (width, height)))
            .collect(),
    )
}

/// A quad of an entity model as a one face element: its corners by texture coordinate.
fn quad_element(quad: &ShapeQuad, texture: &str, size: (f32, f32)) -> Option<Value> {
    let us = quad.uvs.map(|uv| uv[0]);
    let vs = quad.uvs.map(|uv| uv[1]);
    let low = |all: [f32; 4]| all.into_iter().fold(f32::MAX, f32::min);
    let high = |all: [f32; 4]| all.into_iter().fold(f32::MIN, f32::max);
    let (u0, u1, v0, v1) = (low(us), high(us), low(vs), high(vs));
    let corner = |u: f32, v: f32| {
        quad.uvs
            .iter()
            .position(|uv| (uv[0] - u).abs() < 0.01 && (uv[1] - v).abs() < 0.01)
            .map(|at| quad.corners[at])
    };
    let (origin, right, below) = (corner(u0, v0)?, corner(u1, v0)?, corner(u0, v1)?);
    let name = match quad.direction {
        UP => "up",
        DOWN => "down",
        NORTH => "north",
        SOUTH => "south",
        EAST => "east",
        _ => "west",
    };
    let step = |to: [f32; 3]| [to[0] - origin[0], to[1] - origin[1], to[2] - origin[2]];
    let (across, down) = (step(right), step(below));
    let mut face = serde_json::json!({
        "texture": texture,
        "uv": [u0 * 16.0 / size.0, v0 * 16.0 / size.1, u1 * 16.0 / size.0, v1 * 16.0 / size.1],
        "frame": [
            origin[0], origin[1], origin[2],
            across[0], across[1], across[2],
            down[0], down[1], down[2],
        ],
    });
    let mut faces = serde_json::Map::new();
    faces.insert(name.to_string(), face.take());
    Some(serde_json::json!({"from": [0.0, 0.0, 0.0], "to": [16.0, 16.0, 16.0], "faces": faces}))
}

/// Turns an element half a turn about the upright line through x 8, z 0.
fn turn_about_y(element: &mut Value) {
    let triple = |value: &Value, at: usize| -> [f32; 3] {
        [0, 1, 2].map(|i| value[at + i].as_f64().unwrap_or(0.0) as f32)
    };
    let from = triple(&element["from"], 0);
    let to = triple(&element["to"], 0);
    element["from"] = serde_json::json!([16.0 - to[0], from[1], -to[2]]);
    element["to"] = serde_json::json!([16.0 - from[0], to[1], -from[2]]);
    let Some(faces) = element.get_mut("faces").and_then(Value::as_object_mut) else {
        return;
    };
    for face in faces.values_mut() {
        if let Some(frame) = face.get("frame").cloned() {
            let (o, u, v) = (triple(&frame, 0), triple(&frame, 3), triple(&frame, 6));
            face["frame"] = serde_json::json!([
                16.0 - o[0],
                o[1],
                -o[2],
                -u[0],
                u[1],
                -u[2],
                -v[0],
                v[1],
                -v[2]
            ]);
        }
    }
    for (a, b) in [("north", "south"), ("east", "west")] {
        let (first, second) = (faces.remove(a), faces.remove(b));
        if let Some(face) = first {
            faces.insert(b.to_string(), face);
        }
        if let Some(face) = second {
            faces.insert(a.to_string(), face);
        }
    }
}

/// The boxes of a special item model (the entity models the GUI draws itself), with the
/// texture they use, or `None` for kinds that are not drawn yet.
fn special_elements(kind: &str, node: &Value) -> Option<Vec<Value>> {
    let named = |folder: &str| -> Option<String> {
        let name = strip_namespace(node.get("texture")?.as_str()?).to_string();
        Some(format!("{folder}/{name}"))
    };
    match kind {
        "chest" => {
            let t = named("entity/chest")?;
            Some(vec![
                net_box([1.0, 0.0, 1.0], [15.0, 10.0, 15.0], [0.0, 19.0], &t),
                net_box([1.0, 9.0, 1.0], [15.0, 14.0, 15.0], [0.0, 0.0], &t),
                net_box([7.0, 7.0, 15.0], [9.0, 11.0, 16.0], [0.0, 0.0], &t),
            ])
        }
        "bed" => Some(bed_elements(&named("entity/bed")?)),
        "head" | "player_head" => {
            let kind = if kind == "player_head" {
                "player"
            } else {
                strip_namespace(node.get("kind")?.as_str()?)
            };
            head_elements(kind)
        }
        "shield" => {
            // The shield model's plate (12 x 22 x 1) and handle (2 x 6 x 6) as the item renderer
            // places them: y and z turned over, the model's origin on the block's (0, 0, 0). The
            // boxes were checked against the net of `shield_base_nopattern` (every opaque texel
            // lies in them).
            let t = "entity/shield_base_nopattern";
            Some(vec![
                net_box_in(
                    [-6.0, -11.0, 1.0],
                    [6.0, 11.0, 2.0],
                    [0.0, 0.0],
                    t,
                    64.0,
                    true,
                ),
                net_box_in(
                    [-1.0, -3.0, -5.0],
                    [1.0, 3.0, 1.0],
                    [26.0, 0.0],
                    t,
                    64.0,
                    true,
                ),
            ])
        }
        "shulker_box" => {
            let t = named("entity/shulker")?;
            Some(vec![
                net_box_in(
                    [0.0, 0.0, 0.0],
                    [16.0, 8.0, 16.0],
                    [0.0, 28.0],
                    &t,
                    64.0,
                    true,
                ),
                net_box_in(
                    [0.0, 4.0, 0.0],
                    [16.0, 16.0, 16.0],
                    [0.0, 0.0],
                    &t,
                    64.0,
                    true,
                ),
            ])
        }
        _ => None,
    }
}

/// The first `special` node of an item definition with a model kind we can draw: its base
/// model id and the boxes.
fn pick_special(node: &Value) -> Option<(String, Vec<Value>)> {
    if node
        .get("type")
        .and_then(Value::as_str)
        .map(strip_namespace)
        == Some("special")
    {
        let base = node.get("base")?.as_str()?.to_string();
        let model = node.get("model")?;
        let kind = strip_namespace(model.get("type")?.as_str()?);
        return Some((base, special_elements(kind, model)?));
    }
    for key in ["fallback", "on_false", "on_true"] {
        if let Some(found) = node.get(key).and_then(pick_special) {
            return Some(found);
        }
    }
    for key in ["entries", "cases", "models"] {
        for entry in node
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(found) = pick_special(entry.get("model").unwrap_or(entry)) {
                return Some(found);
            }
        }
    }
    None
}

/// The flat icon of one texture of the jar (a frame of the clock or the compass).
pub fn build_frame_icon(read: &mut Reader, texture: &str) -> Option<Image> {
    let mut model = Model {
        textures: HashMap::new(),
        elements: Vec::new(),
        generated: true,
        gui: None,
        front_light: false,
    };
    model
        .textures
        .insert("layer0".to_string(), texture.to_string());
    let mut canvas = Canvas::new();
    draw_layers(&mut canvas, read, &model, &[])?;
    Some(canvas.into_image())
}

/// The icon of a bundle with a picked item: the open bag's back, the item and
/// the bag's front, as the item definition composes them. `bundle` and `item`
/// are registry names.
pub fn build_open_bundle_icon(read: &mut Reader, bundle: &str, item: &str) -> Option<Image> {
    let bag = strip_namespace(bundle);
    let mut canvas = Canvas::new();
    for layer in [
        build_frame_icon(read, &format!("item/{bag}_open_back")),
        build_icon(read, item),
        build_frame_icon(read, &format!("item/{bag}_open_front")),
    ]
    .into_iter()
    .flatten()
    {
        for (index, pixel) in layer.rgba.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (index % layer.width as usize, index / layer.width as usize);
            canvas.over(x, y, [pixel[0], pixel[1], pixel[2], pixel[3]]);
        }
    }
    Some(canvas.into_image())
}

/// Builds the 64x64 icon of an item (`minecraft:apple`), or `None` when its
/// definition or textures are missing from the jar.
pub fn build_icon(read: &mut Reader, item: &str) -> Option<Image> {
    if item.contains('|') {
        // A patterned banner: `ItemIcons::slot_with` builds those from their flag.
        return None;
    }
    build_icon_tinted(read, item, None)
}

/// [`build_icon`] with the first tint replaced by `tint` (a potion's liquid colour).
pub fn build_icon_tinted(read: &mut Reader, item: &str, tint: Option<u32>) -> Option<Image> {
    let definition = read_json(read, &asset_path(item, "items", "json"));
    if let Some((base, elements)) = definition
        .as_ref()
        .and_then(|json| pick_special(json.get("model")?))
    {
        let mut model = resolve_model(read, &base, 0)?;
        model.elements = elements;
        model.generated = false;
        let mut canvas = Canvas::new();
        draw_elements(&mut canvas, read, &model, &[])?;
        return Some(canvas.into_image());
    }
    let (model_id, tints) = match definition
        .as_ref()
        .and_then(|json| pick_model(json.get("model")?))
    {
        Some(found) => found,
        None => (
            format!(
                "{}/{}",
                "item",
                item.split_once(':').map_or(item, |(_, path)| path)
            ),
            Vec::new(),
        ),
    };
    let mut tints = tints;
    if let Some(tint) = tint {
        let constant = serde_json::json!({"type": "minecraft:constant", "value": tint});
        match tints.first_mut() {
            Some(first) => *first = constant,
            None => tints.push(constant),
        }
    }
    let model = resolve_model(read, &model_id, 0)?;
    let mut canvas = Canvas::new();
    if model.generated {
        draw_layers(&mut canvas, read, &model, &tints)?;
    } else if draw_elements(&mut canvas, read, &model, &tints).is_none() {
        let particle = model.texture("#particle")?.to_string();
        draw_flat(&mut canvas, &load_texture(read, &particle)?, WHITE);
    }
    Some(canvas.into_image())
}

/// The icon of a banner item from its 20 x 40 flag: the cloth hanging from a tilted bar, as the
/// real client's slot shows it (measured on the oracle's loom frames: the cloth covers about
/// 6.5 x 12 gui pixels with the top bar rising to the right and a one pixel nub at the bottom,
/// the cloth shaded to 0.73 of the flag's colours).
pub fn banner_icon(flag: &Image) -> Image {
    const CLOTH: (usize, usize, usize, usize) = (20, 8, 26, 46);
    const BAR: [u8; 3] = [84, 66, 40];
    const SHADE: f32 = 0.73;
    let mut canvas = Canvas::new();
    let (fw, fh) = (flag.width as usize, flag.height as usize);
    if fw > 0 && fh > 0 && flag.rgba.len() >= fw * fh * 4 {
        let (x0, y0, w, h) = CLOTH;
        for dy in 0..h {
            for dx in 0..w {
                let (sx, sy) = (dx * fw / w, dy * fh / h);
                let at = (sy * fw + sx) * 4;
                let px = &flag.rgba[at..at + 4];
                let shaded = |c: u8| (f32::from(c) * SHADE).round() as u8;
                canvas.over(
                    x0 + dx,
                    y0 + dy,
                    [shaded(px[0]), shaded(px[1]), shaded(px[2]), px[3]],
                );
            }
        }
    }
    for x in 18..46usize {
        let top = 10 - (x - 18) * 8 / 28;
        for y in top..top + 4 {
            canvas.over(x, y, [BAR[0], BAR[1], BAR[2], 255]);
        }
    }
    for y in 54..60 {
        for x in 30..34 {
            canvas.over(x, y, [BAR[0], BAR[1], BAR[2], 255]);
        }
    }
    canvas.into_image()
}

fn quarters_of(image: &Image) -> Option<[[f32; 3]; 4]> {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut sums = [[0.0f32; 3]; 4];
    let mut counts = [0.0f32; 4];
    for y in 0..h {
        for x in 0..w {
            let at = (y * w + x) * 4;
            let Some(pixel) = image.rgba.get(at..at + 4) else {
                continue;
            };
            if pixel[3] < 128 {
                continue;
            }
            let quarter = usize::from(x >= w / 2) + 2 * usize::from(y >= h / 2);
            for c in 0..3 {
                sums[quarter][c] += f32::from(pixel[c]) / 255.0;
            }
            counts[quarter] += 1.0;
        }
    }
    // A quarter with no visible pixel takes the mean of the others.
    let total: f32 = counts.iter().sum();
    if total == 0.0 {
        return None;
    }
    let mean: [f32; 3] = std::array::from_fn(|c| sums.iter().map(|s| s[c]).sum::<f32>() / total);
    Some(std::array::from_fn(|q| {
        if counts[q] == 0.0 {
            mean
        } else {
            sums[q].map(|v| v / counts[q])
        }
    }))
}

enum Entry {
    Slot(u16),
    Missing,
}

/// Item icons by name, uploaded lazily into the UI icon atlas. When the atlas
/// is full the least recently drawn icon that was not used this frame goes.
pub struct ItemIcons {
    read: Reader,
    quarters: HashMap<String, Option<[[f32; 3]; 4]>>,
    entries: HashMap<String, Entry>,
    owners: Vec<Option<String>>,
    last_used: Vec<u64>,
    frame: u64,
}

impl ItemIcons {
    pub fn new(read: impl FnMut(&str) -> Option<Vec<u8>> + Send + 'static) -> Self {
        Self::with_capacity(read, ICON_SLOTS)
    }

    fn with_capacity(
        read: impl FnMut(&str) -> Option<Vec<u8>> + Send + 'static,
        slots: u16,
    ) -> Self {
        Self {
            read: Box::new(read),
            quarters: HashMap::new(),
            entries: HashMap::new(),
            owners: vec![None; usize::from(slots)],
            last_used: vec![0; usize::from(slots)],
            frame: 1,
        }
    }

    /// The average colour of each quarter of the item's icon (top left, top right, bottom left,
    /// bottom right) over its visible pixels, for item crack particles. Cached per item.
    pub fn quarter_colours(&mut self, item: &str) -> Option<[[f32; 3]; 4]> {
        if let Some(known) = self.quarters.get(item) {
            return *known;
        }
        let colours = build_icon(&mut self.read, item).and_then(|image| quarters_of(&image));
        self.quarters.insert(item.to_string(), colours);
        colours
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    /// The atlas slot of the item's icon, uploading it with `upload` first
    /// when needed. `None` keeps the colored square fallback.
    pub fn slot(&mut self, item: &str, upload: &mut dyn FnMut(u16, &Image) -> bool) -> Option<u16> {
        self.slot_with(item, upload, |read| build_icon(read, item))
    }

    /// Like `slot`, for an icon `make` draws itself (a banner with its patterns) under `key`.
    pub fn slot_with(
        &mut self,
        item: &str,
        upload: &mut dyn FnMut(u16, &Image) -> bool,
        make: impl FnOnce(&mut Reader) -> Option<Image>,
    ) -> Option<u16> {
        match self.entries.get(item) {
            Some(Entry::Slot(slot)) => {
                self.last_used[usize::from(*slot)] = self.frame;
                return Some(*slot);
            }
            Some(Entry::Missing) => return None,
            None => {}
        }
        let Some(image) = make(&mut self.read) else {
            self.entries.insert(item.to_string(), Entry::Missing);
            return None;
        };
        let slot = self.claim()?;
        if !upload(slot, &image) {
            self.entries.insert(item.to_string(), Entry::Missing);
            return None;
        }
        self.owners[usize::from(slot)] = Some(item.to_string());
        self.last_used[usize::from(slot)] = self.frame;
        self.entries.insert(item.to_string(), Entry::Slot(slot));
        Some(slot)
    }

    fn claim(&mut self) -> Option<u16> {
        let free = self.owners.iter().position(Option::is_none);
        let index = free.or_else(|| {
            (0..self.owners.len())
                .filter(|&slot| self.last_used[slot] < self.frame)
                .min_by_key(|&slot| self.last_used[slot])
        })?;
        if let Some(previous) = self.owners[index].take() {
            self.entries.remove(&previous);
        }
        u16::try_from(index).ok()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn a_banner_icon_draws_shaded_cloth_a_bar_and_a_nub() {
        let flag = Image {
            width: 20,
            height: 40,
            rgba: [200, 100, 50, 255].repeat(20 * 40),
        };
        let icon = banner_icon(&flag);
        assert_eq!((icon.width, icon.height), (ICON_SIZE, ICON_SIZE));
        let at = |x: usize, y: usize| &icon.rgba[(y * SIZE + x) * 4..(y * SIZE + x) * 4 + 4];
        assert_eq!(at(32, 40), [146, 73, 37, 255]);
        assert_eq!(at(20, 30), [146, 73, 37, 255]);
        assert_eq!(at(5, 30)[3], 0, "outside the cloth stays clear");
        assert_eq!(at(32, 58), [84, 66, 40, 255], "the nub below the cloth");
    }

    #[test]
    fn face_rotation_turns_the_texture_instead_of_mirroring_it() {
        // The texture's top-left corner lands top-right after 90, bottom-right after 180
        // and bottom-left after 270 degrees clockwise.
        assert_eq!(turn_st(1, 1.0, 0.0), (0.0, 0.0));
        assert_eq!(turn_st(2, 1.0, 1.0), (0.0, 0.0));
        assert_eq!(turn_st(3, 0.0, 1.0), (0.0, 0.0));
        // A quarter turn swaps the axes: moving along the face's s moves along the texture's v.
        assert_eq!(turn_st(1, 0.25, 0.0), (0.0, 0.75));
        assert_eq!(turn_st(0, 0.25, 0.5), (0.25, 0.5));
        assert_eq!(turn_st(4, 0.25, 0.5), (0.25, 0.5));
    }

    fn png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let image = Image {
            width,
            height,
            rgba: rgba.repeat((width * height) as usize),
        };
        mako_assets::encode_png(&image).unwrap()
    }

    fn files(entries: &[(&str, Vec<u8>)]) -> Reader {
        let map: HashMap<String, Vec<u8>> = entries
            .iter()
            .map(|(path, bytes)| (path.to_string(), bytes.clone()))
            .collect();
        Box::new(move |path| map.get(path).cloned())
    }

    fn at(image: &Image, x: usize, y: usize) -> [u8; 4] {
        let at = (y * SIZE + x) * 4;
        [
            image.rgba[at],
            image.rgba[at + 1],
            image.rgba[at + 2],
            image.rgba[at + 3],
        ]
    }

    fn model_item(name: &str, model: &str) -> (String, Vec<u8>) {
        (
            format!("assets/minecraft/items/{name}.json"),
            format!(r#"{{"model":{{"type":"minecraft:model","model":"minecraft:{model}"}}}}"#)
                .into_bytes(),
        )
    }

    fn fixture() -> Vec<(String, Vec<u8>)> {
        let mut files = vec![
            model_item("apple", "item/apple"),
            (
                "assets/minecraft/models/item/apple.json".into(),
                br#"{"parent":"minecraft:item/generated","textures":{"layer0":"minecraft:item/apple"}}"#.to_vec(),
            ),
            ("assets/minecraft/textures/item/apple.png".into(), png(16, 16, [200, 0, 0, 255])),
            model_item("stone", "block/stone"),
            (
                "assets/minecraft/models/block/stone.json".into(),
                br##"{"parent":"minecraft:block/cube_all","textures":{"all":"minecraft:block/stone"}}"##.to_vec(),
            ),
            (
                "assets/minecraft/models/block/cube_all.json".into(),
                br##"{"parent":"minecraft:block/cube","textures":{"particle":"#all","down":"#all","up":"#all","north":"#all","east":"#all","south":"#all","west":"#all"}}"##.to_vec(),
            ),
            (
                "assets/minecraft/models/block/cube.json".into(),
                br##"{"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"down":{"texture":"#down"},"up":{"texture":"#up"},"north":{"texture":"#north"},"east":{"texture":"#east"},"south":{"texture":"#south"},"west":{"texture":"#west"}}}]}"##.to_vec(),
            ),
            ("assets/minecraft/textures/block/stone.png".into(), png(16, 16, [100, 100, 100, 255])),
        ];
        files.push(model_item("torch", "block/torch"));
        files.push((
            "assets/minecraft/models/block/torch.json".into(),
            br##"{"textures":{"particle":"minecraft:block/torch"},"elements":[{"from":[7,0,7],"to":[9,10,9],"faces":{}}]}"##.to_vec(),
        ));
        files.push((
            "assets/minecraft/textures/block/torch.png".into(),
            png(16, 32, [0, 200, 0, 255]),
        ));
        files
    }

    fn reader() -> Reader {
        let entries = fixture();
        let borrowed: Vec<(&str, Vec<u8>)> = entries
            .iter()
            .map(|(path, bytes)| (path.as_str(), bytes.clone()))
            .collect();
        files(&borrowed)
    }

    /// Writes the icons of the given items (env `ICON_ITEMS`, comma separated) from the player's
    /// jar to `/tmp/icon-<n>.rgba` for a look; not part of the suite.
    #[test]
    #[ignore]
    fn dump_icons() {
        let items = std::env::var("ICON_ITEMS").unwrap_or_default();
        let dir = mako_assets::MinecraftDir::locate().unwrap();
        let mut jar = dir.version("1.21.11").unwrap();
        let mut read: Reader = Box::new(move |path: &str| jar.read(path).ok());
        for item in items.split(',').filter(|item| !item.is_empty()) {
            let icon = build_icon(&mut read, item).unwrap();
            let name = item.replace(':', "_");
            std::fs::write(format!("/tmp/icon-{name}.rgba"), &icon.rgba).unwrap();
        }
    }

    #[test]
    fn shields_and_heads_have_boxes_and_unknown_heads_none() {
        let shield = special_elements("shield", &serde_json::json!({})).unwrap();
        assert_eq!(shield.len(), 2);
        // One element a face: the six of the head, and six more for the player's hat.
        for kind in ["skeleton", "wither_skeleton", "zombie", "creeper"] {
            let node = serde_json::json!({"type": "minecraft:head", "kind": kind});
            assert_eq!(special_elements("head", &node).unwrap().len(), 6, "{kind}");
        }
        let player = serde_json::json!({"type": "minecraft:player_head"});
        assert_eq!(special_elements("player_head", &player).unwrap().len(), 12);
        for kind in ["piglin", "dragon"] {
            let node = serde_json::json!({"type": "minecraft:head", "kind": kind});
            assert!(special_elements("head", &node).unwrap().len() > 6, "{kind}");
        }
        let unknown = serde_json::json!({"type": "minecraft:head", "kind": "pumpkin"});
        assert!(special_elements("head", &unknown).is_none());
    }

    #[test]
    fn the_shield_plate_is_centred_the_way_the_item_renderer_puts_it() {
        let shield = special_elements("shield", &serde_json::json!({})).unwrap();
        assert_eq!(shield[0]["from"], serde_json::json!([-6.0, -11.0, 1.0]));
        assert_eq!(shield[0]["to"], serde_json::json!([6.0, 11.0, 2.0]));
    }

    #[test]
    fn flat_items_fill_the_icon_with_their_texture() {
        let icon = build_icon(&mut reader(), "minecraft:apple").unwrap();
        assert_eq!((icon.width, icon.height), (ICON_SIZE, ICON_SIZE));
        assert_eq!(at(&icon, 0, 0), [200, 0, 0, 255]);
        assert_eq!(at(&icon, 63, 63), [200, 0, 0, 255]);
    }

    #[test]
    fn cube_items_draw_three_shaded_faces_inside_the_hexagon() {
        let icon = build_icon(&mut reader(), "minecraft:stone").unwrap();
        assert_eq!(at(&icon, 32, 20), [99, 99, 99, 255], "top is 0.988");
        assert_eq!(at(&icon, 12, 40), [64, 64, 64, 255], "left face is 0.643");
        assert_eq!(at(&icon, 52, 40), [40, 40, 40, 255], "right face is 0.396");
        assert_eq!(at(&icon, 2, 2)[3], 0, "corners stay transparent");
        assert_eq!(at(&icon, 61, 61)[3], 0);
    }

    #[test]
    fn non_cube_models_fall_back_to_the_particle_texture_frame() {
        let icon = build_icon(&mut reader(), "minecraft:torch").unwrap();
        assert_eq!(at(&icon, 32, 32), [0, 200, 0, 255]);
        assert_eq!(
            at(&icon, 0, 0),
            [0, 200, 0, 255],
            "an animated strip uses its first frame"
        );
    }

    #[test]
    fn missing_definitions_and_textures_build_nothing() {
        assert!(build_icon(&mut reader(), "minecraft:nothing").is_none());
    }

    #[test]
    fn layers_are_tinted_and_stacked() {
        let mut read = files(&[
            (
                "assets/minecraft/items/boots.json",
                br#"{"model":{"type":"minecraft:model","model":"minecraft:item/boots","tints":[{"type":"minecraft:dye","default":-16776961}]}}"#.to_vec(),
            ),
            (
                "assets/minecraft/models/item/boots.json",
                br#"{"parent":"item/generated","textures":{"layer0":"item/base","layer1":"item/overlay"}}"#.to_vec(),
            ),
            ("assets/minecraft/textures/item/base.png", png(16, 16, [255, 255, 255, 255])),
            ("assets/minecraft/textures/item/overlay.png", png(16, 16, [0, 0, 0, 0])),
        ]);
        let icon = build_icon(&mut read, "minecraft:boots").unwrap();
        assert_eq!(
            at(&icon, 10, 10),
            [0, 0, 255, 255],
            "dye default 0xff0000ff tints layer0"
        );
    }

    #[test]
    fn tints_read_constants_arrays_and_defaults() {
        let constant: Value =
            serde_json::from_str(r#"{"type":"minecraft:constant","value":[1.0,0.0,0.5]}"#).unwrap();
        assert_eq!(tint_color(&constant), 0xff0080);
        let potion: Value =
            serde_json::from_str(r#"{"type":"minecraft:potion","default":-13083194}"#).unwrap();
        assert_eq!(tint_color(&potion), 0x385dc6);
        let grass: Value = serde_json::from_str(r#"{"type":"minecraft:grass"}"#).unwrap();
        assert_eq!(tint_color(&grass), DEFAULT_GRASS);
    }

    #[test]
    fn composite_definitions_use_their_first_model() {
        let node: Value = serde_json::from_str(
            r#"{"type":"minecraft:condition","on_false":{"type":"minecraft:model","model":"minecraft:item/a"},"on_true":{"type":"minecraft:model","model":"minecraft:item/b"}}"#,
        )
        .unwrap();
        assert_eq!(pick_model(&node).unwrap().0, "minecraft:item/a");
        let select: Value = serde_json::from_str(
            r#"{"type":"minecraft:select","cases":[{"model":{"type":"minecraft:model","model":"minecraft:item/c"}}]}"#,
        )
        .unwrap();
        assert_eq!(pick_model(&select).unwrap().0, "minecraft:item/c");
    }

    #[test]
    fn a_slot_shows_the_gui_case_of_a_display_context_select() {
        let spear: Value = serde_json::from_str(
            r#"{"type":"minecraft:select","property":"minecraft:display_context","cases":[{"when":["gui","ground"],"model":{"type":"minecraft:model","model":"minecraft:item/spear"}}],"fallback":{"type":"minecraft:model","model":"minecraft:item/spear_in_hand"}}"#,
        )
        .unwrap();
        assert_eq!(pick_model(&spear).unwrap().0, "minecraft:item/spear");
    }

    fn icons_with_slots(slots: u16) -> (ItemIcons, Rc<RefCell<Vec<u16>>>) {
        let entries = fixture();
        let map: HashMap<String, Vec<u8>> = entries.into_iter().collect();
        (
            ItemIcons::with_capacity(move |path| map.get(path).cloned(), slots),
            Rc::new(RefCell::new(Vec::new())),
        )
    }

    #[test]
    fn icons_upload_once_and_missing_items_are_remembered() {
        let (mut icons, uploads) = icons_with_slots(4);
        let log = uploads.clone();
        let mut upload = move |slot: u16, _: &Image| {
            log.borrow_mut().push(slot);
            true
        };
        let apple = icons.slot("minecraft:apple", &mut upload).unwrap();
        assert_eq!(icons.slot("minecraft:apple", &mut upload), Some(apple));
        assert_eq!(icons.slot("minecraft:nothing", &mut upload), None);
        assert_eq!(icons.slot("minecraft:nothing", &mut upload), None);
        assert_eq!(*uploads.borrow(), vec![apple]);
    }

    #[test]
    fn a_full_atlas_evicts_only_icons_not_used_this_frame() {
        let (mut icons, _) = icons_with_slots(2);
        let mut upload = |_: u16, _: &Image| true;
        let apple = icons.slot("minecraft:apple", &mut upload).unwrap();
        let stone = icons.slot("minecraft:stone", &mut upload).unwrap();
        assert_ne!(apple, stone);
        assert_eq!(
            icons.slot("minecraft:torch", &mut upload),
            None,
            "both slots were drawn this frame"
        );
        icons.begin_frame();
        icons.slot("minecraft:stone", &mut upload);
        let torch = icons.slot("minecraft:torch", &mut upload);
        assert_eq!(torch, Some(apple), "the older icon is evicted");
        assert!(!icons.entries.contains_key("minecraft:apple"));
    }

    #[test]
    fn a_failed_upload_keeps_the_fallback() {
        let (mut icons, _) = icons_with_slots(2);
        assert_eq!(icons.slot("minecraft:apple", &mut |_, _| false), None);
        assert_eq!(icons.slot("minecraft:apple", &mut |_, _| true), None);
    }
}
