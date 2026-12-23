//! Model cosmetics: Bedrock geometry (`minecraft:geometry`, format 1.12.0 and later, as Blockbench exports it) baked
//! into quads once per item.
//!
//! Geometry space is the Bedrock player's: y up, feet at y = 0, the head cube at y = 24..32, the front at -z. The
//! player's right side is -x, the way the standard Bedrock player has its right arm at x = -5. A cube with
//! `uv: [0, 0]` shows the same texture faces as the player's own head box. Bones keep their pivot and rotation; the
//! rotation is applied about the pivot, bones nest through `parent`, and the whole chain is baked here, so drawing
//! needs no skeleton of its own. Quads are stored in the player's body space (pixels, y down, origin at the neck)
//! and each one names the player part it follows.
//!
//! An optional `mako_animation` object next to `minecraft:geometry` makes the model move and glow
//! (`cosmetic_animation`). Blockbench and older clients do not know it.

use std::collections::HashMap;

use glam::{Mat4, Vec3};
use serde::Deserialize;

use crate::cosmetic_animation::Animation;
use crate::player_model::{PartKind, SkinBox, box_faces};

pub const MAX_JSON_BYTES: usize = 256 * 1024;
pub const MAX_BONES: usize = 64;
pub const MAX_CUBES: usize = 256;
pub const MAX_DEPTH: usize = 8;
pub const MAX_TEXTURE_SIDE: u32 = 64;
const MAX_NAME: usize = 64;
const MAX_COORD: f32 = 512.0;
const MAX_SIZE: f32 = 256.0;
const MAX_INFLATE: f32 = 32.0;
const MAX_ANGLE: f32 = 720.0;
const NECK: f32 = 24.0;
const UV_SLACK: f32 = 0.001;
const FACES: usize = 6;
const SPARK_WHITE: Vec3 = Vec3::new(1.0, 0.95, 0.8);
const SPARK_WHITENESS: f32 = 0.5;
const SPARK_OPAQUE: u8 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Attach {
    Head,
    Body,
    Back,
    LeftShoulder,
    RightShoulder,
    Waist,
    Feet,
}

impl Attach {
    pub const ALL: [Attach; 7] = [
        Attach::Head,
        Attach::Body,
        Attach::Back,
        Attach::LeftShoulder,
        Attach::RightShoulder,
        Attach::Waist,
        Attach::Feet,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|attach| attach.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Attach::Head => "head",
            Attach::Body => "body",
            Attach::Back => "back",
            Attach::LeftShoulder => "left_shoulder",
            Attach::RightShoulder => "right_shoulder",
            Attach::Waist => "waist",
            Attach::Feet => "feet",
        }
    }

    /// The armour slot (boots 0, leggings 1, chestplate 2, helmet 3) whose piece hides the cosmetic by default.
    pub fn armour_slot(self) -> Option<usize> {
        match self {
            Attach::Head => Some(3),
            Attach::Body => Some(2),
            Attach::Feet => Some(0),
            Attach::Back | Attach::LeftShoulder | Attach::RightShoulder | Attach::Waist => None,
        }
    }

    fn part(self) -> PartKind {
        match self {
            Attach::Head => PartKind::Head,
            Attach::Body | Attach::Back | Attach::Waist => PartKind::Body,
            Attach::LeftShoulder => PartKind::LeftArm,
            Attach::RightShoulder => PartKind::RightArm,
            Attach::Feet => PartKind::LeftLeg,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    #[error("the geometry is not valid JSON: {0}")]
    Json(String),
    #[error("{0}")]
    Invalid(String),
}

fn bad<T>(message: impl Into<String>) -> Result<T, ModelError> {
    Err(ModelError::Invalid(message.into()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelQuad {
    pub part: PartKind,
    pub corners: [Vec3; 4],
    pub normal: Vec3,
    pub uv: [[f32; 2]; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct CosmeticModel {
    attach: Attach,
    quads: Box<[ModelQuad]>,
    parts: u8,
    bounds: (Vec3, Vec3),
    texture: (u32, u32),
    animation: Option<Animation>,
    spark: Vec3,
}

#[derive(Deserialize)]
struct File {
    format_version: String,
    #[serde(rename = "minecraft:geometry")]
    geometry: Vec<Geometry>,
    #[serde(default, rename = "mako_animation")]
    animation: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Geometry {
    description: Description,
    #[serde(default)]
    bones: Vec<Bone>,
}

#[derive(Deserialize)]
struct Description {
    texture_width: f64,
    texture_height: f64,
}

#[derive(Deserialize)]
struct Bone {
    name: String,
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    pivot: [f32; 3],
    #[serde(default)]
    rotation: [f32; 3],
    #[serde(default)]
    mirror: bool,
    #[serde(default)]
    inflate: f32,
    #[serde(default)]
    cubes: Vec<Cube>,
}

#[derive(Deserialize)]
struct Cube {
    origin: [f32; 3],
    size: [f32; 3],
    #[serde(default)]
    pivot: [f32; 3],
    #[serde(default)]
    rotation: [f32; 3],
    #[serde(default)]
    uv: Option<UvSpec>,
    #[serde(default)]
    inflate: Option<f32>,
    #[serde(default)]
    mirror: Option<bool>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum UvSpec {
    Box([f32; 2]),
    Faces(FaceSpecs),
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FaceSpecs {
    north: Option<FaceUv>,
    south: Option<FaceUv>,
    west: Option<FaceUv>,
    east: Option<FaceUv>,
    up: Option<FaceUv>,
    down: Option<FaceUv>,
}

#[derive(Deserialize)]
struct FaceUv {
    uv: [f32; 2],
    #[serde(default)]
    uv_size: Option<[f32; 2]>,
}

impl FaceSpecs {
    fn in_face_order(&self) -> [Option<&FaceUv>; FACES] {
        [
            self.north.as_ref(),
            self.south.as_ref(),
            self.west.as_ref(),
            self.east.as_ref(),
            self.up.as_ref(),
            self.down.as_ref(),
        ]
    }
}

fn format_ok(version: &str) -> bool {
    let mut parts = version.split('.');
    let number = |part: Option<&str>| part.and_then(|p| p.parse::<u32>().ok());
    match (number(parts.next()), number(parts.next())) {
        (Some(major), Some(minor)) => major > 1 || (major == 1 && minor >= 12),
        _ => false,
    }
}

fn numbers(values: &[f32], limit: f32, what: &str) -> Result<(), ModelError> {
    if values.iter().all(|v| v.is_finite() && v.abs() <= limit) {
        Ok(())
    } else {
        bad(format!(
            "{what} must be numbers between -{limit} and {limit}"
        ))
    }
}

fn texture_side(value: f64) -> Option<u32> {
    let valid = value.fract() == 0.0 && (1.0..=f64::from(MAX_TEXTURE_SIDE)).contains(&value);
    valid.then_some(value as u32)
}

fn point(file: [f32; 3]) -> Vec3 {
    Vec3::new(file[0], NECK - file[1], file[2])
}

fn about(pivot: [f32; 3], rotation: [f32; 3]) -> Mat4 {
    if rotation == [0.0; 3] {
        return Mat4::IDENTITY;
    }
    let pivot = point(pivot);
    let [x, y, z] = rotation.map(f32::to_radians);
    Mat4::from_translation(pivot)
        * Mat4::from_rotation_z(-z)
        * Mat4::from_rotation_y(y)
        * Mat4::from_rotation_x(-x)
        * Mat4::from_translation(-pivot)
}

fn rect_inside(rect: [f32; 4], texture: (u32, u32)) -> bool {
    let [u0, v0, u1, v1] = rect;
    let (width, height) = (texture.0 as f32 + UV_SLACK, texture.1 as f32 + UV_SLACK);
    u0.min(u1) >= -UV_SLACK
        && v0.min(v1) >= -UV_SLACK
        && u0.max(u1) <= width
        && v0.max(v1) <= height
}

impl CosmeticModel {
    /// Reads Bedrock geometry JSON for an item worn at `attach`. `texture` is the item's PNG size, which the
    /// geometry's `texture_width` and `texture_height` must repeat.
    pub fn parse(bytes: &[u8], attach: Attach, texture: (u32, u32)) -> Result<Self, ModelError> {
        if bytes.len() > MAX_JSON_BYTES {
            return bad(format!(
                "the geometry is larger than {MAX_JSON_BYTES} bytes"
            ));
        }
        let sides = 1..=MAX_TEXTURE_SIDE;
        if !sides.contains(&texture.0) || !sides.contains(&texture.1) {
            return bad(format!(
                "the texture must be at most {MAX_TEXTURE_SIDE} x {MAX_TEXTURE_SIDE} pixels"
            ));
        }
        let file: File =
            serde_json::from_slice(bytes).map_err(|error| ModelError::Json(error.to_string()))?;
        if !format_ok(&file.format_version) {
            return bad(format!(
                "format_version {} is older than 1.12.0",
                file.format_version
            ));
        }
        let Some(geometry) = file.geometry.into_iter().next() else {
            return bad("minecraft:geometry has no geometry");
        };
        let declared = (
            texture_side(geometry.description.texture_width),
            texture_side(geometry.description.texture_height),
        );
        if declared != (Some(texture.0), Some(texture.1)) {
            return bad(format!(
                "texture_width and texture_height must be {} and {}, the size of the texture",
                texture.0, texture.1
            ));
        }
        let bones = geometry.bones;
        if bones.len() > MAX_BONES {
            return bad(format!("more than {MAX_BONES} bones"));
        }
        let cubes: usize = bones.iter().map(|bone| bone.cubes.len()).sum();
        if cubes > MAX_CUBES {
            return bad(format!("more than {MAX_CUBES} cubes"));
        }
        let worlds = bone_matrices(&bones)?;
        let mut quads = Vec::new();
        for (bone, world) in bones.iter().zip(&worlds) {
            for cube in &bone.cubes {
                cube_quads(bone, cube, *world, attach, texture, &mut quads)?;
            }
        }
        if quads.is_empty() {
            return bad("the geometry has no faces");
        }
        let mut parts = 0;
        let mut low = Vec3::splat(f32::MAX);
        let mut high = Vec3::splat(f32::MIN);
        for quad in &quads {
            parts |= 1 << quad.part as u8;
            for corner in quad.corners {
                low = low.min(corner);
                high = high.max(corner);
            }
        }
        Ok(Self {
            attach,
            quads: quads.into_boxed_slice(),
            parts,
            bounds: (low, high),
            texture,
            animation: file.animation.as_ref().and_then(Animation::from_value),
            spark: SPARK_WHITE,
        })
    }

    /// The colour of the model's sparkles.
    pub fn spark(&self) -> Vec3 {
        self.spark
    }

    /// Takes the sparkle colour from the brightest texel the model shows, paled towards warm white so that a dark
    /// texture still sparks. `rgba` is the model's texture.
    pub fn tint_sparks(&mut self, rgba: &[u8]) {
        let (width, height) = self.texture;
        let mut best = Vec3::ZERO;
        for quad in &self.quads {
            let low = quad.uv.iter().fold([f32::MAX; 2], |low, at| {
                [low[0].min(at[0]), low[1].min(at[1])]
            });
            let high = quad.uv.iter().fold([0.0f32; 2], |high, at| {
                [high[0].max(at[0]), high[1].max(at[1])]
            });
            for y in low[1] as u32..(high[1].ceil() as u32).min(height) {
                for x in low[0] as u32..(high[0].ceil() as u32).min(width) {
                    let at = ((y * width + x) * 4) as usize;
                    let Some(&[r, g, b, a]) = rgba.get(at..at + 4) else {
                        continue;
                    };
                    let colour = Vec3::new(f32::from(r), f32::from(g), f32::from(b)) / 255.0;
                    if a >= SPARK_OPAQUE && colour.element_sum() > best.element_sum() {
                        best = colour;
                    }
                }
            }
        }
        self.spark = if best.max_element() > 0.0 {
            let pale = (best / best.max_element()).lerp(SPARK_WHITE, SPARK_WHITENESS);
            pale / pale.max_element()
        } else {
            SPARK_WHITE
        };
    }

    pub fn animation(&self) -> Option<&Animation> {
        self.animation.as_ref()
    }

    /// Gives the model an animation unless its file already brings one.
    pub fn animate_by_default(&mut self, animation: Animation) {
        self.animation.get_or_insert(animation);
    }

    /// The point an animation turns and tilts the model about: on the head's axis for a head item, else the middle
    /// of the model.
    pub fn pivot(&self) -> Vec3 {
        let centre = (self.bounds.0 + self.bounds.1) * 0.5;
        match self.attach {
            Attach::Head => Vec3::new(0.0, centre.y, 0.0),
            _ => centre,
        }
    }

    pub fn attach(&self) -> Attach {
        self.attach
    }

    pub fn quads(&self) -> &[ModelQuad] {
        &self.quads
    }

    pub fn follows(&self, part: PartKind) -> bool {
        self.parts & (1 << part as u8) != 0
    }

    /// The corners of the box around the model, in pixels of the player's body space (y down, origin at the neck).
    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.bounds
    }

    pub fn texture_size(&self) -> (u32, u32) {
        self.texture
    }
}

fn bone_matrices(bones: &[Bone]) -> Result<Vec<Mat4>, ModelError> {
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (at, bone) in bones.iter().enumerate() {
        let named = !bone.name.is_empty()
            && bone.name.chars().count() <= MAX_NAME
            && !bone.name.chars().any(char::is_control);
        if !named {
            return bad(format!("a bone name must be 1 to {MAX_NAME} characters"));
        }
        if index.insert(bone.name.as_str(), at).is_some() {
            return bad(format!("two bones are named {}", bone.name));
        }
        numbers(&bone.pivot, MAX_COORD, "a bone pivot")?;
        numbers(&bone.rotation, MAX_ANGLE, "a bone rotation")?;
    }
    let mut parents = Vec::with_capacity(bones.len());
    for bone in bones {
        let parent = match bone.parent.as_deref() {
            None => None,
            Some(name) => match index.get(name) {
                Some(&at) => Some(at),
                None => return bad(format!("bone {} has the unknown parent {name}", bone.name)),
            },
        };
        parents.push(parent);
    }
    let mut worlds = Vec::with_capacity(bones.len());
    for start in 0..bones.len() {
        let mut chain = Vec::with_capacity(MAX_DEPTH);
        let mut at = Some(start);
        while let Some(bone) = at {
            if chain.len() >= MAX_DEPTH {
                return bad(format!(
                    "bones nest deeper than {MAX_DEPTH} levels, or loop (bone {})",
                    bones[start].name
                ));
            }
            chain.push(bone);
            at = parents[bone];
        }
        let mut world = Mat4::IDENTITY;
        for &bone in chain.iter().rev() {
            world *= about(bones[bone].pivot, bones[bone].rotation);
        }
        worlds.push(world);
    }
    Ok(worlds)
}

fn cube_quads(
    bone: &Bone,
    cube: &Cube,
    world: Mat4,
    attach: Attach,
    texture: (u32, u32),
    quads: &mut Vec<ModelQuad>,
) -> Result<(), ModelError> {
    numbers(&cube.origin, MAX_COORD, "a cube origin")?;
    numbers(&cube.size, MAX_SIZE, "a cube size")?;
    numbers(&cube.pivot, MAX_COORD, "a cube pivot")?;
    numbers(&cube.rotation, MAX_ANGLE, "a cube rotation")?;
    if cube.size.iter().any(|side| *side < 0.0) {
        return bad("a cube size cannot be negative");
    }
    let inflate = cube.inflate.unwrap_or(bone.inflate);
    numbers(&[inflate], MAX_INFLATE, "a cube inflate")?;
    let mirror = cube.mirror.unwrap_or(bone.mirror);
    let [width, height, depth] = cube.size;
    let part = match attach {
        Attach::Feet if cube.origin[0] + width / 2.0 < 0.0 => PartKind::RightLeg,
        other => other.part(),
    };
    let (u, v) = match &cube.uv {
        Some(UvSpec::Box([u, v])) => (*u, *v),
        Some(UvSpec::Faces(_)) => (0.0, 0.0),
        None => return bad("a cube has no uv"),
    };
    let faces = box_faces(&SkinBox {
        part,
        uv: [u, v],
        origin: Vec3::new(
            cube.origin[0],
            NECK - cube.origin[1] - height,
            cube.origin[2],
        ),
        size: Vec3::new(width, height, depth),
        inflate,
        outer: false,
        mirror,
    });
    let matrix = world * about(cube.pivot, cube.rotation);
    match &cube.uv {
        Some(UvSpec::Box(_)) => {
            let extent = [u, v, u + 2.0 * (depth + width), v + depth + height];
            if !rect_inside(extent, texture) || numbers(&[u, v], MAX_COORD, "uv").is_err() {
                return bad("a cube's box uv reaches outside the texture");
            }
            for face in &faces {
                let [u0, v0, u1, v1] = face.uv;
                let uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
                quads.push(baked(part, face.corners, face.normal, uv, matrix));
            }
        }
        Some(UvSpec::Faces(specs)) => {
            let natural = [
                [width, height],
                [width, height],
                [depth, height],
                [depth, height],
                [width, depth],
                [width, depth],
            ];
            for ((face, spec), natural) in faces.iter().zip(specs.in_face_order()).zip(natural) {
                let Some(spec) = spec else { continue };
                let [du, dv] = spec.uv_size.unwrap_or(natural);
                let rect = [spec.uv[0], spec.uv[1], spec.uv[0] + du, spec.uv[1] + dv];
                if !rect.iter().all(|value| value.is_finite()) || !rect_inside(rect, texture) {
                    return bad("a cube's face uv reaches outside the texture");
                }
                let [u0, v0, u1, v1] = rect;
                let uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
                quads.push(baked(part, face.corners, face.normal, uv, matrix));
            }
        }
        None => {}
    }
    Ok(())
}

fn baked(
    part: PartKind,
    corners: [Vec3; 4],
    normal: Vec3,
    uv: [[f32; 2]; 4],
    matrix: Mat4,
) -> ModelQuad {
    ModelQuad {
        part,
        corners: corners.map(|corner| matrix.transform_point3(corner)),
        normal: matrix.transform_vector3(normal).normalize_or_zero(),
        uv,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn geometry(texture: u32, bones: &str) -> String {
        format!(
            r#"{{"format_version":"1.12.0","minecraft:geometry":[{{"description":{{"identifier":"geometry.test","texture_width":{texture},"texture_height":{texture}}},"bones":[{bones}]}}]}}"#
        )
    }

    fn bone(name: &str, parent: Option<&str>, extra: &str, cubes: &str) -> String {
        let parent = parent.map_or(String::new(), |p| format!(r#""parent":"{p}","#));
        format!(r#"{{"name":"{name}",{parent}{extra}"cubes":[{cubes}]}}"#)
    }

    #[test]
    fn sparks_take_a_bright_colour_from_any_texture() {
        let text = geometry(32, &bone("hat", None, "", BRIM));
        let mut model = parse(&text, Attach::Head).unwrap();
        let filled = |colour: [u8; 4]| colour.repeat(32 * 32);
        for colour in [[0, 0, 0, 255], [0, 0, 40, 255], [90, 50, 0, 255], [0; 4]] {
            model.tint_sparks(&filled(colour));
            assert!(model.spark().max_element() > 0.9, "{colour:?}");
            assert!(model.spark().element_sum() > 1.6, "{colour:?}");
        }
        let mut texture = filled([90, 50, 0, 255]);
        let lit = (8 * 32 + 9) * 4;
        texture[lit..lit + 4].copy_from_slice(&[255, 250, 200, 255]);
        model.tint_sparks(&texture);
        assert!(model.spark().y > 0.9, "{}", model.spark());
        model.tint_sparks(&[]);
        assert_eq!(model.spark(), SPARK_WHITE);
    }

    const BRIM: &str = r#"{"origin":[-4,32,-4],"size":[8,2,8],"uv":[0,0]}"#;

    fn parse(text: &str, attach: Attach) -> Result<CosmeticModel, ModelError> {
        CosmeticModel::parse(text.as_bytes(), attach, (32, 32))
    }

    fn near(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1e-3
    }

    #[test]
    fn a_hat_cube_lands_above_the_neck_in_body_space() {
        let text = geometry(32, &bone("hat", None, "", BRIM));
        let model = parse(&text, Attach::Head).unwrap();
        assert_eq!(model.quads().len(), 6);
        assert_eq!(
            model.bounds(),
            (Vec3::new(-4.0, -10.0, -4.0), Vec3::new(4.0, -8.0, 4.0))
        );
        assert!(model.follows(PartKind::Head) && !model.follows(PartKind::Body));
        assert_eq!(model.attach(), Attach::Head);
        assert_eq!(model.texture_size(), (32, 32));
    }

    #[test]
    fn inflate_grows_every_side() {
        let cube = r#"{"origin":[-4,32,-4],"size":[8,2,8],"uv":[0,0],"inflate":0.5}"#;
        let model = parse(&geometry(32, &bone("hat", None, "", cube)), Attach::Head).unwrap();
        assert_eq!(
            model.bounds(),
            (Vec3::new(-4.5, -10.5, -4.5), Vec3::new(4.5, -7.5, 4.5))
        );
    }

    #[test]
    fn bone_rotation_turns_the_cubes_about_the_pivot() {
        let cube = r#"{"origin":[-4,24,-1],"size":[8,1,2],"uv":[0,0]}"#;
        let extra = r#""pivot":[0,24,0],"rotation":[0,90,0],"#;
        let model = parse(&geometry(32, &bone("hat", None, extra, cube)), Attach::Head).unwrap();
        let (low, high) = model.bounds();
        assert!(near(low, Vec3::new(-1.0, -1.0, -4.0)), "{low}");
        assert!(near(high, Vec3::new(1.0, 0.0, 4.0)), "{high}");
    }

    #[test]
    fn child_bones_follow_their_parent() {
        let cube = r#"{"origin":[-4,24,-1],"size":[8,1,2],"uv":[0,0]}"#;
        let turned = bone("a", None, r#""pivot":[0,24,0],"rotation":[0,90,0],"#, "");
        let child = bone("b", Some("a"), "", cube);
        let model = parse(&geometry(32, &format!("{turned},{child}")), Attach::Head).unwrap();
        let (low, high) = model.bounds();
        assert!(near(low, Vec3::new(-1.0, -1.0, -4.0)), "{low}");
        assert!(near(high, Vec3::new(1.0, 0.0, 4.0)), "{high}");
    }

    #[test]
    fn per_face_uv_draws_only_the_listed_faces() {
        let cube =
            r#"{"origin":[-4,32,-4],"size":[8,2,8],"uv":{"north":{"uv":[1,2],"uv_size":[8,2]}}}"#;
        let model = parse(&geometry(32, &bone("hat", None, "", cube)), Attach::Head).unwrap();
        let [quad] = model.quads() else {
            panic!("expected one face");
        };
        assert_eq!(quad.normal, Vec3::NEG_Z);
        assert_eq!(quad.uv, [[1.0, 2.0], [9.0, 2.0], [9.0, 4.0], [1.0, 4.0]]);
    }

    #[test]
    fn feet_split_between_the_legs_by_side() {
        let cubes = r#"{"origin":[-3,0,-2],"size":[2,2,4],"uv":[0,0]},{"origin":[1,0,-2],"size":[2,2,4],"uv":[0,0]}"#;
        let model = parse(&geometry(32, &bone("boots", None, "", cubes)), Attach::Feet).unwrap();
        assert!(model.follows(PartKind::RightLeg) && model.follows(PartKind::LeftLeg));
        let right = model
            .quads()
            .iter()
            .filter(|q| q.part == PartKind::RightLeg)
            .count();
        assert_eq!(right, 6);
        assert_eq!(model.quads().len(), 12);
    }

    #[test]
    fn attach_points_follow_the_matching_parts() {
        let text = geometry(32, &bone("x", None, "", BRIM));
        for (attach, part) in [
            (Attach::Head, PartKind::Head),
            (Attach::Body, PartKind::Body),
            (Attach::Back, PartKind::Body),
            (Attach::Waist, PartKind::Body),
            (Attach::LeftShoulder, PartKind::LeftArm),
            (Attach::RightShoulder, PartKind::RightArm),
        ] {
            assert!(parse(&text, attach).unwrap().follows(part), "{attach:?}");
        }
        for attach in Attach::ALL {
            assert_eq!(Attach::from_name(attach.name()), Some(attach));
        }
        assert_eq!(Attach::from_name("hand"), None);
    }

    #[test]
    fn broken_geometry_is_refused() {
        let ok = geometry(32, &bone("hat", None, "", BRIM));
        assert!(parse(&ok, Attach::Head).is_ok());
        let wrong_texture = CosmeticModel::parse(ok.as_bytes(), Attach::Head, (64, 64));
        assert!(wrong_texture.is_err());
        let huge = CosmeticModel::parse(ok.as_bytes(), Attach::Head, (128, 128));
        assert!(huge.is_err());
        assert!(parse("not json", Attach::Head).is_err());
        assert!(parse(&ok.replace("1.12.0", "1.8.0"), Attach::Head).is_err());
        assert!(parse(&ok.replace("1.12.0", "1.21.0"), Attach::Head).is_ok());
        assert!(parse(&geometry(32, ""), Attach::Head).is_err());
        let outside = BRIM.replace("[0,0]", "[20,0]");
        assert!(parse(&geometry(32, &bone("a", None, "", &outside)), Attach::Head).is_err());
        let negative = BRIM.replace("[8,2,8]", "[-8,2,8]");
        assert!(parse(&geometry(32, &bone("a", None, "", &negative)), Attach::Head).is_err());
        let far = BRIM.replace("[-4,32,-4]", "[-4,3200,-4]");
        assert!(parse(&geometry(32, &bone("a", None, "", &far)), Attach::Head).is_err());
        let no_uv = r#"{"origin":[0,24,0],"size":[1,1,1]}"#;
        assert!(parse(&geometry(32, &bone("a", None, "", no_uv)), Attach::Head).is_err());
    }

    #[test]
    fn bone_names_parents_and_depth_are_checked() {
        let twin = format!(
            "{},{}",
            bone("a", None, "", BRIM),
            bone("a", None, "", BRIM)
        );
        assert!(parse(&geometry(32, &twin), Attach::Head).is_err());
        let orphan = bone("a", Some("missing"), "", BRIM);
        assert!(parse(&geometry(32, &orphan), Attach::Head).is_err());
        let looped = format!(
            "{},{}",
            bone("a", Some("b"), "", BRIM),
            bone("b", Some("a"), "", BRIM)
        );
        assert!(parse(&geometry(32, &looped), Attach::Head).is_err());
        let chain = |length: usize| {
            (0..length)
                .map(|n| {
                    let parent = (n > 0).then(|| format!("b{}", n - 1));
                    bone(&format!("b{n}"), parent.as_deref(), "", BRIM)
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        assert!(parse(&geometry(32, &chain(MAX_DEPTH)), Attach::Head).is_ok());
        assert!(parse(&geometry(32, &chain(MAX_DEPTH + 1)), Attach::Head).is_err());
        let nameless = bone("", None, "", BRIM);
        assert!(parse(&geometry(32, &nameless), Attach::Head).is_err());
    }

    #[test]
    fn bone_and_cube_counts_are_limited() {
        let bones = (0..=MAX_BONES)
            .map(|n| bone(&format!("b{n}"), None, "", ""))
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse(&geometry(32, &bones), Attach::Head).is_err());
        let cubes = vec![BRIM; MAX_CUBES].join(",");
        assert!(parse(&geometry(32, &bone("a", None, "", &cubes)), Attach::Head).is_ok());
        let cubes = vec![BRIM; MAX_CUBES + 1].join(",");
        assert!(parse(&geometry(32, &bone("a", None, "", &cubes)), Attach::Head).is_err());
        let padding = " ".repeat(MAX_JSON_BYTES);
        let big = format!("{}{padding}", geometry(32, &bone("a", None, "", BRIM)));
        assert!(parse(&big, Attach::Head).is_err());
    }

    macro_rules! shipped {
        ($($name:literal => ($w:literal, $h:literal)),+ $(,)?) => {
            [$((
                $name,
                &include_bytes!(concat!("../../../brand/cosmetics/hats/", $name, "/geometry.json"))[..],
                ($w, $h),
            )),+]
        };
    }

    #[test]
    fn the_shipped_hats_parse_and_rise_above_the_head() {
        let hats = shipped!(
            "hat_shark_beanie" => (64, 64),
            "hat_gold_crown" => (64, 64),
            "hat_top_hat" => (64, 64),
            "hat_halo" => (64, 64),
            "hat_tricorn" => (64, 64),
            "hat_winter" => (64, 64),
        );
        for (name, bytes, size) in hats {
            let model = CosmeticModel::parse(bytes, Attach::Head, size)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            let (low, high) = model.bounds();
            assert!(low.y < -8.0, "{name} {low}");
            assert!(low.x.abs() < 8.0 && high.x.abs() < 8.0, "{name}");
            assert!(low.z.abs() < 8.0 && high.z.abs() < 8.0, "{name}");
            assert!(model.quads().len() >= 24, "{name}");
            // Head space: the crown of the head is at -8, the eyes at -4, the skin's hat layer 4.5 out. Only the halo
            // floats; the head stands inside every other hat, which stops above the eyes at the front.
            if name == "hat_halo" {
                assert!(high.y < -8.5, "{name} {high}");
                continue;
            }
            assert!(
                high.y >= -5.5,
                "{name} sits on the head, not over it: {high}"
            );
            assert!(low.x < -4.5 && high.x > 4.5, "{name} cuts into the head");
            assert!(low.z < -4.5 && high.z > 4.5, "{name} cuts into the head");
            let front = model
                .quads()
                .iter()
                .filter(|quad| quad.corners.iter().all(|at| at.z < -4.0))
                .flat_map(|quad| quad.corners.map(|at| at.y))
                .fold(f32::MIN, f32::max);
            assert!(
                (-8.0..=-4.0).contains(&front),
                "{name} at the front: {front}"
            );
        }
    }
}
