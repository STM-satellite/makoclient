use std::sync::Arc;

use rustc_hash::FxHashMap;
use serde_json::Value;

pub type ModelJsonCache = FxHashMap<String, Option<Arc<Value>>>;

const MAX_PARENTS: usize = 16;
const MAX_WHEN_DEPTH: usize = 8;
const MODEL_ROOT: &str = "assets/minecraft/models/";
const STATE_ROOT: &str = "assets/minecraft/blockstates/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Dir {
    Up,
    Down,
    North,
    South,
    East,
    West,
}

impl Dir {
    pub const ALL: [Dir; 6] = [
        Dir::Up,
        Dir::Down,
        Dir::North,
        Dir::South,
        Dir::East,
        Dir::West,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    fn parse(name: &str) -> Option<Dir> {
        Some(match name {
            "up" => Dir::Up,
            "down" => Dir::Down,
            "north" => Dir::North,
            "south" => Dir::South,
            "east" => Dir::East,
            "west" => Dir::West,
            _ => return None,
        })
    }

    pub(crate) const fn normal(self) -> [f32; 3] {
        match self {
            Dir::Up => [0.0, 1.0, 0.0],
            Dir::Down => [0.0, -1.0, 0.0],
            Dir::North => [0.0, 0.0, -1.0],
            Dir::South => [0.0, 0.0, 1.0],
            Dir::East => [1.0, 0.0, 0.0],
            Dir::West => [-1.0, 0.0, 0.0],
        }
    }

    fn nearest(v: [f32; 3]) -> Dir {
        let mut best = (Dir::Up, f32::MIN);
        for dir in Dir::ALL {
            let n = dir.normal();
            let dot = n[0] * v[0] + n[1] * v[1] + n[2] * v[2];
            if dot > best.1 {
                best = (dir, dot);
            }
        }
        best.0
    }

    fn frame(self) -> Frame {
        match self {
            Dir::Up => Frame::new(1, true, (0, 1.0), (2, 1.0)),
            Dir::Down => Frame::new(1, false, (0, 1.0), (2, -1.0)),
            Dir::North => Frame::new(2, false, (0, -1.0), (1, -1.0)),
            Dir::South => Frame::new(2, true, (0, 1.0), (1, -1.0)),
            Dir::East => Frame::new(0, true, (2, -1.0), (1, -1.0)),
            Dir::West => Frame::new(0, false, (2, 1.0), (1, -1.0)),
        }
    }
}

#[derive(Clone, Copy)]
struct Frame {
    fixed: usize,
    at_max: bool,
    u: (usize, f32),
    v: (usize, f32),
}

impl Frame {
    const fn new(fixed: usize, at_max: bool, u: (usize, f32), v: (usize, f32)) -> Self {
        Self {
            fixed,
            at_max,
            u,
            v,
        }
    }

    fn default_uv(&self, from: [f32; 3], to: [f32; 3]) -> [f32; 4] {
        let range = |(axis, sign): (usize, f32)| {
            if sign > 0.0 {
                (from[axis], to[axis])
            } else {
                (16.0 - to[axis], 16.0 - from[axis])
            }
        };
        let (u0, u1) = range(self.u);
        let (v0, v1) = range(self.v);
        [u0, v0, u1, v1]
    }

    fn locked_uv(&self, p: [f32; 3]) -> [f32; 2] {
        let coord = |(axis, sign): (usize, f32)| {
            if sign > 0.0 { p[axis] } else { 16.0 - p[axis] }
        };
        [coord(self.u), coord(self.v)]
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BakedQuad {
    pub positions: [[f32; 3]; 4],
    pub uvs: [[f32; 2]; 4],
    pub texture: String,
    pub tint_index: i32,
    pub cull: Option<Dir>,
    pub shade: bool,
    pub normal: Dir,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BakedModel {
    pub quads: Vec<BakedQuad>,
    /// Each element's bounding box as `[min, max]` in sixteenths of a block,
    /// after the element's own rotation and the variant's turns.
    pub boxes: Vec<[[f32; 3]; 2]>,
    pub ambient_occlusion: bool,
    pub particle: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Variant {
    pub model: String,
    pub x: u32,
    pub y: u32,
    pub uvlock: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    All(Vec<When>),
    Any(Vec<When>),
    Match(Vec<(String, Vec<String>)>),
}

impl When {
    pub fn matches(&self, properties: &[(&str, &str)]) -> bool {
        match self {
            When::All(list) => list.iter().all(|w| w.matches(properties)),
            When::Any(list) => list.iter().any(|w| w.matches(properties)),
            When::Match(conds) => conds.iter().all(|(key, values)| {
                properties
                    .iter()
                    .any(|(pk, pv)| pk == key && values.iter().any(|v| v == pv))
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartCase {
    pub when: Option<When>,
    pub apply: Variant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BlockstateKind {
    Variants(Vec<(String, Variant)>),
    Multipart(Vec<MultipartCase>),
}

impl Default for BlockstateKind {
    fn default() -> Self {
        Self::Variants(Vec::new())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Blockstate {
    kind: BlockstateKind,
    /// Per variant or case, the models a block's position picks between with their weights;
    /// empty when there is one.
    alternatives: Vec<Vec<(u32, Variant)>>,
}

impl Blockstate {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let root: Value = serde_json::from_slice(bytes).ok()?;
        let mut alternatives = Vec::new();
        if let Some(variants) = root.get("variants").and_then(Value::as_object) {
            let mut out = Vec::with_capacity(variants.len());
            for (key, value) in variants {
                let (first, others) = parse_apply(value)?;
                out.push((key.clone(), first));
                alternatives.push(others);
            }
            return Some(Self {
                kind: BlockstateKind::Variants(out),
                alternatives,
            });
        }
        let cases = root.get("multipart")?.as_array()?;
        let mut out = Vec::with_capacity(cases.len());
        for case in cases {
            let when = match case.get("when") {
                Some(w) => Some(parse_when(w, 0)?),
                None => None,
            };
            let (apply, others) = parse_apply(case.get("apply")?)?;
            out.push(MultipartCase { when, apply });
            alternatives.push(others);
        }
        Some(Self {
            kind: BlockstateKind::Multipart(out),
            alternatives,
        })
    }

    pub fn is_multipart(&self) -> bool {
        matches!(self.kind, BlockstateKind::Multipart(_))
    }

    /// The parts of this state's model in order, each with the weighted models a block's
    /// position picks between. `None` when no part has more than one.
    pub fn choices<'a>(
        &'a self,
        properties: &[(&str, &str)],
    ) -> Option<Vec<Vec<(u32, &'a Variant)>>> {
        let resolved = self.resolve(properties);
        let parts: Vec<_> = resolved
            .into_iter()
            .map(|chosen| {
                let at = match &self.kind {
                    BlockstateKind::Variants(list) => {
                        list.iter().position(|(_, v)| std::ptr::eq(v, chosen))
                    }
                    BlockstateKind::Multipart(cases) => {
                        cases.iter().position(|c| std::ptr::eq(&c.apply, chosen))
                    }
                };
                match at.and_then(|at| self.alternatives.get(at)) {
                    Some(list) if list.len() > 1 => list.iter().map(|(w, v)| (*w, v)).collect(),
                    _ => vec![(1, chosen)],
                }
            })
            .collect();
        parts.iter().any(|part| part.len() > 1).then_some(parts)
    }

    pub fn variant(&self, key: &str) -> Option<&Variant> {
        let BlockstateKind::Variants(variants) = &self.kind else {
            return None;
        };
        let find = |wanted: &str| variants.iter().find(|(k, _)| k == wanted).map(|(_, v)| v);
        find(key).or_else(|| find("normal")).or_else(|| find(""))
    }

    pub fn resolve<'a>(&'a self, properties: &[(&str, &str)]) -> Vec<&'a Variant> {
        match &self.kind {
            BlockstateKind::Multipart(cases) => cases
                .iter()
                .filter(|c| c.when.as_ref().is_none_or(|w| w.matches(properties)))
                .map(|c| &c.apply)
                .collect(),
            BlockstateKind::Variants(variants) => {
                let mut best: Option<(usize, &'a Variant)> = None;
                for (key, v) in variants {
                    if key.is_empty() || key == "normal" {
                        continue;
                    }
                    let mut count = 0usize;
                    let mut matched = true;
                    for part in key.split(',') {
                        let Some((k, val)) = part.split_once('=') else {
                            matched = false;
                            break;
                        };
                        if properties.iter().any(|(pk, pv)| *pk == k && *pv == val) {
                            count += 1;
                        } else {
                            matched = false;
                            break;
                        }
                    }
                    if matched && best.is_none_or(|(best_count, _)| count > best_count) {
                        best = Some((count, v));
                    }
                }
                if let Some((_, v)) = best {
                    return vec![v];
                }
                variants
                    .iter()
                    .find(|(k, _)| k == "normal")
                    .or_else(|| variants.iter().find(|(k, _)| k.is_empty()))
                    .map_or_else(Vec::new, |(_, v)| vec![v])
            }
        }
    }
}

fn parse_when(value: &Value, depth: usize) -> Option<When> {
    if depth >= MAX_WHEN_DEPTH {
        return None;
    }
    let obj = value.as_object()?;
    if let Some(or_list) = obj.get("OR").and_then(Value::as_array) {
        let mut children = Vec::with_capacity(or_list.len());
        for item in or_list {
            children.push(parse_when(item, depth + 1)?);
        }
        return Some(When::Any(children));
    }
    if let Some(and_list) = obj.get("AND").and_then(Value::as_array) {
        let mut children = Vec::with_capacity(and_list.len());
        for item in and_list {
            children.push(parse_when(item, depth + 1)?);
        }
        return Some(When::All(children));
    }
    let mut conds = Vec::with_capacity(obj.len());
    for (k, v) in obj {
        let raw = match v {
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            _ => return None,
        };
        let vals = raw.split('|').map(str::to_string).collect();
        conds.push((k.clone(), vals));
    }
    Some(When::Match(conds))
}

/// The most models one list may offer a position.
const MAX_ALTERNATIVES: usize = 64;

/// A blockstate's `apply` value: the model it shows by default, and every model with its
/// weight when it is a list.
fn parse_apply(value: &Value) -> Option<(Variant, Vec<(u32, Variant)>)> {
    let Value::Array(list) = value else {
        return Some((parse_variant(value)?, Vec::new()));
    };
    let mut alternatives = Vec::with_capacity(list.len().min(MAX_ALTERNATIVES));
    for entry in list.iter().take(MAX_ALTERNATIVES) {
        let weight = entry.get("weight").and_then(Value::as_u64).unwrap_or(1);
        let weight = u32::try_from(weight.clamp(1, 1 << 20)).unwrap_or(1);
        alternatives.push((weight, parse_variant(entry)?));
    }
    Some((alternatives.first()?.1.clone(), alternatives))
}

fn parse_variant(value: &Value) -> Option<Variant> {
    let model = value.get("model")?.as_str()?.to_string();
    let degrees = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_u64)
            .map_or(0, |d| (d % 360) as u32)
    };
    Some(Variant {
        model,
        x: degrees("x"),
        y: degrees("y"),
        uvlock: value
            .get("uvlock")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

pub fn blockstate_path(file: &str) -> String {
    format!("{STATE_ROOT}{file}.json")
}

fn model_path(path: &str) -> String {
    format!("{MODEL_ROOT}{path}.json")
}

fn normalize_model_path(raw: &str, prepend_block: bool) -> Option<String> {
    let s = raw.strip_prefix("minecraft:").unwrap_or(raw);
    if s.is_empty() || s.contains(':') || s.starts_with("builtin/") {
        return None;
    }
    if prepend_block && !s.contains('/') {
        Some(format!("block/{s}"))
    } else {
        Some(s.to_string())
    }
}

pub fn bake(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    variant: &Variant,
) -> Option<BakedModel> {
    let mut cache = ModelJsonCache::default();
    bake_cached(read, variant, &mut cache)
}

pub fn bake_cached(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    variant: &Variant,
    cache: &mut ModelJsonCache,
) -> Option<BakedModel> {
    let mut chain: Vec<Arc<Value>> = Vec::new();
    let mut path = normalize_model_path(&variant.model, true)?;
    while chain.len() < MAX_PARENTS {
        let json = if let Some(cached) = cache.get(&path) {
            cached.as_ref()?.clone()
        } else {
            let parsed = read(&model_path(&path))
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .map(Arc::new);
            cache.insert(path.clone(), parsed.clone());
            parsed?
        };
        let parent = json
            .get("parent")
            .and_then(Value::as_str)
            .map(str::to_string);
        chain.push(json);
        match parent.and_then(|p| normalize_model_path(&p, false)) {
            Some(next) => path = next,
            None => break,
        }
    }
    let elements = chain
        .iter()
        .find_map(|m| m.get("elements").and_then(Value::as_array))?;
    let ambient_occlusion = chain
        .iter()
        .find_map(|m| m.get("ambientocclusion").and_then(Value::as_bool))
        .unwrap_or(true);
    let lookup = |name: &str| -> Option<String> {
        let mut current = name.to_string();
        for _ in 0..MAX_PARENTS {
            let Some(var) = current.strip_prefix('#') else {
                return Some(current);
            };
            current = chain
                .iter()
                .find_map(|m| m.get("textures")?.get(var)?.as_str())?
                .to_string();
        }
        None
    };
    let mut quads = Vec::new();
    let mut boxes = Vec::new();
    for element in elements {
        bake_element(element, &lookup, variant, &mut quads);
        boxes.extend(element_box(element, variant));
    }
    let particle = lookup("#particle").map(|path| texture_name(&path));
    Some(BakedModel {
        quads,
        boxes,
        ambient_occlusion,
        particle,
    })
}

pub fn bake_variants(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    variants: &[&Variant],
) -> Option<BakedModel> {
    let mut cache = ModelJsonCache::default();
    bake_variants_cached(read, variants, &mut cache)
}

pub fn bake_variants_cached(
    read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    variants: &[&Variant],
    cache: &mut ModelJsonCache,
) -> Option<BakedModel> {
    let mut quads = Vec::new();
    let mut boxes = Vec::new();
    let mut ambient_occlusion = None;
    let mut particle = None;
    let mut any = false;
    for variant in variants {
        let Some(baked) = bake_cached(read, variant, cache) else {
            continue;
        };
        any = true;
        ambient_occlusion = Some(ambient_occlusion.unwrap_or(baked.ambient_occlusion));
        if particle.is_none() {
            particle = baked.particle;
        }
        quads.extend(baked.quads);
        boxes.extend(baked.boxes);
    }
    any.then(|| BakedModel {
        quads,
        boxes,
        ambient_occlusion: ambient_occlusion.unwrap_or(true),
        particle,
    })
}

fn texture_name(path: &str) -> String {
    let path = path.strip_prefix("minecraft:").unwrap_or(path);
    path.rsplit_once('/')
        .map_or(path, |(_, name)| name)
        .to_string()
}

fn vec3(value: Option<&Value>) -> Option<[f32; 3]> {
    let list = value?.as_array()?;
    if list.len() != 3 {
        return None;
    }
    let mut out = [0.0; 3];
    for (slot, item) in out.iter_mut().zip(list) {
        *slot = item.as_f64()? as f32;
    }
    Some(out)
}

enum RotationAngles {
    Single { axis: usize, angle: f32 },
    Euler([f32; 3]),
}

struct ElementRotation {
    origin: [f32; 3],
    angles: RotationAngles,
    rescale: bool,
}

fn element_rotation(value: &Value) -> Option<ElementRotation> {
    let rotation = value.get("rotation")?;
    let origin = vec3(rotation.get("origin"))?;
    let rescale = rotation
        .get("rescale")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(axis_name) = rotation.get("axis").and_then(Value::as_str) {
        let axis = match axis_name {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            _ => return None,
        };
        return Some(ElementRotation {
            origin,
            angles: RotationAngles::Single {
                axis,
                angle: rotation.get("angle")?.as_f64()? as f32,
            },
            rescale,
        });
    }
    let rx = rotation.get("x").and_then(Value::as_f64);
    let ry = rotation.get("y").and_then(Value::as_f64);
    let rz = rotation.get("z").and_then(Value::as_f64);
    if rx.is_none() && ry.is_none() && rz.is_none() {
        return None;
    }
    Some(ElementRotation {
        origin,
        angles: RotationAngles::Euler([
            rx.unwrap_or(0.0) as f32,
            ry.unwrap_or(0.0) as f32,
            rz.unwrap_or(0.0) as f32,
        ]),
        rescale,
    })
}

fn rotate_about(axis: usize, angle: f32, p: [f32; 3]) -> [f32; 3] {
    let (s, c) = angle.to_radians().sin_cos();
    let (a, b) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    let mut out = p;
    out[a] = p[a] * c - p[b] * s;
    out[b] = p[a] * s + p[b] * c;
    out
}

fn quarter_turns(degrees: u32) -> usize {
    ((degrees / 90) % 4) as usize
}

fn turn_x(p: [f32; 3], turns: usize) -> [f32; 3] {
    let (s, c) = [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][turns];
    [p[0], p[1] * c + p[2] * s, -p[1] * s + p[2] * c]
}

fn turn_y(p: [f32; 3], turns: usize) -> [f32; 3] {
    let (s, c) = [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][turns];
    [p[0] * c - p[2] * s, p[1], p[0] * s + p[2] * c]
}

fn turn_model(p: [f32; 3], x: usize, y: usize, about: f32) -> [f32; 3] {
    let centred = [p[0] - about, p[1] - about, p[2] - about];
    let r = turn_y(turn_x(centred, x), y);
    [r[0] + about, r[1] + about, r[2] + about]
}

fn rotate_element_point(rot: &ElementRotation, point: [f32; 3]) -> [f32; 3] {
    let mut rel = [
        point[0] - rot.origin[0],
        point[1] - rot.origin[1],
        point[2] - rot.origin[2],
    ];
    match rot.angles {
        RotationAngles::Single { axis, angle } => {
            rel = rotate_about(axis, angle, rel);
            if rot.rescale {
                let scale = 1.0 / angle.to_radians().cos().abs().max(0.01);
                for (i, value) in rel.iter_mut().enumerate() {
                    if i != axis {
                        *value *= scale;
                    }
                }
            }
        }
        RotationAngles::Euler(angles) => {
            for (axis, &angle) in angles.iter().enumerate() {
                if angle != 0.0 {
                    rel = rotate_about(axis, angle, rel);
                }
            }
        }
    }
    [
        rel[0] + rot.origin[0],
        rel[1] + rot.origin[1],
        rel[2] + rot.origin[2],
    ]
}

fn element_box(element: &Value, variant: &Variant) -> Option<[[f32; 3]; 2]> {
    let (from, to) = (vec3(element.get("from"))?, vec3(element.get("to"))?);
    element.get("faces")?.as_object()?;
    let rotation = element_rotation(element);
    let (turns_x, turns_y) = (quarter_turns(variant.x), quarter_turns(variant.y));
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for corner in 0..8usize {
        let mut point = [0, 1, 2].map(|axis| {
            if corner >> axis & 1 == 1 {
                to[axis]
            } else {
                from[axis]
            }
        });
        if let Some(rot) = &rotation {
            point = rotate_element_point(rot, point);
        }
        point = turn_model(point, turns_x, turns_y, 8.0);
        for axis in 0..3 {
            lo[axis] = lo[axis].min(point[axis]);
            hi[axis] = hi[axis].max(point[axis]);
        }
    }
    Some([lo, hi])
}

fn bake_element(
    element: &Value,
    lookup: &dyn Fn(&str) -> Option<String>,
    variant: &Variant,
    out: &mut Vec<BakedQuad>,
) {
    let (Some(from), Some(to)) = (vec3(element.get("from")), vec3(element.get("to"))) else {
        return;
    };
    let Some(faces) = element.get("faces").and_then(Value::as_object) else {
        return;
    };
    let rotation = element_rotation(element);
    let shade = element
        .get("shade")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let (turns_x, turns_y) = (quarter_turns(variant.x), quarter_turns(variant.y));
    for (name, face) in faces {
        let Some(dir) = Dir::parse(name) else {
            continue;
        };
        let Some(texture) = face.get("texture").and_then(Value::as_str).and_then(lookup) else {
            continue;
        };
        let frame = dir.frame();
        let uv = match face.get("uv").and_then(Value::as_array) {
            Some(list) if list.len() == 4 => {
                let mut uv = [0.0f32; 4];
                for (slot, item) in uv.iter_mut().zip(list) {
                    *slot = item.as_f64().unwrap_or(0.0) as f32;
                }
                uv
            }
            _ => frame.default_uv(from, to),
        };
        let mut corners = [[0.0f32; 3]; 4];
        let ends = [(0, 0), (0, 1), (1, 1), (1, 0)];
        for (corner, (cu, cv)) in corners.iter_mut().zip(ends) {
            let pick = |sign: f32, high: usize| {
                if (sign > 0.0) == (high == 1) { 1 } else { 0 }
            };
            let (iu, iv) = (pick(frame.u.1, cu), pick(frame.v.1, cv));
            corner[frame.fixed] = if frame.at_max {
                to[frame.fixed]
            } else {
                from[frame.fixed]
            };
            corner[frame.u.0] = if iu == 1 {
                to[frame.u.0]
            } else {
                from[frame.u.0]
            };
            corner[frame.v.0] = if iv == 1 {
                to[frame.v.0]
            } else {
                from[frame.v.0]
            };
        }
        let mut normal = dir.normal();
        if let Some(rot) = &rotation {
            match rot.angles {
                RotationAngles::Single { axis, angle } => {
                    for corner in &mut corners {
                        *corner = rotate_element_point(rot, *corner);
                    }
                    normal = rotate_about(axis, angle, normal);
                }
                RotationAngles::Euler(angles) => {
                    for corner in &mut corners {
                        *corner = rotate_element_point(rot, *corner);
                    }
                    for (axis, &angle) in angles.iter().enumerate() {
                        if angle != 0.0 {
                            normal = rotate_about(axis, angle, normal);
                        }
                    }
                }
            }
        }
        let mut final_dir = dir;
        if turns_x != 0 || turns_y != 0 {
            for corner in &mut corners {
                *corner = turn_model(*corner, turns_x, turns_y, 8.0);
            }
            normal = turn_y(turn_x(normal, turns_x), turns_y);
            final_dir = Dir::nearest(normal);
        }
        let mut uvs = [
            [uv[0], uv[1]],
            [uv[0], uv[3]],
            [uv[2], uv[3]],
            [uv[2], uv[1]],
        ];
        if variant.uvlock && rotation.is_none() {
            let locked = final_dir.frame();
            for (uv, corner) in uvs.iter_mut().zip(&corners) {
                *uv = locked.locked_uv(*corner);
            }
        } else {
            let spin = face
                .get("rotation")
                .and_then(Value::as_u64)
                .map_or(0, |d| quarter_turns((d % 360) as u32));
            uvs.rotate_left(spin);
        }
        let cull = face
            .get("cullface")
            .and_then(Value::as_str)
            .and_then(Dir::parse)
            .map(|d| {
                if turns_x == 0 && turns_y == 0 {
                    d
                } else {
                    Dir::nearest(turn_y(turn_x(d.normal(), turns_x), turns_y))
                }
            });
        out.push(BakedQuad {
            positions: corners,
            uvs,
            texture: texture_name(&texture),
            tint_index: face
                .get("tintindex")
                .and_then(Value::as_i64)
                .map_or(-1, |i| i as i32),
            cull,
            shade,
            normal: Dir::nearest(normal),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r##"{
        "textures": {"particle": "#all"},
        "elements": [{
            "from": [0, 0, 0], "to": [16, 8, 16],
            "faces": {
                "down": {"texture": "#all", "cullface": "down"},
                "up": {"texture": "#all"},
                "north": {"texture": "#all", "cullface": "north"}
            }
        }]
    }"##;

    fn reader<'a>(files: &'a [(&'a str, &'a str)]) -> impl FnMut(&str) -> Option<Vec<u8>> + 'a {
        move |path| {
            files
                .iter()
                .find(|(name, _)| path == format!("{MODEL_ROOT}{name}.json"))
                .map(|(_, json)| json.as_bytes().to_vec())
        }
    }

    fn variant(model: &str, x: u32, y: u32, uvlock: bool) -> Variant {
        Variant {
            model: model.to_string(),
            x,
            y,
            uvlock,
        }
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(p, q)| (p - q).abs() < 1e-4)
    }

    #[test]
    fn parses_variants_weighted_lists_and_fallback_keys() {
        let state = Blockstate::parse(
            br##"{"variants": {
                "facing=east": {"model": "a", "y": 90, "uvlock": true},
                "facing=west": [{"model": "b"}, {"model": "c"}],
                "normal": {"model": "d"}
            }}"##,
        )
        .unwrap();
        assert_eq!(
            state.variant("facing=east"),
            Some(&variant("a", 0, 90, true))
        );
        assert_eq!(state.variant("facing=west").unwrap().model, "b");
        assert_eq!(state.variant("facing=up").unwrap().model, "d");
        assert!(Blockstate::parse(b"{}").is_none());
    }

    #[test]
    fn parent_chain_resolves_texture_variables() {
        let files = [
            ("block/slab", BASE),
            (
                "block/stone_slab",
                r##"{"parent": "block/slab", "textures": {"all": "blocks/stone"}}"##,
            ),
        ];
        let model = bake(&mut reader(&files), &variant("stone_slab", 0, 0, false)).unwrap();
        assert_eq!(model.quads.len(), 3);
        assert!(model.ambient_occlusion);
        assert!(model.quads.iter().all(|q| q.texture == "stone"));
        assert_eq!(model.particle.as_deref(), Some("stone"));
        let up = model.quads.iter().find(|q| q.normal == Dir::Up).unwrap();
        assert!(up.positions.iter().all(|p| p[1] == 8.0));
        assert_eq!(up.cull, None);
        let down = model.quads.iter().find(|q| q.normal == Dir::Down).unwrap();
        assert_eq!(down.cull, Some(Dir::Down));
    }

    #[test]
    fn element_boxes_follow_turns_and_element_rotation() {
        let stairs = r##"{"textures": {"t": "blocks/x"}, "elements": [
            {"from": [0, 0, 0], "to": [16, 8, 16], "faces": {"up": {"texture": "#t"}}},
            {"from": [8, 8, 0], "to": [16, 16, 16], "faces": {"up": {"texture": "#t"}}}
        ]}"##;
        let cross = r##"{"textures": {"t": "blocks/x"}, "elements": [
            {"from": [0, 0, 8], "to": [16, 16, 8], "rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45},
             "faces": {"north": {"texture": "#t"}}}
        ]}"##;
        let files = [("block/stairs", stairs), ("block/cross", cross)];
        let model = bake(&mut reader(&files), &variant("stairs", 0, 0, false)).unwrap();
        assert_eq!(
            model.boxes,
            vec![
                [[0.0, 0.0, 0.0], [16.0, 8.0, 16.0]],
                [[8.0, 8.0, 0.0], [16.0, 16.0, 16.0]]
            ]
        );
        let turned = bake(&mut reader(&files), &variant("stairs", 0, 180, false)).unwrap();
        assert!(close(turned.boxes[1][0], [0.0, 8.0, 0.0]));
        assert!(close(turned.boxes[1][1], [8.0, 16.0, 16.0]));
        let plane = bake(&mut reader(&files), &variant("cross", 0, 0, false)).unwrap();
        let half = 8.0 * std::f32::consts::FRAC_1_SQRT_2;
        assert!(close(plane.boxes[0][0], [8.0 - half, 0.0, 8.0 - half]));
        assert!(close(plane.boxes[0][1], [8.0 + half, 16.0, 8.0 + half]));
    }

    #[test]
    fn unresolved_texture_variable_drops_the_face() {
        let files = [("block/slab", BASE)];
        let model = bake(&mut reader(&files), &variant("slab", 0, 0, false)).unwrap();
        assert!(model.quads.is_empty());
        assert_eq!(model.particle, None);
    }

    #[test]
    fn default_uv_follows_the_element_extent() {
        let json = r##"{"textures": {"t": "blocks/x"}, "elements": [{
            "from": [4, 2, 6], "to": [12, 10, 14],
            "faces": {"north": {"texture": "#t"}, "up": {"texture": "#t"}, "east": {"texture": "#t"}}
        }]}"##;
        let files = [("block/m", json)];
        let model = bake(&mut reader(&files), &variant("m", 0, 0, false)).unwrap();
        let find = |d: Dir| model.quads.iter().find(|q| q.normal == d).unwrap();
        assert_eq!(find(Dir::North).uvs[0], [4.0, 6.0]);
        assert_eq!(find(Dir::North).uvs[2], [12.0, 14.0]);
        assert_eq!(find(Dir::Up).uvs[0], [4.0, 6.0]);
        assert_eq!(find(Dir::Up).uvs[2], [12.0, 14.0]);
        assert_eq!(find(Dir::East).uvs[0], [2.0, 6.0]);
        assert_eq!(find(Dir::East).uvs[2], [10.0, 14.0]);
    }

    #[test]
    fn quads_wind_counter_clockwise_seen_from_outside() {
        let files = [(
            "block/m",
            r##"{"textures": {"t": "x"}, "elements": [{
            "from": [0, 0, 0], "to": [16, 16, 16],
            "faces": {"up": {"texture": "#t"}, "down": {"texture": "#t"}, "north": {"texture": "#t"},
                      "south": {"texture": "#t"}, "east": {"texture": "#t"}, "west": {"texture": "#t"}}
        }]}"##,
        )];
        let model = bake(&mut reader(&files), &variant("m", 0, 0, false)).unwrap();
        assert_eq!(model.quads.len(), 6);
        for quad in &model.quads {
            let [a, b, c, _] = quad.positions;
            let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let e2 = [c[0] - b[0], c[1] - b[1], c[2] - b[2]];
            let cross = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            assert!(
                close(cross.map(|v| v / 256.0), quad.normal.normal()),
                "{:?}",
                quad.normal
            );
        }
    }

    #[test]
    fn model_rotation_turns_positions_and_cull_faces() {
        let files = [
            ("block/slab", BASE),
            (
                "block/s",
                r##"{"parent": "block/slab", "textures": {"all": "s"}}"##,
            ),
        ];
        let turned = bake(&mut reader(&files), &variant("s", 0, 90, false)).unwrap();
        let north = turned
            .quads
            .iter()
            .find(|q| q.cull == Some(Dir::East))
            .unwrap();
        assert_eq!(north.normal, Dir::East);
        assert!(north.positions.iter().all(|p| p[0] == 16.0));
        let flipped = bake(&mut reader(&files), &variant("s", 180, 0, false)).unwrap();
        let down = flipped
            .quads
            .iter()
            .find(|q| q.cull == Some(Dir::Up))
            .unwrap();
        assert!(down.positions.iter().all(|p| (p[1] - 16.0).abs() < 1e-4));
        let x90 = bake(&mut reader(&files), &variant("s", 90, 0, false)).unwrap();
        assert!(x90.quads.iter().any(|q| q.cull == Some(Dir::South)));
    }

    #[test]
    fn uvlock_keeps_the_texture_aligned_with_the_world() {
        let files = [
            ("block/slab", BASE),
            (
                "block/s",
                r##"{"parent": "block/slab", "textures": {"all": "s"}}"##,
            ),
        ];
        let locked = bake(&mut reader(&files), &variant("s", 0, 90, true)).unwrap();
        let up = locked.quads.iter().find(|q| q.normal == Dir::Up).unwrap();
        for (uv, p) in up.uvs.iter().zip(up.positions) {
            assert!((uv[0] - p[0]).abs() < 1e-4 && (uv[1] - p[2]).abs() < 1e-4);
        }
        let free = bake(&mut reader(&files), &variant("s", 0, 90, false)).unwrap();
        let up = free.quads.iter().find(|q| q.normal == Dir::Up).unwrap();
        assert_eq!(up.uvs[0], [0.0, 0.0]);
        assert_eq!(up.uvs[2], [16.0, 16.0]);
    }

    #[test]
    fn element_rotation_tilts_the_top_towards_positive_x() {
        let json = r##"{"textures": {"t": "x"}, "elements": [{
            "from": [-1, 0, 7], "to": [1, 16, 9],
            "rotation": {"origin": [0, 0, 8], "axis": "z", "angle": -22.5},
            "shade": false,
            "faces": {"up": {"texture": "#t"}, "east": {"texture": "#t", "tintindex": 0}}
        }]}"##;
        let files = [("block/m", json)];
        let model = bake(&mut reader(&files), &variant("m", 0, 0, false)).unwrap();
        let up = model.quads.iter().find(|q| q.normal == Dir::Up).unwrap();
        assert!(up.positions.iter().all(|p| p[0] > 4.0 && p[0] < 7.5));
        assert!(!up.shade);
        let east = model.quads.iter().find(|q| q.tint_index == 0).unwrap();
        assert_eq!(east.normal, Dir::East);
    }

    #[test]
    fn rescale_stretches_the_rotated_element() {
        let json = r##"{"textures": {"t": "x"}, "elements": [{
            "from": [0, 0, 0], "to": [16, 16, 0],
            "rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45, "rescale": true},
            "faces": {"north": {"texture": "#t"}}
        }]}"##;
        let files = [("block/m", json)];
        let model = bake(&mut reader(&files), &variant("m", 0, 0, false)).unwrap();
        let xs: Vec<f32> = model.quads[0].positions.iter().map(|p| p[0]).collect();
        let span = xs.iter().cloned().fold(f32::MIN, f32::max)
            - xs.iter().cloned().fold(f32::MAX, f32::min);
        assert!((span - 16.0).abs() < 1e-3, "{span}");
    }

    #[test]
    fn missing_model_files_give_none() {
        assert!(bake(&mut reader(&[]), &variant("nope", 0, 0, false)).is_none());
    }

    #[test]
    fn namespaced_models_textures_and_unordered_variants_resolve() {
        let files = [
            (
                "block/cube",
                r##"{
                    "textures": {"particle": "#all"},
                    "elements": [{
                        "from": [0, 0, 0], "to": [16, 16, 16],
                        "faces": {"up": {"texture": "#all", "cullface": "up"}}
                    }]
                }"##,
            ),
            (
                "block/stone",
                r##"{"parent": "minecraft:block/cube", "textures": {"all": "minecraft:block/stone"}}"##,
            ),
            (
                "block/chest",
                r##"{"parent": "minecraft:builtin/entity", "textures": {"particle": "minecraft:block/oak_planks"}}"##,
            ),
        ];
        let state = Blockstate::parse(
            br#"{"variants": {
                "waterlogged=false,facing=north": {"model": "minecraft:block/stone", "y": 90},
                "": {"model": "minecraft:block/chest"}
            }}"#,
        )
        .unwrap();
        let resolved = state.resolve(&[("facing", "north"), ("waterlogged", "false")]);
        assert_eq!(resolved.len(), 1);
        let baked = bake(&mut reader(&files), resolved[0]).unwrap();
        assert_eq!(baked.quads.len(), 1);
        assert_eq!(baked.quads[0].texture, "stone");
        assert_eq!(baked.particle.as_deref(), Some("stone"));

        let fallback = state.resolve(&[("facing", "south"), ("waterlogged", "true")]);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].model, "minecraft:block/chest");
        assert!(bake(&mut reader(&files), fallback[0]).is_none());
    }

    #[test]
    fn multipart_blockstates_match_conditions_and_merge_quads() {
        let files = [
            (
                "block/post",
                r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [{
                    "from": [6, 0, 6], "to": [10, 16, 10],
                    "faces": {"up": {"texture": "#t"}}
                }]}"##,
            ),
            (
                "block/side",
                r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [{
                    "from": [7, 6, 0], "to": [9, 15, 6],
                    "faces": {"up": {"texture": "#t"}}
                }]}"##,
            ),
        ];
        let state = Blockstate::parse(
            br#"{
                "multipart": [
                    {"apply": {"model": "minecraft:block/post"}},
                    {"when": {"north": true}, "apply": {"model": "minecraft:block/side", "uvlock": true}},
                    {"when": {"OR": [{"east": "low|tall"}, {"AND": [{"west": "true"}, {"up": "false"}]}]}, "apply": [{"model": "minecraft:block/side", "y": 90}]}
                ]
            }"#,
        )
        .unwrap();
        assert!(state.variant("").is_none());

        let only_post = state.resolve(&[
            ("north", "false"),
            ("east", "none"),
            ("west", "false"),
            ("up", "true"),
        ]);
        assert_eq!(only_post.len(), 1);
        assert_eq!(only_post[0].model, "minecraft:block/post");

        let post_and_two = state.resolve(&[
            ("north", "true"),
            ("east", "tall"),
            ("west", "false"),
            ("up", "true"),
        ]);
        assert_eq!(post_and_two.len(), 3);
        let merged = bake_variants(&mut reader(&files), &post_and_two).unwrap();
        assert_eq!(merged.quads.len(), 3);
        assert_eq!(merged.quads[0].texture, "oak_planks");
    }

    #[test]
    fn a_list_offers_its_models_with_their_weights() {
        let state = Blockstate::parse(
            br#"{"variants": {"": [{"model": "a"}, {"model": "b", "y": 90, "weight": 3}]}}"#,
        )
        .unwrap();
        assert_eq!(state.resolve(&[])[0].model, "a");
        let parts = state.choices(&[]).unwrap();
        let listed: Vec<_> = parts[0]
            .iter()
            .map(|(w, v)| (*w, v.model.as_str()))
            .collect();
        assert_eq!(listed, [(1, "a"), (3, "b")]);
        let plain = Blockstate::parse(br#"{"variants": {"": {"model": "a"}}}"#).unwrap();
        assert!(plain.choices(&[]).is_none());
        let multipart = Blockstate::parse(
            br#"{"multipart": [{"apply": [{"model": "a"}, {"model": "b"}]}, {"apply": {"model": "c"}}]}"#,
        )
        .unwrap();
        assert!(multipart.is_multipart());
        let parts = multipart.choices(&[]).unwrap();
        assert_eq!([parts[0].len(), parts[1].len()], [2, 1]);
    }
}
