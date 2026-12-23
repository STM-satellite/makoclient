//! Rewrites OptiFine-style GLSL to the GLSL naga reads, and that to WGSL.
//!
//! Works on the preprocessed tokens. Uniforms, attributes and samplers are replaced by name with respect to
//! scopes, so a local variable that has the name of a uniform stays a local variable.
//!
//! Render targets are stored with their first row at the top, but OpenGL has it at the bottom. So reads of
//! `colortexN` and `depthtexN` flip v, and `gl_FragCoord.y` and `dFdy` are flipped too. Vertices need nothing:
//! a pack's (0, 0) is the bottom left of the screen as it expects. The shadow map is a render target as well.
//! Pictures of the pack that take the place of a target are not flipped.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use naga::ShaderStage;

use crate::budget::{Budget, shorten, warn};
use crate::error::{Fault, SourceErrorKind};
use crate::layout::{
    self, BufferFormat, CustomUniformSlot, CustomUniformType, OutputClamp, ShadowConfig,
};
use crate::lex::{Kind, Token, lex, render};
use crate::preprocess::{Preprocessed, integer};
use crate::properties::color_target;

/// naga's parser is recursive, so absurd nesting must not reach it.
const MAX_NESTING: usize = 64;
/// See [`check_global_arrays`].
const MAX_GLOBAL_ARRAYS: usize = 1024;
const SAMPLE_COORD_ZERO: &str = "vec4(0.0, 0.0, 0.0, 1.0)";

/// Vertex shader of programs that only have a `.fsh`: what fixed-function OpenGL would hand over.
pub(crate) const DEFAULT_VERTEX: &str = "#version 120
varying vec2 texcoord;
void main() {
    gl_Position = ftransform();
    gl_TexCoord[0] = gl_TextureMatrix[0] * gl_MultiTexCoord0;
    gl_TexCoord[1] = gl_TextureMatrix[1] * gl_MultiTexCoord1;
    gl_FrontColor = gl_Color;
    texcoord = gl_TexCoord[0].xy;
}
";

/// OptiFine's uniforms: name, type, and where the value is.
const UNIFORMS: [(&str, &str, &str); 53] = [
    ("gbufferModelView", "mat4", "mako.view"),
    ("gbufferModelViewInverse", "mat4", "mako.view_inv"),
    (
        "gbufferProjection",
        "mat4",
        "(mako_depth_to_gl * mako.proj)",
    ),
    (
        "gbufferProjectionInverse",
        "mat4",
        "(mako.proj_inv * mako_depth_from_gl)",
    ),
    (
        "gbufferPreviousModelView",
        "mat4",
        "mako.gbuffer_previous_model_view",
    ),
    (
        "gbufferPreviousProjection",
        "mat4",
        "(mako_depth_to_gl * mako.gbuffer_previous_projection)",
    ),
    ("cameraPosition", "vec3", "mako.camera_pos.xyz"),
    ("previousCameraPosition", "vec3", "mako.prev_camera_pos.xyz"),
    ("viewWidth", "float", "mako.screen_size.x"),
    ("viewHeight", "float", "mako.screen_size.y"),
    ("frameTimeCounter", "float", "mako.time.x"),
    ("frameTime", "float", "mako.shadow_extra.w"),
    ("worldTime", "int", "int(mako.time.y)"),
    ("frameCounter", "int", "int(mako.time.z)"),
    ("sunAngle", "float", "mako.time.w"),
    ("sunPosition", "vec3", "mako.sun_pos.xyz"),
    ("moonPosition", "vec3", "mako.moon_pos.xyz"),
    ("shadowLightPosition", "vec3", "mako.shadow_light_pos.xyz"),
    ("upPosition", "vec3", "mako.up_pos.xyz"),
    ("fogColor", "vec3", "mako.fog_color.xyz"),
    ("skyColor", "vec3", "mako.sky_color.xyz"),
    ("fogStart", "float", "mako.fog_params.x"),
    ("fogEnd", "float", "mako.fog_params.y"),
    ("fogDensity", "float", "mako.fog_params.z"),
    ("isEyeInWater", "int", "int(mako.fog_params.w)"),
    ("rainStrength", "float", "mako.env.x"),
    ("wetness", "float", "mako.env.y"),
    ("eyeBrightness", "ivec2", "ivec2(mako.eye_params.xy)"),
    ("eyeBrightnessSmooth", "ivec2", "ivec2(mako.eye_params.zw)"),
    ("nightVision", "float", "mako.vision_params.x"),
    ("blindness", "float", "mako.vision_params.y"),
    ("near", "float", "mako.vision_params.z"),
    ("far", "float", "mako.vision_params.w"),
    ("aspectRatio", "float", "mako.misc_params.x"),
    ("heldItemId", "int", "int(mako.misc_params.y)"),
    ("heldBlockLightValue", "int", "int(mako.misc_params.z)"),
    ("hideGUI", "bool", "(mako.misc_params.w > 0.5)"),
    ("shadowModelView", "mat4", "mako.shadow_model_view"),
    (
        "shadowModelViewInverse",
        "mat4",
        "mako.shadow_model_view_inv",
    ),
    (
        "shadowProjection",
        "mat4",
        "(mako_depth_to_gl * mako.shadow_proj)",
    ),
    (
        "shadowProjectionInverse",
        "mat4",
        "(mako.shadow_proj_inv * mako_depth_from_gl)",
    ),
    ("shadowMapResolution", "int", "int(mako.shadow_params.x)"),
    ("shadowDistance", "float", "mako.shadow_params.y"),
    ("shadowMapFov", "float", "mako.shadow_params.z"),
    ("sunPathRotation", "float", "mako.shadow_params.w"),
    ("shadowIntervalSize", "float", "mako.shadow_extra.x"),
    ("renderStage", "int", "int(mako.shadow_extra.y)"),
    ("fogMode", "int", "int(mako.shadow_extra.z)"),
    // The rest are OpenGL's own.
    ("gl_ModelViewMatrix", "mat4", "mako.model_view"),
    ("gl_ProjectionMatrix", "mat4", "mako.projection"),
    (
        "gl_ModelViewProjectionMatrix",
        "mat4",
        "mako.model_view_proj",
    ),
    (
        "gl_NormalMatrix",
        "mat3",
        "mat3(mako.normal_mat[0].xyz, mako.normal_mat[1].xyz, mako.normal_mat[2].xyz)",
    ),
    ("gl_TextureMatrix", "mat4[]", "mako_texture_matrix"),
];

/// Where the value of one of the pack's own uniforms is.
fn custom_value(custom: &CustomUniformSlot) -> String {
    let value = format!("mako.mako_custom[{}]", custom.slot);
    match custom.ty {
        CustomUniformType::Float => format!("{value}.x"),
        CustomUniformType::Int => format!("int({value}.x)"),
        CustomUniformType::Bool => format!("({value}.x != 0.0)"),
        CustomUniformType::Vec2 => format!("{value}.xy"),
        CustomUniformType::Vec3 => format!("{value}.xyz"),
        CustomUniformType::Vec4 => value,
    }
}

/// Vertex inputs: name, type, name in the translated code, location.
const ATTRIBUTES: [(&str, &str, &str, u32); 8] = [
    (
        "gl_Vertex",
        "vec4",
        "mako_in_position",
        layout::vertex::POSITION,
    ),
    ("gl_Color", "vec4", "mako_in_color", layout::vertex::COLOR),
    (
        "gl_Normal",
        "vec3",
        "mako_in_normal",
        layout::vertex::NORMAL,
    ),
    (
        "gl_MultiTexCoord0",
        "vec4",
        "mako_in_tex_coord",
        layout::vertex::TEX_COORD,
    ),
    (
        "gl_MultiTexCoord1",
        "vec4",
        "mako_in_light_coord",
        layout::vertex::LIGHT_COORD,
    ),
    (
        "mc_Entity",
        "vec4",
        "mako_in_entity",
        layout::vertex::ENTITY,
    ),
    (
        "mc_midTexCoord",
        "vec4",
        "mako_in_mid_tex_coord",
        layout::vertex::MID_TEX_COORD,
    ),
    (
        "at_tangent",
        "vec4",
        "mako_in_tangent",
        layout::vertex::TANGENT,
    ),
];

/// Pieces of the header that are only there when the code uses them.
const HELPERS: [(&str, &str); 12] = [
    (
        "mako_depth_to_gl",
        "const mat4 mako_depth_to_gl = mat4(1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, -1.0, 1.0);\n",
    ),
    (
        "mako_depth_from_gl",
        "const mat4 mako_depth_from_gl = mat4(1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.5, 1.0);\n",
    ),
    (
        "mako_texture_matrix",
        // Matrix 1 takes light from 0 to 240 to the middle of the lightmap's 16 texels.
        "const mat4 mako_light_matrix = mat4(0.00390625, 0.0, 0.0, 0.0, 0.0, 0.00390625, 0.0, 0.0, 0.0, 0.0, 0.00390625, 0.0, 0.03125, 0.03125, 0.03125, 1.0);
mat4 mako_texture_matrix(int index) {
    if (index == 0) { return mako.texture_mat; }
    if (index == 1) { return mako_light_matrix; }
    return mat4(1.0);
}\n",
    ),
    (
        "mako_uv",
        "vec2 mako_uv(vec2 uv, float flip) { return vec2(uv.x, mix(uv.y, 1.0 - uv.y, flip)); }\n",
    ),
    (
        "mako_texel",
        "ivec2 mako_texel(ivec2 at, ivec2 size, float flip) { return ivec2(at.x, flip > 0.5 ? size.y - 1 - at.y : at.y); }\n",
    ),
    (
        // The level once, however deep it is: a pack can read a level with another texelFetch.
        "mako_texel_fetch",
        "vec4 mako_texel_fetch(texture2D map, sampler s, ivec2 at, int level, float flip) { return texelFetch(sampler2D(map, s), mako_texel(at, textureSize(sampler2D(map, s), level), flip), level); }\n",
    ),
    (
        "mako_project",
        "vec2 mako_project(vec3 at) { return at.xy / at.z; }\nvec2 mako_project(vec4 at) { return at.xy / at.w; }\n",
    ),
    (
        "mako_FragCoord",
        "#define mako_FragCoord vec4(gl_FragCoord.x, mako.screen_size.y - gl_FragCoord.y, gl_FragCoord.zw)\n",
    ),
    ("mako_point_size", "float mako_point_size;\n"),
    (
        // naga 30.0.1 has no `dot` of two floats.
        "mako_dot",
        "float mako_dot(float a, float b) { return a * b; }
float mako_dot(vec2 a, vec2 b) { return dot(a, b); }
float mako_dot(vec3 a, vec3 b) { return dot(a, b); }
float mako_dot(vec4 a, vec4 b) { return dot(a, b); }\n",
    ),
    (
        "mako_shadow_project",
        "vec2 mako_shadow_project(vec3 at) { return at.xy / at.z; }\nvec3 mako_shadow_project(vec4 at) { return at.xyz / at.w; }\n",
    ),
    (
        "mako_shadow_shift",
        "vec2 mako_shadow_shift(vec2 at, vec2 by) { return at + by; }\nvec3 mako_shadow_shift(vec3 at, vec2 by) { return vec3(at.xy + by, at.z); }\n",
    ),
];

/// The code that reads a shadow map which is a depth texture for naga.
///
/// naga makes a texture a depth texture when it meets the first `sampler2DShadow` of it, and has no
/// `texelFetch` for those. So `mako_fetch_` has to come first, while the texture still is an ordinary one. In
/// the finished module its `textureLoad` returns a single float and not a vector; `length` takes both, and
/// leaves a depth as it is.
fn shadow_helpers(name: &str) -> String {
    format!(
        "float mako_fetch_{name}(ivec2 at, int level) {{ return length(texelFetch(sampler2D(mako_tex_{name}, mako_nearest_sampler), at, level)); }}
vec4 mako_texel_{name}(ivec2 at, int level) {{ return vec4(vec3(mako_fetch_{name}(at, level)), 1.0); }}
vec4 mako_shadow_{name}(vec3 at) {{ return vec4(mako_compare(mako_tex_{name}, mako_shadow_cmp_sampler, 1.0, at)); }}
vec4 mako_shadow_{name}(vec2 uv) {{
    ivec2 size = textureSize(sampler2DShadow(mako_tex_{name}, mako_shadow_cmp_sampler), 0);
    ivec2 at = ivec2(floor(mako_uv(uv, 1.0) * vec2(size)));
    return mako_texel_{name}(clamp(at, ivec2(0), size - ivec2(1)), 0);
}}
"
    )
}

/// Compares `at.z` with the shadow map at `at.xy`. Only fragment shaders can choose the mip level themselves.
fn compare_helper(vertex: bool) -> String {
    let (function, level) = if vertex {
        ("textureLod", ", 0.0")
    } else {
        ("texture", "")
    };
    format!(
        "float mako_compare(texture2D map, samplerShadow cmp, float flip, vec3 at) {{ return {function}(sampler2DShadow(map, cmp), vec3(mako_uv(at.xy, flip), at.z){level}); }}\n"
    )
}

type Outcome<T> = Result<T, Fault>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Texture {
    name: &'static str,
    binding: u32,
}

impl Texture {
    /// Which `shadowtex` this is.
    fn shadow_index(self) -> Option<usize> {
        let index = self.binding.checked_sub(layout::SHADOWTEX0_BINDING)?;
        (index < layout::SHADOWTEX_COUNT).then_some(index as usize)
    }

    fn is_depth(self) -> bool {
        self.shadow_index().is_some()
            || (layout::DEPTHTEX0_BINDING..layout::DEPTHTEX0_BINDING + layout::DEPTHTEX_COUNT)
                .contains(&self.binding)
    }

    /// `texture`, which is `colortex0` for fullscreen programs.
    fn is_source(self) -> bool {
        self.binding == layout::TEXTURE_BINDING
    }

    fn is_target(self) -> bool {
        !matches!(
            self.binding,
            layout::TEXTURE_BINDING
                | layout::LIGHTMAP_BINDING
                | layout::NOISETEX_BINDING
                | layout::NORMALS_BINDING
                | layout::SPECULAR_BINDING
        )
    }
}

/// `watershadow` is whether the program has that texture too, which decides what `shadow` is.
fn texture(name: &str, watershadow: bool) -> Option<Texture> {
    const COLOR: [&str; layout::COLORTEX_TOTAL as usize] = [
        "colortex0",
        "colortex1",
        "colortex2",
        "colortex3",
        "colortex4",
        "colortex5",
        "colortex6",
        "colortex7",
        "colortex8",
        "colortex9",
        "colortex10",
        "colortex11",
        "colortex12",
        "colortex13",
        "colortex14",
        "colortex15",
    ];
    if let Some(index) = color_target(name) {
        return Some(Texture {
            name: COLOR.get(usize::from(index))?,
            binding: layout::colortex_binding(u32::from(index))?,
        });
    }
    let (name, binding) = match name {
        "depthtex0" | "gdepthtex" => ("depthtex0", layout::DEPTHTEX0_BINDING),
        "depthtex1" => ("depthtex1", layout::DEPTHTEX0_BINDING + 1),
        "depthtex2" => ("depthtex2", layout::DEPTHTEX0_BINDING + 2),
        "texture" | "gtexture" | "tex" => ("texture", layout::TEXTURE_BINDING),
        "lightmap" => ("lightmap", layout::LIGHTMAP_BINDING),
        "noisetex" => ("noisetex", layout::NOISETEX_BINDING),
        "normals" => ("normals", layout::NORMALS_BINDING),
        "specular" => ("specular", layout::SPECULAR_BINDING),
        "shadow" if watershadow => ("shadowtex1", layout::SHADOWTEX0_BINDING + 1),
        "shadowtex0" | "watershadow" | "shadow" => ("shadowtex0", layout::SHADOWTEX0_BINDING),
        "shadowtex1" => ("shadowtex1", layout::SHADOWTEX0_BINDING + 1),
        "shadowcolor0" | "shadowcolor" => ("shadowcolor0", layout::SHADOWCOLOR0_BINDING),
        "shadowcolor1" => ("shadowcolor1", layout::SHADOWCOLOR0_BINDING + 1),
        _ => return None,
    };
    Some(Texture { name, binding })
}

/// The binding of a sampler that `shaders.properties` names.
pub(crate) fn texture_binding(name: &str) -> Option<u32> {
    texture(name, false).map(|texture| texture.binding)
}

/// How the program, so both of its stages, reads the shadow maps.
#[derive(Debug, Default)]
struct Shadows {
    watershadow: bool,
    /// The `shadowtex` that are depth textures, by binding.
    compared: BTreeSet<u32>,
}

impl Shadows {
    fn find(stages: [(&Reader, &[Item]); 2], config: &ShadowConfig) -> Self {
        let mut samplers: Vec<(&str, &str)> = Vec::new();
        for (reader, items) in stages {
            let found = items.iter().filter_map(|item| item.declaration.as_ref());
            for found in found.filter(|found| found.storage == Storage::Uniform) {
                let names = found.names.iter();
                samplers.extend(names.map(|name| (reader.text(name.name), reader.text(found.ty))));
            }
        }
        let samplers = samplers
            .into_iter()
            .filter(|(_, ty)| ty.contains("sampler"));
        let samplers: Vec<_> = samplers.collect();
        let watershadow = samplers.iter().any(|(name, _)| *name == "watershadow");
        let mut this = Self {
            watershadow,
            compared: BTreeSet::new(),
        };
        // What `shadow2D` reads needs to be compared, however it is declared.
        let mut called: HashSet<&str> = HashSet::new();
        for (reader, _) in stages {
            for index in 0..reader.tokens.len() {
                let call = texture_function(reader.text(index));
                if call.is_some_and(|call| call.shadow) && reader.is(index + 1, "(") {
                    called.insert(reader.text(index + 2));
                }
            }
        }
        for (name, ty) in samplers {
            let Some(texture) = texture(name, watershadow) else {
                continue;
            };
            let filtered = |index: usize| config.hardware_filtering.get(index) == Some(&true);
            if let Some(index) = texture.shadow_index()
                && (ty == "sampler2DShadow" || filtered(index) || called.contains(name))
            {
                this.compared.insert(texture.binding);
            }
        }
        this
    }
}

/// What a sampler turned into: a texture, a sampler, and 1.0 if v is flipped.
#[derive(Debug, Clone)]
struct Sampled {
    texture: String,
    sampler: String,
    flip: String,
    compare: Option<Compare>,
}

/// How to read a sampler that compares.
#[derive(Debug, Clone, Copy)]
struct Compare {
    /// The texture, whose functions are those of [`shadow_helpers`]; `None` for a parameter.
    texture: Option<&'static str>,
    /// Declared as `sampler2DShadow`, so `texture` returns a float.
    scalar: bool,
}

#[derive(Debug, Clone)]
enum Meaning {
    /// A variable of the pack that hides whatever else has its name.
    Plain,
    Sampler(Sampled),
}

#[derive(Debug, Clone)]
enum Global {
    /// Replaced by this expression.
    Value(String),
    /// A vertex input: index into [`ATTRIBUTES`] and the expression.
    Attribute(usize, String),
    /// The texture, and whether it was declared as `sampler2DShadow`.
    Sampler(Texture, bool),
    Unsupported(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Storage {
    Uniform,
    Attribute,
    Varying,
    In,
    Out,
}

/// A global declaration with a storage qualifier.
#[derive(Debug)]
struct Declaration {
    storage: Storage,
    flat: bool,
    linear: bool,
    location: Option<u32>,
    ty: usize,
    names: Vec<Declarator>,
}

#[derive(Debug, Clone)]
struct Declarator {
    name: usize,
    /// `[n]`, after the name or the type.
    array: Range<usize>,
    /// `= value`
    value: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    Function,
    Prototype,
    Other,
}

#[derive(Debug)]
struct Item {
    range: Range<usize>,
    kind: ItemKind,
    declaration: Option<Declaration>,
}

/// How a varying passes from the vertex to the fragment shader.
#[derive(Debug, Clone)]
struct Link {
    ty: String,
    /// The type of each part and the number of parts, for arrays and matrices.
    parts: Option<(String, u32)>,
    location: u32,
    qualifier: &'static str,
}

fn vector_size(ty: &str) -> Option<(&str, usize)> {
    let (kind, size) = ty.split_once("vec")?;
    let size = size.parse().ok().filter(|size| (2..=4).contains(size))?;
    matches!(kind, "" | "i" | "u" | "b" | "d").then_some((kind, size))
}

fn is_type(ty: &str) -> bool {
    matches!(ty, "float" | "int" | "uint" | "bool" | "double" | "void")
        || vector_size(ty).is_some()
        || matrix_column(ty).is_some()
}

/// The type of a matrix's columns, and how many there are.
fn matrix_column(ty: &str) -> Option<(String, u32)> {
    let size = ty.strip_prefix("mat")?;
    let (columns, rows) = size.split_once('x').unwrap_or((size, size));
    let digit = |text: &str| text.parse().ok().filter(|n| (2..=4_u32).contains(n));
    Some((format!("vec{}", digit(rows)?), digit(columns)?))
}

fn is_integer(ty: &str) -> bool {
    matches!(ty, "int" | "uint") || matches!(vector_size(ty), Some(("i" | "u", _)))
}

/// `expression` of type `from`, as the type the pack gave it.
fn convert(expression: &str, from: &str, to: &str) -> Option<String> {
    if from == to {
        return Some(expression.to_owned());
    }
    let scalar = |ty: &str| matches!(ty, "float" | "int" | "uint" | "bool");
    if scalar(from) && scalar(to) {
        return Some(match to {
            "bool" => format!("(float({expression}) > 0.5)"),
            _ => format!("{to}({expression})"),
        });
    }
    let (_, size) = vector_size(from)?;
    if scalar(to) {
        return convert(&format!("({expression}).x"), "float", to);
    }
    let (kind, wanted) = vector_size(to)?;
    let part = "xyzw"
        .get(..wanted)
        .filter(|_| wanted <= size && kind != "b")?;
    Some(format!("{to}(({expression}).{part})"))
}

/// Words that were free names in old GLSL but are not for naga.
fn reserved(name: &str) -> bool {
    matches!(
        name,
        "sample"
            | "buffer"
            | "shared"
            | "sampler"
            | "restrict"
            | "readonly"
            | "writeonly"
            | "smooth"
            | "texture"
            | "mako"
            | "texture2D"
            | "texture3D"
            | "samplerShadow"
    ) || name.starts_with("mako_")
}

fn own_name(name: &str) -> String {
    if reserved(name) {
        format!("mako_id_{name}")
    } else {
        name.to_owned()
    }
}

struct Reader<'a> {
    stage: ShaderStage,
    tokens: &'a [Token],
    files: &'a [String],
}

impl Reader<'_> {
    fn at(&self, index: usize) -> Option<&Token> {
        self.tokens.get(index)
    }

    fn is(&self, index: usize, text: &str) -> bool {
        self.at(index).is_some_and(|token| token.is(text))
    }

    fn text(&self, index: usize) -> &str {
        self.at(index).map_or("", |token| &token.text)
    }

    fn is_ident(&self, index: usize) -> bool {
        self.at(index).is_some_and(Token::is_ident)
    }

    fn fault(&self, kind: SourceErrorKind, index: usize, message: impl Into<String>) -> Fault {
        let token = self.at(index).or(self.tokens.last());
        let file = token.and_then(|token| self.files.get(token.file as usize));
        Fault {
            kind,
            file: file.or(self.files.first()).cloned().unwrap_or_default(),
            line: token.map(|token| token.line),
            message: message.into(),
        }
    }

    fn unsupported<T>(&self, index: usize, message: impl Into<String>) -> Outcome<T> {
        Err(self.fault(SourceErrorKind::Unsupported, index, message))
    }

    /// The index after the bracket that closes the one at `open`.
    fn after_group(&self, open: usize, end: usize) -> usize {
        let mut depth = 0_usize;
        for index in open..end {
            match self.text(index) {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return index + 1;
                    }
                }
                _ => {}
            }
        }
        end
    }

    /// Conservative upper bound on the longest recursive path, not expression width.
    /// naga parses prefix, assignment and both ternary arms recursively. Equal-precedence
    /// binary operators and postfixes parse in loops, but lower_inner walks their HIR
    /// recursively. Count all operators in a chain plus its deepest operand, not the
    /// sum of sibling arguments.
    ///
    /// A statement without braces after `if`, `else`, `for`, `while`, `switch` or `do` is parsed inside the
    /// statement before it, so those stay open until the statement that they control ends, also across the
    /// `;` in `do x++; while (c);` and in `if (c) x++; else y++;`.
    fn check_nesting(&self) -> Outcome<()> {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        enum Control {
            If,
            Else,
            Loop,
            /// Before its statement.
            Do,
            /// Its statement is over, `while (c);` is not.
            DoTail,
        }
        #[derive(Default)]
        struct Level {
            operators: usize,
            operand: usize,
            conditional: bool,
            sibling: usize,
            /// Controls whose statement has not ended yet.
            controls: Vec<Control>,
        }
        impl Level {
            fn depth(&self) -> usize {
                self.sibling
                    .max(self.controls.len() + self.operators + self.operand)
            }

            /// A following argument or statement starts afresh, but on closing the group its
            /// parent still needs the maximum over *all* siblings.
            fn finish(&mut self) {
                self.sibling = self.depth();
                self.operators = 0;
                self.operand = 0;
                self.conditional = false;
            }

            /// A statement ended: so did the controls it was the statement of, and their own.
            fn end_statement(&mut self, before_else: bool) {
                self.finish();
                while let Some(control) = self.controls.last_mut() {
                    match control {
                        Control::If if before_else => break,
                        Control::Do => {
                            *control = Control::DoTail;
                            break;
                        }
                        _ => {
                            self.controls.pop();
                        }
                    }
                }
            }
        }
        let mut parents = Vec::new();
        let mut level = Level::default();
        for index in 0..self.tokens.len() {
            let text = self.text(index);
            match text {
                "(" | "[" | "{" => {
                    // Calls, successive subscripts and constructors can nest the base.
                    if text == "[" || (text == "(" && self.is(index.wrapping_sub(1), ")")) {
                        level.operators += 1;
                    }
                    // A block is a statement; braces of a struct or a list of values are not.
                    let before = index.checked_sub(1).map_or("", |before| self.text(before));
                    let block = text == "{"
                        && matches!(before, "" | ")" | "else" | "do" | ";" | "{" | "}" | ":");
                    parents.push((text, block, std::mem::take(&mut level)));
                }
                ")" | "]" | "}" => {
                    let Some((open, block, mut parent)) = parents.pop() else {
                        return self.unsupported(index, "unmatched closing bracket");
                    };
                    if !matches!((open, text), ("(", ")") | ("[", "]") | ("{", "}")) {
                        return self.unsupported(index, "mismatched brackets");
                    }
                    parent.operand = parent.operand.max(level.depth() + 1);
                    level = parent;
                    if block {
                        level.end_statement(self.is(index + 1, "else"));
                    }
                }
                ";" => level.end_statement(self.is(index + 1, "else")),
                // The middle arm of ?: is itself a comma expression, so a comma
                // there must not let a chain of nested ternaries reset its depth.
                "," if !level.conditional => level.finish(),
                "?" => {
                    level.conditional = true;
                    level.operators += 1;
                }
                "if" => level.controls.push(Control::If),
                "for" | "switch" => level.controls.push(Control::Loop),
                "while" if level.controls.last() == Some(&Control::DoTail) => {}
                "while" => level.controls.push(Control::Loop),
                "do" => level.controls.push(Control::Do),
                "else" => match level.controls.last_mut() {
                    Some(control @ Control::If) => *control = Control::Else,
                    _ => level.controls.push(Control::Else),
                },
                "#" | "##" | "\\" => {
                    return self.unsupported(index, "unexpected preprocessor token");
                }
                "," | ":" => {}
                // The preprocessing lexer accepts broad pp-numbers. A later GLSL
                // lexer can split trailing member accesses off a numeric literal.
                _ if self
                    .at(index)
                    .is_some_and(|token| token.kind == Kind::Number) =>
                {
                    level.operators += text.matches('.').count().saturating_sub(1);
                }
                _ if self
                    .at(index)
                    .is_some_and(|token| token.kind == Kind::Punct) =>
                {
                    level.operators += 1
                }
                _ => {}
            }
            if parents.len() + level.depth() > MAX_NESTING {
                return self.unsupported(index, "the code is nested too deeply");
            }
        }
        if !parents.is_empty() {
            return self.unsupported(self.tokens.len(), "unclosed bracket");
        }
        Ok(())
    }

    /// naga follows a struct into the structs it holds recursively, so chains of them must be short.
    fn check_structs(&self) -> Outcome<()> {
        let mut depths: HashMap<&str, usize> = HashMap::new();
        let mut index = 0;
        while index < self.tokens.len() {
            if !(self.is(index, "struct") && self.is_ident(index + 1) && self.is(index + 2, "{")) {
                index += 1;
                continue;
            }
            let end = self.after_group(index + 2, self.tokens.len());
            let members = (index + 3..end).filter_map(|at| depths.get(self.text(at)));
            let depth = members.max().map_or(1, |deepest| deepest + 1);
            if depth > MAX_NESTING {
                return self.unsupported(index + 1, "structs are nested too deeply");
            }
            depths.insert(self.text(index + 1), depth);
            index = end;
        }
        Ok(())
    }

    fn items(&self) -> Outcome<Vec<Item>> {
        let mut items = Vec::new();
        let mut start = 0;
        while start < self.tokens.len() {
            let item = self.item(start)?;
            start = item.range.end;
            items.push(item);
        }
        Ok(items)
    }

    fn item(&self, start: usize) -> Outcome<Item> {
        let len = self.tokens.len();
        let call = self.is_ident(start) && self.is_ident(start + 1) && self.is(start + 2, "(");
        let (mut index, mut assigned, mut called) = (start, false, false);
        let mut kind = ItemKind::Other;
        while index < len {
            match self.text(index) {
                "=" => assigned = true,
                ";" => {
                    index += 1;
                    if call && !assigned {
                        kind = ItemKind::Prototype;
                    }
                    break;
                }
                "{" if called && !assigned => {
                    index = self.after_group(index, len);
                    kind = ItemKind::Function;
                    break;
                }
                "(" | "[" | "{" => {
                    called |= self.is(index, "(");
                    index = self.after_group(index, len);
                    continue;
                }
                _ => {}
            }
            index += 1;
        }
        let range = start..index.max(start + 1);
        let declaration = match kind {
            ItemKind::Other => self.declaration(range.clone())?,
            _ => None,
        };
        Ok(Item {
            range,
            kind,
            declaration,
        })
    }

    fn declaration(&self, range: Range<usize>) -> Outcome<Option<Declaration>> {
        let mut found = Declaration {
            storage: Storage::Uniform,
            flat: false,
            linear: false,
            location: None,
            ty: 0,
            names: Vec::new(),
        };
        let mut storage = None;
        let mut index = range.start;
        while index < range.end {
            match self.text(index) {
                "uniform" => storage = Some(Storage::Uniform),
                "attribute" => storage = Some(Storage::Attribute),
                "varying" => storage = Some(Storage::Varying),
                "in" => storage = Some(Storage::In),
                "out" => storage = Some(Storage::Out),
                "flat" => found.flat = true,
                "noperspective" => found.linear = true,
                "smooth" | "centroid" | "invariant" | "highp" | "mediump" | "lowp" => {}
                "layout" => {
                    let end = self.after_group(index + 1, range.end);
                    for at in index..end {
                        if self.is(at, "location") && self.is(at + 1, "=") {
                            let number = integer(self.text(at + 2));
                            found.location = number.and_then(|number| u32::try_from(number).ok());
                        }
                    }
                    index = end;
                    continue;
                }
                _ => break,
            }
            index += 1;
        }
        let Some(storage) = storage else {
            return Ok(None);
        };
        found.storage = storage;
        found.ty = index;
        let array_at = |at: usize| match self.is(at, "[") {
            true => at..self.after_group(at, range.end),
            false => at..at,
        };
        let shared_array = array_at(index + 1);
        index = shared_array.end;
        if self.is(index, "{") {
            return self.unsupported(index, "uniform and interface blocks are not supported");
        }
        loop {
            if !self.is_ident(index) {
                let found = self.text(index);
                let message = format!("expected a name in this declaration, found \"{found}\"");
                return Err(self.fault(SourceErrorKind::Parse, index, message));
            }
            let array = array_at(index + 1);
            let mut end = array.end;
            while end < range.end && !self.is(end, ",") && !self.is(end, ";") {
                end = match self.text(end) {
                    "(" | "[" | "{" => self.after_group(end, range.end),
                    _ => end + 1,
                };
            }
            let value = array.end..end;
            if !value.is_empty() && !self.is(value.start, "=") {
                let message = format!("expected \";\", found \"{}\"", self.text(value.start));
                return Err(self.fault(SourceErrorKind::Parse, value.start, message));
            }
            found.names.push(Declarator {
                name: index,
                array: if array.is_empty() {
                    shared_array.clone()
                } else {
                    array
                },
                value,
            });
            if !self.is(end, ",") {
                return Ok(Some(found));
            }
            index = end + 1;
        }
    }

    /// The length in `[n]`; `None` for no array.
    fn array_length(&self, array: &Range<usize>) -> Outcome<Option<u32>> {
        if array.is_empty() {
            return Ok(None);
        }
        let length = integer(self.text(array.start + 1)).filter(|_| array.len() == 3);
        match length.and_then(|length| u32::try_from(length).ok()) {
            Some(length @ 1..=32) => Ok(Some(length)),
            _ => self.unsupported(
                array.start,
                "the length of this array must be a small number",
            ),
        }
    }
}

/// `gl_TexCoord[n]`, `gl_FrontColor` and `gl_FogFragCoord` as ordinary varyings.
fn name_legacy_varyings(tokens: &mut Vec<Token>, stage: ShaderStage) {
    let mut declared: Vec<Token> = Vec::new();
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(tokens.len());
    let mut rest = std::mem::take(tokens).into_iter().peekable();
    while let Some(mut token) = rest.next() {
        let color = match stage {
            ShaderStage::Vertex => "gl_FrontColor",
            _ => "gl_Color",
        };
        let name = if token.is("gl_FogFragCoord") {
            Some(("float", "makolegacy_fog_coord".to_owned()))
        } else if token.is(color) {
            Some(("vec4", "makolegacy_front_color".to_owned()))
        } else if token.is("gl_TexCoord") {
            let index: Vec<Token> = rest.by_ref().take(3).collect();
            match index.as_slice() {
                [open, index, close]
                    if open.is("[") && index.kind == Kind::Number && close.is("]") =>
                {
                    Some(("vec4", format!("makolegacy_tex_coord{}", index.text)))
                }
                _ => {
                    out.push(token);
                    out.extend(index);
                    continue;
                }
            }
        } else {
            None
        };
        if let Some((ty, name)) = name {
            token.text = name.as_str().into();
            if seen.insert(name) {
                for (kind, text) in [
                    (Kind::Ident, "varying"),
                    (Kind::Ident, ty),
                    (Kind::Ident, &*token.text),
                    (Kind::Punct, ";"),
                ] {
                    declared.push(Token::new(kind, text, &token));
                }
            }
        }
        out.push(token);
    }
    declared.extend(out);
    *tokens = declared;
}

fn varyings(items: &[Item], storage: Storage) -> impl Iterator<Item = (&Declaration, &Declarator)> {
    items
        .iter()
        .filter_map(|item| item.declaration.as_ref())
        .filter(move |found| found.storage == storage || found.storage == Storage::Varying)
        .flat_map(|found| found.names.iter().map(move |name| (found, name)))
}

/// Gives every varying that both stages have and the fragment shader uses its location.
fn link(
    vertex: (&Reader, &[Item]),
    fragment: (&Reader, &[Item]),
    warnings: &mut Vec<String>,
) -> Outcome<HashMap<String, Link>> {
    let (vertex, vertex_items) = vertex;
    let (fragment, fragment_items) = fragment;
    let mut written = HashMap::new();
    for (found, declarator) in varyings(vertex_items, Storage::Out) {
        written
            .entry(vertex.text(declarator.name))
            .or_insert((found, declarator));
    }
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for token in fragment.tokens.iter().filter(|token| token.is_ident()) {
        *uses.entry(&token.text).or_default() += 1;
    }
    let mut links = HashMap::new();
    let mut location = 0;
    for (found, declarator) in varyings(fragment_items, Storage::In) {
        let name = fragment.text(declarator.name);
        if links.contains_key(name) || uses.get(name).is_none_or(|uses| *uses < 2) {
            continue;
        }
        let Some((from, source)) = written.get(name) else {
            warn(warnings, || {
                format!("the vertex shader does not write \"{name}\", so it is 0")
            });
            continue;
        };
        let ty = fragment.text(found.ty);
        let length = fragment.array_length(&declarator.array)?;
        let (vertex_ty, vertex_length) =
            (vertex.text(from.ty), vertex.array_length(&source.array)?);
        if (ty, length) != (vertex_ty, vertex_length) {
            let message = format!("\"{name}\" is {ty} here, but {vertex_ty} in the vertex shader");
            return Err(fragment.fault(SourceErrorKind::Validate, declarator.name, message));
        }
        let parts = match (matrix_column(ty), length) {
            (Some(_), Some(_)) => {
                let message = "arrays of matrices cannot go from the vertex to the fragment shader";
                return fragment.unsupported(declarator.name, message);
            }
            (Some(parts), None) => Some(parts),
            (None, Some(length)) => Some((ty.to_owned(), length)),
            (None, None) => None,
        };
        let taken = parts.as_ref().map_or(1, |(_, count)| *count);
        let qualifier = if is_integer(ty) || found.flat || from.flat {
            "flat "
        } else if found.linear || from.linear {
            "noperspective "
        } else {
            ""
        };
        let link = Link {
            ty: ty.to_owned(),
            parts,
            location,
            qualifier,
        };
        links.insert(name.to_owned(), link);
        location += taken;
    }
    Ok(links)
}

/// How a texture function reads, and what its arguments after the coordinate are.
#[derive(Debug, Clone, Copy)]
struct TextureCall {
    /// `shadow2D` and the like, which return a vector.
    shadow: bool,
    project: bool,
    kind: CallKind,
    offset: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallKind {
    Sample,
    Lod,
    Grad,
    Fetch,
    Size,
}

fn texture_function(name: &str) -> Option<TextureCall> {
    let rest = name
        .strip_suffix("ARB")
        .or_else(|| name.strip_suffix("EXT"))
        .unwrap_or(name);
    let shadow = rest.starts_with("shadow2D");
    let (kind, rest) = if let Some(rest) = rest.strip_prefix("texelFetch") {
        (Some(CallKind::Fetch), rest)
    } else if let Some(rest) = rest.strip_prefix("textureSize") {
        (Some(CallKind::Size), rest)
    } else {
        let old = rest.strip_prefix("shadow").filter(|_| shadow);
        (None, old.or_else(|| rest.strip_prefix("texture"))?)
    };
    let rest = rest.strip_prefix("2D").unwrap_or(rest);
    if let Some(kind) = kind {
        let offset = rest == "Offset" && kind == CallKind::Fetch;
        return (offset || rest.is_empty()).then_some(TextureCall {
            shadow: false,
            project: false,
            kind,
            offset,
        });
    }
    let (project, rest) = match rest.strip_prefix("Proj") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let (rest, offset) = match rest.strip_suffix("Offset") {
        Some(rest) => (rest, true),
        None => (rest, false),
    };
    let kind = match rest {
        "" => CallKind::Sample,
        "Lod" => CallKind::Lod,
        "Grad" => CallKind::Grad,
        _ => return None,
    };
    Some(TextureCall {
        shadow,
        project,
        kind,
        offset,
    })
}

struct Rewriter<'a> {
    reader: Reader<'a>,
    links: &'a HashMap<String, Link>,
    shadows: &'a Shadows,
    /// [`TranslateOptions::attachments`]
    attachments: &'a [Option<u8>],
    /// [`TranslateOptions::fullscreen`]
    fullscreen: bool,
    /// [`TranslateOptions::custom`]
    custom: &'a [CustomUniformSlot],
    /// [`TranslateOptions::overridden`]
    overridden: &'a BTreeSet<u32>,
    /// The pack has a function called `dot` itself.
    own_dot: bool,
    globals: HashMap<Rc<str>, Global>,
    scopes: Vec<HashMap<Rc<str>, Meaning>>,
    structs: HashSet<Rc<str>>,
    declared: HashSet<Rc<str>>,
    out: Vec<Token>,
    /// Gives the globals their first values.
    initial: Vec<Token>,
    textures: BTreeSet<Texture>,
    attributes: BTreeSet<usize>,
    /// `gl_FragData` indices in use.
    outputs: BTreeSet<u32>,
    frag_color: bool,
    prologue: String,
    epilogue: String,
    has_main: bool,
    warnings: Vec<String>,
    /// The constants that hold array sizes which several names share, by where the size starts.
    sizes: HashMap<usize, String>,
}

impl Rewriter<'_> {
    /// For `type[size] a, b, c`: a constant for `size`, made the first time, so that its tokens are written once
    /// and not once for each name.
    fn shared_size(&mut self, array: Range<usize>, rewrite: bool) -> Outcome<String> {
        if let Some(name) = self.sizes.get(&array.start) {
            return Ok(name.clone());
        }
        let name = format!("mako_size_{}", array.start);
        let at = array.start;
        self.raw(at, &format!("const int {name} = int(("));
        let inside = array.start + 1..array.end.saturating_sub(1);
        if rewrite {
            self.rewrite(inside)?;
        } else {
            inside.for_each(|index| self.copy(index));
        }
        self.raw(at, "));");
        self.sizes.insert(array.start, name.clone());
        Ok(name)
    }

    fn raw(&mut self, at: usize, text: &str) {
        if let Some(at) = self.reader.at(at) {
            self.out.push(Token::new(Kind::Raw, text, at));
        }
    }

    fn copy(&mut self, index: usize) {
        if let Some(token) = self.reader.at(index) {
            self.out.push(token.clone());
        }
    }

    fn name(&mut self, index: usize) {
        if let Some(token) = self.reader.at(index) {
            let mut token = token.clone();
            if reserved(&token.text) {
                token.text = own_name(&token.text).into();
            }
            self.out.push(token);
        }
    }

    fn meaning(&self, name: &str) -> Option<&Meaning> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn declare(&mut self, index: usize, meaning: Meaning) {
        let name = self.reader.at(index).map(|token| token.text.clone());
        if let Some((name, scope)) = name.zip(self.scopes.last_mut()) {
            scope.insert(name, meaning);
        }
    }

    fn item(&mut self, item: &Item) -> Outcome<()> {
        let Range { start, end } = item.range;
        if let Some(declaration) = &item.declaration {
            return self.global(declaration);
        }
        match item.kind {
            ItemKind::Function | ItemKind::Prototype => {
                self.scopes.push(HashMap::new());
                self.rewrite(start..end)?;
                self.scopes.truncate(1);
            }
            ItemKind::Other => match self.reader.text(start) {
                ";" | "precision" | "invariant" => {}
                "const" if is_buffer_setting(self.reader.text(start + 2)) => {}
                _ => {
                    if !self.variables(start..end)? {
                        self.rewrite(start..end)?;
                    }
                }
            },
        }
        Ok(())
    }

    /// Splits `float a = near, b = a;` into declarations and assignments that run before the pack's main function.
    /// naga evaluates values that are not constant, like those of uniforms and textures, but does not store them.
    /// Returns `false` if `range` is something else, or has to stay in one piece.
    fn variables(&mut self, range: Range<usize>) -> Outcome<bool> {
        let mut start = range.start;
        while matches!(self.reader.text(start), "highp" | "mediump" | "lowp") {
            start += 1;
        }
        let Some(first) = self.declared_name(start) else {
            return Ok(false);
        };
        let mut found = Vec::new();
        let mut name = first;
        loop {
            let mut array = name + 1;
            while self.reader.is(array, "[") {
                array = self.reader.after_group(array, range.end);
            }
            let mut value = array..array;
            if self.reader.is(array, "=") {
                value = array + 1..array + 1;
                while value.end < range.end && !matches!(self.reader.text(value.end), "," | ";") {
                    value.end = match self.reader.text(value.end) {
                        "(" | "[" | "{" => self.reader.after_group(value.end, range.end),
                        _ => value.end + 1,
                    };
                }
            }
            let end = value.end;
            found.push((name, array, value));
            if !self.reader.is(end, ",") {
                break;
            }
            name = end + 1;
        }
        // An array without a size gets it from its value, and a list in braces is not an expression.
        let unsized_array = (start..range.end)
            .any(|index| self.reader.is(index, "[") && self.reader.is(index + 1, "]"));
        let braces = found
            .iter()
            .any(|(.., value)| self.reader.is(value.start, "{"));
        if unsized_array || braces || found.iter().all(|(.., value)| value.is_empty()) {
            return Ok(false);
        }
        // `type[size]` before the names is theirs together.
        let size = start + 1..first;
        let shared = found.len() > 1 && self.reader.is(size.start, "[") && size.len() > 3;
        let size = match shared {
            true => Some(self.shared_size(size, true)?),
            false => None,
        };
        for (name, array, value) in found {
            match &size {
                Some(size) => {
                    self.rewrite(start..start + 1)?;
                    self.raw(start, &format!("[{size}]"));
                }
                None => self.rewrite(start..first)?,
            }
            self.name(name);
            self.rewrite(name + 1..array)?;
            self.raw(name, ";");
            if !value.is_empty() {
                let declared = std::mem::take(&mut self.out);
                self.scopes.push(HashMap::new());
                self.name(name);
                self.raw(name, "=");
                self.rewrite(value)?;
                self.raw(name, ";");
                self.scopes.truncate(1);
                let assigned = std::mem::replace(&mut self.out, declared);
                self.initial.extend(assigned);
            }
            self.declare(name, Meaning::Plain);
        }
        Ok(true)
    }

    fn global(&mut self, found: &Declaration) -> Outcome<()> {
        let vertex = self.reader.stage == ShaderStage::Vertex;
        for declarator in &found.names {
            let Some(token) = self.reader.at(declarator.name) else {
                continue;
            };
            let name = token.text.clone();
            if !self.declared.insert(name.clone()) {
                continue;
            }
            match (found.storage, vertex) {
                (Storage::Uniform, _) => self.uniform(&name, found, declarator)?,
                (Storage::Attribute, _) | (Storage::In, true) => {
                    self.attribute(&name, found, declarator)?;
                }
                (Storage::Varying | Storage::Out, true)
                | (Storage::Varying | Storage::In, false) => {
                    self.varying(&name, found, declarator);
                }
                (Storage::Out, false) => self.output(&name, found, declarator)?,
            }
        }
        Ok(())
    }

    /// A private global, which starts as 0.
    fn private(&mut self, found: &Declaration, declarator: &Declarator) {
        let array = declarator.array.clone();
        // `[n]` is as short as the name of a constant.
        let shared = array.start < declarator.name && array.len() > 3;
        let size = shared.then(|| self.shared_size(array.clone(), false));
        self.copy(found.ty);
        self.name(declarator.name);
        match size {
            Some(Ok(size)) => self.raw(array.start, &format!("[{size}]")),
            _ => array.for_each(|index| self.copy(index)),
        }
    }

    fn uniform(
        &mut self,
        name: &Rc<str>,
        found: &Declaration,
        declarator: &Declarator,
    ) -> Outcome<()> {
        let ty = self.reader.text(found.ty).to_owned();
        let global = if ty == "sampler2D" || ty == "sampler2DShadow" {
            let found = texture(name, self.shadows.watershadow);
            match found.filter(|_| declarator.array.is_empty()) {
                Some(texture) if ty == "sampler2D" => Global::Sampler(texture, false),
                Some(texture) if texture.shadow_index().is_some() => Global::Sampler(texture, true),
                Some(_) => Global::Unsupported(format!("\"{name}\" cannot be a {ty}")),
                None => Global::Unsupported(format!("the texture \"{name}\" is not supported")),
            }
        } else if ty.contains("sampler") || ty.contains("image") {
            Global::Unsupported(format!("{ty} uniforms are not supported"))
        } else if let Some(custom) = self.custom.iter().find(|custom| custom.name == **name) {
            // These come before the uniforms we know, since the pack says itself what it wants there.
            let from = custom.ty.name();
            match convert(&custom_value(custom), from, &ty) {
                Some(value) if declarator.array.is_empty() => Global::Value(value),
                _ => {
                    let message = format!("the uniform \"{name}\" is {from}, not {ty}");
                    return Err(self
                        .reader
                        .fault(SourceErrorKind::Validate, found.ty, message));
                }
            }
        } else if let Some((_, from, _)) = UNIFORMS.iter().find(|(known, ..)| **known == **name) {
            match convert(&format!("mako_u_{name}"), from, &ty) {
                Some(value) if declarator.array.is_empty() => Global::Value(value),
                _ => {
                    let message = format!("the uniform \"{name}\" is {from}, not {ty}");
                    return Err(self
                        .reader
                        .fault(SourceErrorKind::Validate, found.ty, message));
                }
            }
        } else {
            warn(&mut self.warnings, || {
                format!("the uniform \"{name}\" is not supported, so it is 0")
            });
            self.private(found, declarator);
            self.rewrite(declarator.value.clone())?;
            self.raw(declarator.name, ";");
            return Ok(());
        };
        self.globals.insert(name.clone(), global);
        Ok(())
    }

    fn attribute(
        &mut self,
        name: &Rc<str>,
        found: &Declaration,
        declarator: &Declarator,
    ) -> Outcome<()> {
        let ty = self.reader.text(found.ty);
        let known = ATTRIBUTES.iter().position(|(known, ..)| **known == **name);
        let known = known.and_then(|index| Some((index, ATTRIBUTES.get(index)?)));
        let Some((index, (_, from, input, _))) = known else {
            warn(&mut self.warnings, || {
                format!("the attribute \"{name}\" is not supported, so it is 0")
            });
            self.private(found, declarator);
            self.raw(declarator.name, ";");
            return Ok(());
        };
        let Some(value) = convert(input, from, ty) else {
            let message = format!("the attribute \"{name}\" is {from}, not {ty}");
            return Err(self
                .reader
                .fault(SourceErrorKind::Validate, found.ty, message));
        };
        self.globals
            .insert(name.clone(), Global::Attribute(index, value));
        Ok(())
    }

    fn varying(&mut self, name: &Rc<str>, found: &Declaration, declarator: &Declarator) {
        let at = declarator.name;
        let Some(link) = self.links.get(&**name).cloned() else {
            self.private(found, declarator);
            self.raw(at, ";");
            return;
        };
        let vertex = self.reader.stage == ShaderStage::Vertex;
        let direction = if vertex { "out" } else { "in" };
        let own = own_name(name);
        let declare = |location: u32, ty: &str, name: &str| {
            let qualifier = link.qualifier;
            format!("layout(location = {location}) {qualifier}{direction} {ty} {name};")
        };
        let Some((ty, count)) = &link.parts else {
            let text = declare(link.location, &link.ty, &own);
            self.raw(at, &text);
            return;
        };
        self.private(found, declarator);
        self.raw(at, ";");
        for part in 0..*count {
            let passed = format!("mako_v_{name}_{part}");
            let text = declare(link.location + part, ty, &passed);
            self.raw(at, &text);
            if vertex {
                self.epilogue += &format!("    {passed} = {own}[{part}];\n");
            } else {
                self.prologue += &format!("    {own}[{part}] = {passed};\n");
            }
        }
    }

    fn output(&mut self, name: &str, found: &Declaration, declarator: &Declarator) -> Outcome<()> {
        let own = own_name(name);
        let value = match self.reader.text(found.ty) {
            "vec4" => own,
            "vec3" => format!("vec4({own}, 1.0)"),
            "vec2" => format!("vec4({own}, 0.0, 1.0)"),
            "float" => format!("vec4({own}, 0.0, 0.0, 1.0)"),
            ty => {
                let message = format!("fragment outputs of type {ty} are not supported");
                return self.reader.unsupported(found.ty, message);
            }
        };
        if !declarator.array.is_empty() {
            let message = "arrays of fragment outputs are not supported";
            return self.reader.unsupported(declarator.name, message);
        }
        let location = found
            .location
            .unwrap_or_else(|| self.outputs.last().map_or(0, |last| last.saturating_add(1)));
        if location as usize >= layout::MAX_DRAW_BUFFERS {
            return self.reader.unsupported(
                declarator.name,
                "fragment output location must be from 0 to 7",
            );
        }
        self.outputs.insert(location);
        self.epilogue += &format!("    mako_out{location} = {value};\n");
        self.private(found, declarator);
        self.raw(declarator.name, ";");
        Ok(())
    }

    /// Is this the type in `type name = ...`, `type name;` or a parameter? Then where is the name?
    fn declared_name(&self, index: usize) -> Option<usize> {
        let reader = &self.reader;
        let ty = reader.at(index).filter(|token| token.is_ident())?;
        if !is_type(&ty.text) && !self.structs.contains(&ty.text) {
            return None;
        }
        let mut name = index + 1;
        if reader.is(name, "[") {
            name = reader.after_group(name, reader.tokens.len());
        }
        self.names_variable(name).then_some(name)
    }

    fn names_variable(&self, index: usize) -> bool {
        let ends = |text: &str| matches!(text, ";" | "=" | "," | ")" | "[");
        self.reader.is_ident(index) && ends(self.reader.text(index + 1))
    }

    fn rewrite(&mut self, range: Range<usize>) -> Outcome<()> {
        let mut index = range.start;
        let mut depth = 0_usize;
        // The bracket depth of the declaration we are in, and its name that is not visible yet.
        let mut declaring: Option<usize> = None;
        let mut pending: Option<usize> = None;
        while index < range.end {
            let Some(token) = self.reader.at(index) else {
                break;
            };
            if token.is_ident() {
                if pending == Some(index) {
                    self.name(index);
                    index += 1;
                    continue;
                }
                if self.reader.is(index.wrapping_sub(1), "struct") {
                    let name = token.text.clone();
                    self.structs.insert(name);
                } else if let Some(name) = self.declared_name(index) {
                    declaring = Some(depth);
                    pending = Some(name);
                }
                index = self.ident(index, range.end)?;
                continue;
            }
            let text = token.text.clone();
            if matches!(&*text, "," | ";" | ")" | "{") && declaring == Some(depth) {
                if let Some(name) = pending.take() {
                    self.declare(name, Meaning::Plain);
                }
                if &*text != "," {
                    declaring = None;
                } else if self.names_variable(index + 1) {
                    pending = Some(index + 1);
                }
            }
            match &*text {
                "(" | "[" => depth += 1,
                ")" | "]" => depth = depth.saturating_sub(1),
                "{" => self.scopes.push(HashMap::new()),
                "}" if self.scopes.len() > 1 => {
                    self.scopes.pop();
                }
                _ => {}
            }
            self.copy(index);
            index += 1;
        }
        Ok(())
    }

    /// Rewrites what starts with the name at `index` and returns what comes after it.
    fn ident(&mut self, index: usize, end: usize) -> Outcome<usize> {
        let next = index + 1;
        let name: Rc<str> = self.reader.text(index).into();
        if self.reader.is(index.wrapping_sub(1), ".") {
            self.name(index);
            return Ok(next);
        }
        let called = self.reader.is(next, "(");
        if called {
            if let Some(call) = texture_function(&name) {
                return self.texture_call(index, call, end);
            }
            if name.starts_with("textureGather")
                || name.starts_with("shadow1D")
                || name.starts_with("shadow2DRect")
            {
                let message = format!("{name} is not supported");
                return self.reader.unsupported(index, message);
            }
            if &*name == "main" && self.scopes.len() == 2 {
                self.has_main = true;
                self.raw(index, "mako_user_main");
                return Ok(next);
            }
            // Outside of functions values have to be constant, which calls of our own function are not.
            if &*name == "dot" && self.scopes.len() > 1 && !self.own_dot {
                self.raw(index, "mako_dot");
                return Ok(next);
            }
        }
        if name.contains("sampler") && self.reader.is_ident(next)
            || matches!(&*name, "sampler2D" | "sampler2DShadow")
        {
            return self.sampler_parameter(index);
        }
        match self.meaning(&name) {
            Some(Meaning::Plain) => {
                self.name(index);
                return Ok(next);
            }
            Some(Meaning::Sampler(sampled)) => {
                let text = format!("{}, {}, {}", sampled.texture, sampled.sampler, sampled.flip);
                self.raw(index, &text);
                return Ok(next);
            }
            None => {}
        }
        match self.globals.get(&name).cloned() {
            Some(Global::Value(value)) => self.raw(index, &value),
            Some(Global::Attribute(attribute, value)) => {
                self.attributes.insert(attribute);
                self.raw(index, &value);
            }
            Some(Global::Sampler(texture, scalar)) => {
                let sampled = self.sampled(texture, scalar);
                if sampled.compare.is_some_and(|compare| !compare.scalar) {
                    let message = format!(
                        "\"{name}\" compares depths here, so it has to be a sampler2DShadow to be passed on"
                    );
                    return self.reader.unsupported(index, message);
                }
                let text = format!("{}, {}, {}", sampled.texture, sampled.sampler, sampled.flip);
                self.raw(index, &text);
            }
            Some(Global::Unsupported(message)) => return self.reader.unsupported(index, message),
            None if name.starts_with("gl_") => return self.builtin(index, &name, end),
            None if &*name == "ftransform" && called => {
                self.attributes.insert(0);
                self.raw(index, "mako_ftransform");
            }
            None if name.starts_with("dFdy") && called => {
                self.raw(index, &format!("-{name}"));
            }
            None => self.name(index),
        }
        Ok(next)
    }

    fn sampler_parameter(&mut self, index: usize) -> Outcome<usize> {
        let ty = self.reader.text(index);
        let sampler = match ty {
            "sampler2D" => "sampler",
            "sampler2DShadow" => "samplerShadow",
            _ => {
                let message = format!("{ty} parameters are not supported");
                return self.reader.unsupported(index, message);
            }
        };
        let compare = (ty == "sampler2DShadow").then_some(Compare {
            texture: None,
            scalar: true,
        });
        if !self.reader.is_ident(index + 1) {
            self.raw(index, &format!("texture2D, {sampler}, float"));
            return Ok(index + 1);
        }
        let name = self.reader.text(index + 1);
        let sampled = Sampled {
            texture: format!("mako_t_{name}"),
            sampler: format!("mako_s_{name}"),
            flip: format!("mako_f_{name}"),
            compare,
        };
        let text = format!(
            "texture2D {}, {sampler} {}, float {}",
            sampled.texture, sampled.sampler, sampled.flip
        );
        self.raw(index, &text);
        self.declare(index + 1, Meaning::Sampler(sampled));
        Ok(index + 2)
    }

    /// `scalar` is whether the texture was declared as `sampler2DShadow`.
    fn sampled(&mut self, texture: Texture, scalar: bool) -> Sampled {
        self.textures.insert(texture);
        let compared = self.shadows.compared.contains(&texture.binding);
        let sampler = if compared {
            "shadow_cmp_sampler"
        } else if texture.is_depth() {
            "nearest_sampler"
        } else {
            "linear_sampler"
        };
        let picture = !compared && self.overridden.contains(&texture.binding);
        let target = texture.is_target() || self.fullscreen && texture.is_source();
        Sampled {
            texture: format!("mako_tex_{}", texture.name),
            sampler: format!("mako_{sampler}"),
            flip: if target && !picture { "1.0" } else { "0.0" }.to_owned(),
            compare: compared.then_some(Compare {
                texture: Some(texture.name),
                scalar,
            }),
        }
    }

    fn texture_call(&mut self, index: usize, call: TextureCall, end: usize) -> Outcome<usize> {
        let open = index + 1;
        let close = self.reader.after_group(open, end);
        let mut args = Vec::new();
        let mut start = open + 1;
        let mut at = start;
        while at < close {
            match self.reader.text(at) {
                "(" | "[" | "{" => {
                    at = self.reader.after_group(at, close);
                    continue;
                }
                "," | ")" => {
                    args.push(start..at);
                    start = at + 1;
                }
                _ => {}
            }
            at += 1;
        }
        let name: Rc<str> = self.reader.text(open + 1).into();
        let sampled = match (self.meaning(&name), self.globals.get(&name)) {
            (Some(Meaning::Sampler(sampled)), _) => Some(sampled.clone()),
            (None, Some(Global::Sampler(texture, scalar))) => {
                let (texture, scalar) = (*texture, *scalar);
                Some(self.sampled(texture, scalar))
            }
            (None, Some(Global::Unsupported(message))) => {
                return self.reader.unsupported(open + 1, message.clone());
            }
            _ => None,
        };
        let sampled = sampled
            .filter(|_| args.first().is_some_and(|first| first.len() == 1))
            .filter(|sampled| !call.shadow || sampled.compare.is_some());
        let Some(sampled) = sampled else {
            let message = format!("\"{name}\" is not a texture this function can read");
            return self.reader.unsupported(open + 1, message);
        };
        let given = args.len();
        let most = usize::from(call.offset)
            + match call.kind {
                CallKind::Size => 2,
                CallKind::Sample if call.offset => 3,
                CallKind::Sample | CallKind::Lod | CallKind::Fetch => 3,
                CallKind::Grad => 4,
            };
        let least = match call.kind {
            CallKind::Size => 1,
            CallKind::Sample if call.offset => 3,
            CallKind::Sample | CallKind::Fetch if !call.offset => 2,
            _ => most,
        };
        if !(least..=most).contains(&given) {
            let message = format!(
                "{} does not take {given} arguments",
                self.reader.text(index)
            );
            return Err(self.reader.fault(SourceErrorKind::Parse, index, message));
        }
        match sampled.compare {
            Some(compare) => self.compare_text(index, call, &sampled, compare, &args)?,
            None => self.texture_text(index, call, &sampled, &args)?,
        }
        Ok(close)
    }

    /// Reads a texture that compares. There is only one mip level to compare with, so levels, biases and
    /// gradients do not matter.
    fn compare_text(
        &mut self,
        at: usize,
        call: TextureCall,
        from: &Sampled,
        compare: Compare,
        args: &[Range<usize>],
    ) -> Outcome<()> {
        let arg = |index: usize| args.get(index).cloned();
        let source = format!("sampler2DShadow({}, {})", from.texture, from.sampler);
        if call.kind == CallKind::Size {
            self.raw(at, &format!("textureSize({source},"));
            return self.wrapped(at, "int(", arg(1), "0", "))");
        }
        if call.kind == CallKind::Fetch {
            let Some(texture) = compare.texture else {
                return self
                    .reader
                    .unsupported(at, "texelFetch cannot read a sampler2DShadow");
            };
            // Each argument once, so that nested reads do not double the code.
            self.raw(at, &format!("mako_texel_flipped_{texture}("));
            self.wrapped(at, "(", arg(1), "", ")")?;
            if call.offset {
                self.wrapped(at, "+ ivec2(", arg(3), "", ")")?;
            }
            self.wrapped(at, ", int(", arg(2), "0", ")")?;
            self.raw(at, &format!(", {})", from.flip));
            return Ok(());
        }
        let scalar = compare.scalar && !call.shadow;
        // The texture's own functions return vectors, those for parameters a float.
        let (open, close) = match (compare.texture, scalar) {
            (Some(texture), true) => (format!("mako_shadow_{texture}("), ").x"),
            (Some(texture), false) => (format!("mako_shadow_{texture}("), ")"),
            (None, scalar) => {
                let (texture, sampler, flip) = (&from.texture, &from.sampler, &from.flip);
                let compare = format!("mako_compare({texture}, {sampler}, {flip},");
                match scalar {
                    true => (compare, ")"),
                    false => (format!("vec4({compare}"), "))"),
                }
            }
        };
        self.raw(at, &open);
        let offset = match call.kind {
            CallKind::Sample => arg(2),
            CallKind::Grad => arg(4),
            _ => arg(3),
        };
        let offset = offset.filter(|_| call.offset);
        if offset.is_some() {
            self.raw(at, "mako_shadow_shift(");
        }
        let project = if call.project {
            "mako_shadow_project("
        } else {
            "("
        };
        self.wrapped(at, project, arg(1), "", ")")?;
        if offset.is_some() {
            self.wrapped(at, ", vec2(", offset, "", ")")?;
            self.raw(at, &format!("/ vec2(textureSize({source}, 0)))"));
        }
        self.raw(at, close);
        Ok(())
    }

    fn texture_text(
        &mut self,
        at: usize,
        call: TextureCall,
        from: &Sampled,
        args: &[Range<usize>],
    ) -> Outcome<()> {
        let arg = |index: usize| args.get(index).cloned();
        let source = format!("sampler2D({}, {})", from.texture, from.sampler);
        let fetch = call.kind == CallKind::Fetch;
        if call.kind == CallKind::Size {
            self.raw(at, &format!("textureSize({source}, "));
            self.wrapped(at, "int(", arg(1), "0", "))")?;
            return Ok(());
        }
        // The offset is the last argument, except that a bias may follow it.
        let (level, offset) = match (call.kind, call.offset) {
            (CallKind::Sample, true) => (arg(3), arg(2)),
            (CallKind::Grad, true) => (arg(2), arg(4)),
            (_, true) => (arg(2), arg(3)),
            (_, false) => (arg(2), None),
        };
        let vertex = self.reader.stage == ShaderStage::Vertex;
        let flips = from.flip != "0.0";
        if fetch && flips {
            // A helper, so that the level is there once and not also in the size of the target.
            let (texture, sampler) = (&from.texture, &from.sampler);
            self.raw(at, &format!("mako_texel_fetch({texture}, {sampler},"));
            self.wrapped(at, "(", arg(1), "", ")")?;
            if let Some(offset) = offset {
                self.wrapped(at, "+ ivec2(", Some(offset), "", ")")?;
            }
            self.wrapped(at, ", int(", level, "0", ")")?;
            self.raw(at, &format!(", {})", from.flip));
            return Ok(());
        }
        let name = match call.kind {
            CallKind::Fetch => "texelFetch",
            CallKind::Grad => "textureGrad",
            CallKind::Sample if !vertex => "texture",
            _ => "textureLod",
        };
        self.raw(at, &format!("{name}({source},"));
        if flips {
            self.raw(at, "mako_uv(");
        }
        self.wrapped(
            at,
            if call.project { "mako_project(" } else { "(" },
            arg(1),
            "",
            ")",
        )?;
        if let Some(offset) = offset {
            let open = if fetch { "+ ivec2(" } else { "+ vec2(" };
            self.wrapped(at, open, Some(offset), "", ")")?;
            if !fetch {
                self.raw(at, &format!("/ vec2(textureSize({source}, 0))"));
            }
        }
        if flips {
            self.raw(at, &format!(", {})", from.flip));
        }
        match call.kind {
            CallKind::Fetch => self.wrapped(at, ", int(", level, "0", ")")?,
            CallKind::Lod => self.wrapped(at, ", float(", level, "0.0", ")")?,
            CallKind::Grad => {
                self.wrapped(at, ", (", level, "", ")")?;
                self.wrapped(at, ", (", arg(3), "", ")")?;
            }
            CallKind::Sample if vertex => self.raw(at, ", 0.0"),
            CallKind::Sample if level.is_some() => {
                self.wrapped(at, ", float(", level, "", ")")?;
            }
            CallKind::Sample | CallKind::Size => {}
        }
        self.raw(at, ")");
        Ok(())
    }

    fn wrapped(
        &mut self,
        at: usize,
        open: &str,
        arg: Option<Range<usize>>,
        otherwise: &str,
        close: &str,
    ) -> Outcome<()> {
        self.raw(at, open);
        match arg {
            Some(arg) => self.rewrite(arg)?,
            None => self.raw(at, otherwise),
        }
        self.raw(at, close);
        Ok(())
    }

    fn builtin(&mut self, index: usize, name: &str, end: usize) -> Outcome<usize> {
        let next = index + 1;
        let vertex = self.reader.stage == ShaderStage::Vertex;
        if let Some(attribute) = ATTRIBUTES.iter().position(|(known, ..)| *known == name)
            && vertex
        {
            self.attributes.insert(attribute);
            let input = ATTRIBUTES
                .get(attribute)
                .map_or("", |(_, _, input, _)| input);
            self.raw(index, input);
            return Ok(next);
        }
        let indexed = self.reader.is(next, "[");
        match name {
            "gl_TextureMatrix" if indexed => {
                let close = self.reader.after_group(next, end);
                let inner = Some(next + 1..close.saturating_sub(1));
                self.wrapped(index, "mako_texture_matrix(", inner, "0", ")")?;
                return Ok(close);
            }
            "gl_Fog" if self.reader.is(next, ".") => {
                let value = match self.reader.text(next + 1) {
                    "color" => "vec4(mako.fog_color.xyz, 1.0)",
                    "density" => "mako.fog_params.z",
                    "start" => "mako.fog_params.x",
                    "end" => "mako.fog_params.y",
                    "scale" => "(1.0 / (mako.fog_params.y - mako.fog_params.x))",
                    other => {
                        let message = format!("gl_Fog.{other} is not supported");
                        return self.reader.unsupported(index, message);
                    }
                };
                self.raw(index, value);
                return Ok(next + 2);
            }
            "gl_FragData" if !vertex => {
                let number = integer(self.reader.text(next + 1)).filter(|_| indexed);
                let number = number.filter(|_| self.reader.is(next + 2, "]"));
                let Some(number @ 0..=7) = number else {
                    let message = "gl_FragData needs a number from 0 to 7";
                    return self.reader.unsupported(index, message);
                };
                self.outputs.insert(number as u32);
                self.raw(index, &format!("mako_out{number}"));
                return Ok(next + 3);
            }
            "gl_FragColor" if !vertex => {
                self.frag_color = true;
                self.outputs.insert(0);
                self.raw(index, "mako_out0");
            }
            "gl_FragCoord" => self.raw(index, "mako_FragCoord"),
            "gl_PointSize" => self.raw(index, "mako_point_size"),
            "gl_VertexID" => self.raw(index, "int(gl_VertexIndex)"),
            "gl_InstanceID" => self.raw(index, "int(gl_InstanceIndex)"),
            "gl_ModelViewMatrixInverse" => self.raw(index, "inverse(mako.model_view)"),
            "gl_ProjectionMatrixInverse" => self.raw(index, "inverse(mako.projection)"),
            "gl_ModelViewProjectionMatrixInverse" => {
                self.raw(index, "inverse(mako.model_view_proj)");
            }
            _ if name.starts_with("gl_MultiTexCoord") => self.raw(index, SAMPLE_COORD_ZERO),
            _ if UNIFORMS.iter().any(|(known, ..)| *known == name) => {
                self.raw(index, &format!("mako_u_{name}"));
            }
            _ => self.copy(index),
        }
        Ok(next)
    }

    /// The shadow maps this stage compares with, by name.
    fn compared(&self) -> impl Iterator<Item = &'static str> {
        let textures = self.textures.iter();
        textures
            .filter(|texture| self.shadows.compared.contains(&texture.binding))
            .map(|texture| texture.name)
    }

    fn header(&self, body: &str) -> String {
        let mut shadows = String::new();
        for name in self.compared() {
            shadows += &shadow_helpers(name);
            let flipped = format!("mako_texel_flipped_{name}");
            if body.contains(&flipped) {
                // texelFetch with the level once, however deep it is.
                shadows += &format!(
                    "vec4 {flipped}(ivec2 at, int level, float flip) {{
    ivec2 size = textureSize(sampler2DShadow(mako_tex_{name}, mako_shadow_cmp_sampler), level);
    return mako_texel_{name}(mako_texel(at, size, flip), level);
}}
"
                );
            }
        }
        if !shadows.is_empty() || body.contains("mako_compare(") {
            shadows.insert_str(0, &compare_helper(self.reader.stage == ShaderStage::Vertex));
        }
        let uses = |name: &str| body.contains(name) || shadows.contains(name);
        let mut header = String::from("#version 450 core\n");
        header += layout::GLOBALS_GLSL;
        let mut aliases = String::new();
        for (name, _, value) in UNIFORMS {
            if value != "mako_texture_matrix" {
                aliases += &format!("#define mako_u_{name} {value}\n");
            }
        }
        for (name, text) in HELPERS {
            // The projection aliases bring in the depth matrices.
            let by_alias = match name {
                "mako_depth_to_gl" => {
                    uses("mako_u_gbufferProjection")
                        || uses("mako_u_gbufferPreviousProjection")
                        || uses("mako_u_shadowProjection")
                }
                "mako_depth_from_gl" => {
                    uses("mako_u_gbufferProjectionInverse")
                        || uses("mako_u_shadowProjectionInverse")
                }
                _ => false,
            };
            if by_alias || uses(name) {
                header += text;
            }
        }
        header += &aliases;
        let group = layout::TEXTURES_GROUP;
        for Texture { name, binding } in &self.textures {
            header += &format!(
                "layout(set = {group}, binding = {binding}) uniform texture2D mako_tex_{name};\n"
            );
        }
        for (ty, name, binding) in [
            (
                "sampler",
                "mako_linear_sampler",
                layout::LINEAR_SAMPLER_BINDING,
            ),
            (
                "sampler",
                "mako_nearest_sampler",
                layout::NEAREST_SAMPLER_BINDING,
            ),
            (
                "samplerShadow",
                "mako_shadow_cmp_sampler",
                layout::SHADOW_CMP_SAMPLER_BINDING,
            ),
        ] {
            if uses(name) {
                header +=
                    &format!("layout(set = {group}, binding = {binding}) uniform {ty} {name};\n");
            }
        }
        header += &shadows;
        for (_, ty, input, location) in self
            .attributes
            .iter()
            .filter_map(|index| ATTRIBUTES.get(*index))
        {
            header += &format!("layout(location = {location}) in {ty} {input};\n");
        }
        for output in &self.outputs {
            // Writes without a draw buffer go nowhere.
            let target = match self.attachment(*output) {
                Some(location) => format!("layout(location = {location}) out "),
                None => String::new(),
            };
            header += &format!("{target}vec4 mako_out{output};\n");
        }
        if body.contains("mako_ftransform") {
            header +=
                "vec4 mako_ftransform() { return mako.model_view_proj * mako_in_position; }\n";
        }
        header
    }

    /// Where `gl_FragData[output]` goes, if anywhere.
    fn attachment(&self, output: u32) -> Option<u8> {
        self.attachments.get(output as usize).copied().flatten()
    }
}

/// One stage as GLSL 450, and what it needs.
struct Stage {
    glsl: String,
    /// The original file and line of each line of `glsl`.
    lines: Vec<Option<(u32, u32)>>,
    textures: BTreeSet<Texture>,
    attributes: Vec<u32>,
    outputs: Vec<u8>,
    warnings: Vec<String>,
}

/// The name of a function or prototype and the number of its parameters.
fn signature<'a>(reader: &'a Reader, item: &Item) -> Option<(&'a str, usize, usize)> {
    let open = item.range.clone().find(|at| reader.is(*at, "("))?;
    let name = reader.text(open.checked_sub(1)?);
    let close = reader.after_group(open, item.range.end);
    let mut parameters = 0;
    let mut depth = 0_usize;
    for at in open + 1..close.saturating_sub(1) {
        match reader.text(at) {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "," if depth == 0 => parameters += 1,
            "void" if at == open + 1 && close == open + 3 => return Some((name, 0, close)),
            _ if parameters == 0 => parameters = 1,
            _ => {}
        }
    }
    Some((name, parameters, close))
}

/// naga takes time that grows with the square of the number of global array declarations (20,000 take 20 s),
/// so a stage may only have [`MAX_GLOBAL_ARRAYS`]. The six packs we test with have 8 at most.
fn check_global_arrays(reader: &Reader, items: &[Item]) -> Outcome<()> {
    let mut arrays = 0_usize;
    for item in items.iter().filter(|item| item.kind == ItemKind::Other) {
        // `type[n] a, b` can become a declaration of its own for each name, so then each name counts.
        let (mut brackets, mut names, mut depth) = (0_usize, 1_usize, 0_usize);
        for at in item.range.clone() {
            match reader.text(at) {
                "[" if depth == 0 => {
                    brackets += 1;
                    depth += 1;
                }
                "," if depth == 0 => names += 1,
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        if brackets > 0 {
            arrays = arrays.saturating_add(brackets).saturating_add(names - 1);
        }
        if arrays > MAX_GLOBAL_ARRAYS {
            return reader.unsupported(item.range.start, "there are too many global arrays");
        }
    }
    Ok(())
}

/// GLSL has no recursion, and naga panics on it, so a function that calls itself, directly or through others,
/// is an error before naga sees it. Functions are told apart by name and number of parameters. Calls to
/// overloads with as many parameters are left out here; [`check_calls`] finds what they do in naga's module.
fn check_recursion(reader: &Reader, items: &[Item]) -> Outcome<()> {
    let mut nodes: HashMap<(&str, usize), Vec<usize>> = HashMap::new();
    let mut names: HashSet<&str> = HashSet::new();
    let mut bodies = Vec::new();
    for item in items.iter().filter(|item| item.kind != ItemKind::Other) {
        let Some((name, parameters, close)) = signature(reader, item) else {
            continue;
        };
        names.insert(name);
        if item.kind == ItemKind::Function {
            nodes
                .entry((name, parameters))
                .or_default()
                .push(bodies.len());
            bodies.push((name, item.range.start, close..item.range.end));
        }
    }
    // The functions each one calls, by node.
    let mut calls: Vec<Vec<usize>> = vec![Vec::new(); bodies.len()];
    for (caller, (_, _, body)) in bodies.iter().enumerate() {
        // An open bracket, the function it calls if any, and how many arguments it has so far.
        let mut open: Vec<(Option<&str>, usize)> = Vec::new();
        for at in body.clone() {
            let text = reader.text(at);
            if !matches!(text, ")" | "]" | "}" | ",")
                && let Some((_, arguments)) = open.last_mut()
            {
                *arguments = (*arguments).max(1);
            }
            match text {
                "(" => {
                    let before = at.checked_sub(1).map(|before| reader.text(before));
                    let callee = before.filter(|before| names.contains(before));
                    open.push((callee, 0));
                }
                "[" | "{" => open.push((None, 0)),
                ")" | "]" | "}" => {
                    if let Some((Some(callee), arguments)) = open.pop() {
                        // Overloads with as many parameters need the types of the arguments to tell apart, so
                        // those calls are left to the check of naga's module.
                        let called = nodes
                            .get(&(callee, arguments))
                            .filter(|called| called.len() == 1);
                        let list = calls.get_mut(caller);
                        if let Some((called, list)) = called.zip(list) {
                            list.extend(called);
                        }
                    }
                }
                "," => {
                    if let Some((_, arguments)) = open.last_mut() {
                        *arguments += 1;
                    }
                }
                _ => {}
            }
        }
    }
    // Depth-first without recursion: 0 not seen, 1 on the path, 2 done.
    let mut state = vec![0_u8; bodies.len()];
    for start in 0..bodies.len() {
        if state.get(start) != Some(&0) {
            continue;
        }
        let mut stack = vec![(start, 0_usize)];
        if let Some(first) = state.get_mut(start) {
            *first = 1;
        }
        while let Some((node, next)) = stack.last_mut() {
            let node = *node;
            let Some(&called) = calls.get(node).and_then(|calls| calls.get(*next)) else {
                if let Some(done) = state.get_mut(node) {
                    *done = 2;
                }
                stack.pop();
                continue;
            };
            *next += 1;
            match state.get(called) {
                Some(1) => {
                    let (name, at) = bodies
                        .get(called)
                        .map_or(("a function", 0), |(name, at, _)| (*name, *at));
                    let message =
                        format!("\"{name}\" calls itself, and GLSL does not allow recursion");
                    return Err(reader.fault(SourceErrorKind::Validate, at, message));
                }
                Some(0) => {
                    if let Some(seen) = state.get_mut(called) {
                        *seen = 1;
                    }
                    stack.push((called, 0));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// The items as they are, unless there are prototypes. Then the prototypes go and each function comes after
/// those it calls, since naga needs that order: its validator panics on a call to a function that comes later,
/// which a prototype allows. naga also only learns from a function's body whether a sampler parameter compares.
/// Functions keep the order of the file where they can, so overloads that call each other stay as they are.
fn item_order<'a>(items: &'a [Item], reader: &Reader) -> Vec<&'a Item> {
    if !items.iter().any(|item| item.kind == ItemKind::Prototype) {
        return items.iter().collect();
    }
    let mut functions: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, item) in items.iter().enumerate() {
        if item.kind == ItemKind::Function {
            let name = reader.text(item.range.start + 1);
            functions.entry(name).or_default().push(index);
        }
    }
    let others = items.iter().filter(|item| item.kind == ItemKind::Other);
    let mut order: Vec<&Item> = others.collect();
    let mut seen = HashSet::new();
    // An item comes up twice: first to put what it calls on top of it, then to be added.
    let mut stack: Vec<(usize, bool)> = (0..items.len()).rev().map(|at| (at, false)).collect();
    while let Some((index, ready)) = stack.pop() {
        let function = items.get(index);
        let Some(item) = function.filter(|item| item.kind == ItemKind::Function) else {
            continue;
        };
        if ready {
            order.push(item);
        } else if seen.insert(index) {
            stack.push((index, true));
            let calls = item.range.clone().filter(|at| reader.is(at + 1, "("));
            for called in calls.filter_map(|at| functions.get(reader.text(at))) {
                stack.extend(called.iter().map(|index| (*index, false)));
            }
        }
    }
    order
}

/// `value` in the range of its buffer, if that has one.
fn clamped(clamp: OutputClamp, value: &str) -> Option<String> {
    match clamp {
        OutputClamp::None => None,
        OutputClamp::Unorm => Some(format!("clamp({value}, 0.0, 1.0)")),
        OutputClamp::Snorm => Some(format!("clamp({value}, -1.0, 1.0)")),
        OutputClamp::NonNegative => Some(format!("max({value}, 0.0)")),
    }
}

fn rewrite_stage(
    reader: Reader,
    items: &[Item],
    links: &HashMap<String, Link>,
    shadows: &Shadows,
    attachments: &[Option<u8>],
    options: &TranslateOptions,
) -> Outcome<Stage> {
    let vertex = reader.stage == ShaderStage::Vertex;
    let own_dot = items
        .iter()
        .any(|item| item.kind != ItemKind::Other && reader.is(item.range.start + 1, "dot"));
    let mut this = Rewriter {
        reader,
        links,
        shadows,
        attachments,
        fullscreen: options.fullscreen,
        custom: options.custom,
        overridden: options.overridden,
        own_dot,
        globals: HashMap::new(),
        scopes: vec![HashMap::new()],
        structs: HashSet::new(),
        declared: HashSet::new(),
        out: Vec::new(),
        initial: Vec::new(),
        textures: BTreeSet::new(),
        attributes: BTreeSet::new(),
        outputs: BTreeSet::new(),
        frag_color: false,
        prologue: String::new(),
        epilogue: String::new(),
        has_main: false,
        warnings: Vec::new(),
        sizes: HashMap::new(),
    };
    for item in item_order(items, &this.reader) {
        this.item(item)?;
    }
    if !this.has_main {
        let message = "there is no main function";
        return Err(Fault {
            line: None,
            ..this.reader.fault(SourceErrorKind::Parse, 0, message)
        });
    }
    if vertex {
        this.epilogue += "    gl_Position.z = (gl_Position.z + gl_Position.w) * 0.5;\n";
    }
    if this.frag_color {
        // gl_FragColor goes to every draw buffer.
        for output in 1..this.attachments.len() as u32 {
            if this.outputs.insert(output) {
                this.epilogue += &format!("    mako_out{output} = mako_out0;\n");
            }
        }
    }
    // The pack's own main has returned by now, wherever it did.
    for output in &this.outputs {
        let clamp = this.attachment(*output).and_then(|location| {
            let clamp = options.clamps.get(usize::from(location))?;
            clamped(*clamp, &format!("mako_out{output}"))
        });
        if let Some(clamp) = clamp {
            this.epilogue += &format!("    mako_out{output} = {clamp};\n");
        }
    }
    if !this.initial.is_empty() {
        // After the varyings, which the values can use, and before everything else.
        this.prologue += "    mako_init_globals();\n";
        this.raw(0, "void mako_init_globals() {");
        let initial = std::mem::take(&mut this.initial);
        this.out.extend(initial);
        this.raw(0, "}");
    }
    let (body, places) = render(&this.out);
    let header = this.header(&body);
    let mut lines = vec![None; header.matches('\n').count()];
    lines.extend(places.into_iter().map(Some));
    let (prologue, epilogue) = (&this.prologue, &this.epilogue);
    let glsl =
        format!("{header}{body}void main() {{\n{prologue}    mako_user_main();\n{epilogue}}}\n");
    let outputs = this.outputs.iter();
    let outputs = outputs.filter_map(|output| this.attachment(*output));
    Ok(Stage {
        glsl,
        lines,
        outputs: outputs.collect(),
        attributes: this
            .attributes
            .iter()
            .filter_map(|index| ATTRIBUTES.get(*index).map(|(.., location)| *location))
            .collect(),
        textures: this.textures,
        warnings: this.warnings,
    })
}

fn causes(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text += &format!(": {cause}");
        source = cause.source();
    }
    text
}

/// naga's validator indexes the functions a function calls by handle, and panics on a callee that does not come
/// before its caller, which every cycle of calls has. So that is an error here, after parsing and before
/// validation. The name of the function that is called too early, if there is one.
fn check_calls(module: &naga::Module) -> Option<(String, naga::Span)> {
    for (caller, function) in module.functions.iter() {
        let mut blocks = vec![&function.body];
        while let Some(block) = blocks.pop() {
            for statement in block.iter() {
                match statement {
                    naga::Statement::Call { function, .. }
                        if function.index() >= caller.index() =>
                    {
                        let called = module.functions.try_get(*function).ok();
                        let name = called.and_then(|called| called.name.clone());
                        let span = module.functions.get_span(caller);
                        return Some((name.unwrap_or_else(|| "a function".to_owned()), span));
                    }
                    naga::Statement::Block(block) => blocks.push(block),
                    naga::Statement::If { accept, reject, .. } => blocks.extend([accept, reject]),
                    naga::Statement::Switch { cases, .. } => {
                        blocks.extend(cases.iter().map(|case| &case.body));
                    }
                    naga::Statement::Loop {
                        body, continuing, ..
                    } => blocks.extend([body, continuing]),
                    _ => {}
                }
            }
        }
    }
    None
}

fn to_wgsl(stage: &Stage, kind: ShaderStage, files: &[String]) -> Outcome<String> {
    let place = |span: naga::Span| -> Option<(u32, u32)> {
        let start = span.to_range()?.start.min(stage.glsl.len());
        let before = stage.glsl.as_bytes().get(..start)?;
        let line = before.iter().filter(|byte| **byte == b'\n').count();
        stage.lines.get(line).copied().flatten()
    };
    let fault = |kind, message: String, place: Option<(u32, u32)>| Fault {
        kind,
        file: place
            .and_then(|(file, _)| files.get(file as usize))
            .or(files.first())
            .cloned()
            .unwrap_or_default(),
        line: place.map(|(_, line)| line),
        message,
    };
    let parsed = naga::front::glsl::Frontend::default().parse(&kind.into(), &stage.glsl);
    let mut module = parsed.map_err(|errors| {
        let placed = errors
            .errors
            .iter()
            .map(|error| (error, place(error.meta)))
            .collect::<Vec<_>>();
        let first = placed.iter().find(|(_, place)| place.is_some());
        let (message, place) = first
            .or(placed.first())
            .map_or_else(Default::default, |(error, place)| {
                (error.to_string(), *place)
            });
        fault(SourceErrorKind::Parse, message, place)
    })?;
    if let Some((name, span)) = check_calls(&module) {
        let message = format!(
            "\"{name}\" calls itself, directly or through other functions; GLSL does not allow recursion"
        );
        return Err(fault(SourceErrorKind::Validate, message, place(span)));
    }
    for entry in &mut module.entry_points {
        entry.name = match kind {
            ShaderStage::Vertex => layout::VERTEX_ENTRY,
            _ => layout::FRAGMENT_ENTRY,
        }
        .to_owned();
    }
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|error| {
        // The function's own span is in here too, but it starts before what is wrong in it.
        let spans = error.spans().filter_map(|(span, _)| {
            let place = place(*span)?;
            Some((span.to_range()?.start, place))
        });
        let place = spans
            .max_by_key(|(start, _)| *start)
            .map(|(_, place)| place);
        fault(SourceErrorKind::Validate, causes(error.as_inner()), place)
    })?;
    let flags = naga::back::wgsl::WriterFlags::empty();
    naga::back::wgsl::write_string(&module, &info, flags)
        .map_err(|error| fault(SourceErrorKind::Write, causes(&error), None))
}

/// What a constant like `colortex1Format` sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Format,
    Clear,
    ClearColor,
    Mipmap,
}

fn buffer_setting(name: &str) -> Option<(u8, Setting)> {
    [
        ("ClearColor", Setting::ClearColor),
        ("Clear", Setting::Clear),
        ("Format", Setting::Format),
        ("MipmapEnabled", Setting::Mipmap),
    ]
    .into_iter()
    .find_map(|(suffix, setting)| Some((color_target(name.strip_suffix(suffix)?)?, setting)))
}

/// Constants that are only for us. Their values can be names that GLSL does not know.
fn is_buffer_setting(name: &str) -> bool {
    let shadow = matches!(name, "shadowcolor0Format" | "shadowcolor1Format");
    shadow || buffer_setting(name).is_some()
}

/// `const` settings of a `colortexN`, as far as the pack has them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BufferSettings {
    /// The OpenGL name, like `RGBA16F`. OptiFine's default is `RGBA`.
    pub format: Option<String>,
    pub clear: Option<bool>,
    pub clear_color: Option<[f32; 4]>,
    /// `colortexNMipmapEnabled`
    pub mipmap: Option<bool>,
}

impl BufferSettings {
    pub fn buffer_format(&self) -> Option<BufferFormat> {
        self.format.as_deref().and_then(BufferFormat::parse)
    }
}

/// The name and the value of every `const type name = value;`. A value also ends at the next `const`, which
/// cannot be in it, so that no token is looked at for more than one constant.
fn constants(tokens: &[Token]) -> impl Iterator<Item = (&str, &[Token])> {
    let starts = tokens.iter().enumerate().filter(|(_, t)| t.is("const"));
    starts.filter_map(|(at, _)| {
        let [name, equals, value @ ..] = tokens.get(at + 2..)? else {
            return None;
        };
        let end = value
            .iter()
            .position(|token| token.is(";") || token.is("const"));
        let value = value.get(..end.unwrap_or(value.len()))?;
        (equals.is("=") && !value.is_empty()).then_some((&*name.text, value))
    })
}

fn known_format(name: &str, buffer: &str) -> Option<BufferFormat> {
    let format = BufferFormat::parse(name);
    if format.is_none() {
        log::warn!("{buffer} has the unknown format \"{name}\", which is ignored");
    }
    format
}

fn color(value: &[Token]) -> [f32; 4] {
    let mut color = [0.0; 4];
    let mut parts = color.iter_mut();
    let mut sign = 1.0;
    for token in value {
        if token.is("-") {
            sign = -1.0;
        } else if token.kind == Kind::Number {
            let number = token.text.trim_end_matches(['f', 'F']).parse::<f32>();
            if let Some((part, number)) = parts.next().zip(number.ok()) {
                *part = sign * number;
            }
            sign = 1.0;
        }
    }
    color
}

fn read_settings(tokens: &[Token], into: &mut BTreeMap<u8, BufferSettings>) {
    for (name, value) in constants(tokens) {
        let Some((buffer, setting)) = buffer_setting(name) else {
            continue;
        };
        let settings = into.entry(buffer).or_default();
        let on = value.first().is_some_and(|value| !value.is("false"));
        match setting {
            Setting::Format => {
                let format = value.first().map_or("", |value| &value.text);
                if known_format(format, &format!("colortex{buffer}")).is_some() {
                    settings.format = Some(format.to_owned());
                }
            }
            Setting::Clear => settings.clear = Some(on),
            Setting::Mipmap => settings.mipmap = Some(on),
            Setting::ClearColor => settings.clear_color = Some(color(value)),
        }
    }
}

/// The mipmap switches in a vertex shader. What the fragment shader says about the same buffer goes first.
pub(crate) fn read_vertex_mipmaps(source: &Preprocessed, into: &mut BTreeMap<u8, BufferSettings>) {
    let comments = source.comments.iter().filter_map(|comment| {
        let body = comment_text(comment)?;
        Some(lex(body, comment.file, comment.line))
    });
    let comments: Vec<_> = comments.collect();
    let mut found = BTreeMap::new();
    for tokens in comments.iter().chain([&source.tokens]) {
        for (name, value) in constants(tokens) {
            if let Some((buffer, Setting::Mipmap)) = buffer_setting(name) {
                found.insert(buffer, value.first().is_some_and(|v| !v.is("false")));
            }
        }
    }
    for (buffer, on) in found {
        into.entry(buffer).or_default().mipmap.get_or_insert(on);
    }
}

/// `text` of a comment like `/* GAUX4FORMAT:RGBA32F */`.
fn read_old_format(text: &str, into: &mut BTreeMap<u8, BufferSettings>) {
    let Some((name, format)) = text.split_once(':') else {
        return;
    };
    let buffer = name.trim().strip_suffix("FORMAT").map(str::to_lowercase);
    let Some(buffer) = buffer.and_then(|name| color_target(&name)) else {
        return;
    };
    let format = format.trim();
    if known_format(format, &format!("colortex{buffer}")).is_some() {
        into.entry(buffer).or_default().format = Some(format.to_owned());
    }
}

/// The inside of a `/* */` comment.
fn comment_text(comment: &Token) -> Option<&str> {
    let body = comment.text.strip_prefix("/*")?;
    Some(body.trim_end_matches("*/"))
}

/// The largest shadow map that every GPU we run on can have.
const MAX_SHADOW_RESOLUTION: f32 = 16384.0;

/// A single number, maybe in parentheses. Nothing for calculations.
fn number(value: &[Token]) -> Option<f32> {
    let mut parts = value
        .iter()
        .filter(|token| !token.is("(") && !token.is(")"))
        .peekable();
    let sign = match parts.next_if(|token| token.is("-") || token.is("+")) {
        Some(sign) if sign.is("-") => -1.0,
        _ => 1.0,
    };
    let number = parts.next().filter(|token| token.kind == Kind::Number)?;
    let number = number.text.trim_end_matches(['f', 'F']);
    let number = number.parse::<f32>().ok().filter(|n| n.is_finite())?;
    parts.next().is_none().then_some(sign * number)
}

fn set_shadow_number(name: &str, value: f32, into: &mut ShadowConfig) {
    match name {
        "shadowMapResolution" if (1.0..=MAX_SHADOW_RESOLUTION).contains(&value) => {
            into.resolution = value as u32;
        }
        "shadowDistance" if value > 0.0 => into.distance = value,
        "shadowDistanceRenderMul" => into.distance_render_mul = value,
        "shadowMapFov" if value > 0.0 && value < 180.0 => into.fov = Some(value),
        "shadowIntervalSize" if value >= 0.0 => into.interval_size = value,
        "sunPathRotation" => into.sun_path_rotation = value,
        _ => {}
    }
}

fn set_shadow_switch(name: &str, on: bool, into: &mut ShadowConfig) {
    // Packs write both `shadowcolor0` and `shadowColor0`.
    let name = name.replace("shadowColor", "shadowcolor");
    match name.as_str() {
        "shadowHardwareFiltering" => into.hardware_filtering = [on; 2],
        "generateShadowMipmap" | "shadowtexMipmap" => into.mipmap = [on; 2],
        "generateShadowColorMipmap" => into.color_mipmap = [on; 2],
        "shadowtexNearest" => into.nearest = [on; 2],
        name => {
            let (field, index) = match name {
                "shadowHardwareFiltering0" => (&mut into.hardware_filtering, 0),
                "shadowHardwareFiltering1" => (&mut into.hardware_filtering, 1),
                "shadowtex0Mipmap" => (&mut into.mipmap, 0),
                "shadowtex1Mipmap" => (&mut into.mipmap, 1),
                "shadowtex0Nearest" | "shadow0MinMagNearest" => (&mut into.nearest, 0),
                "shadowtex1Nearest" | "shadow1MinMagNearest" => (&mut into.nearest, 1),
                "shadowcolor0Mipmap" => (&mut into.color_mipmap, 0),
                "shadowcolor1Mipmap" => (&mut into.color_mipmap, 1),
                "shadowcolor0Nearest" | "shadowcolor0MinMagNearest" => (&mut into.color_nearest, 0),
                "shadowcolor1Nearest" | "shadowcolor1MinMagNearest" => (&mut into.color_nearest, 1),
                "shadowcolor0Clear" => (&mut into.color_clear, 0),
                "shadowcolor1Clear" => (&mut into.color_clear, 1),
                _ => return,
            };
            if let Some(slot) = field.get_mut(index) {
                *slot = on;
            }
        }
    }
}

fn read_shadow_constants(tokens: &[Token], into: &mut ShadowConfig) {
    for (name, value) in constants(tokens) {
        for (index, buffer) in ["shadowcolor0", "shadowcolor1"].into_iter().enumerate() {
            match name.strip_prefix(buffer) {
                Some("Format") => {
                    let format = value.first().map_or("", |value| &value.text);
                    let format = known_format(format, buffer);
                    if let Some(slot) = into.color_format.get_mut(index)
                        && format.is_some()
                    {
                        *slot = format;
                    }
                }
                Some("ClearColor") => {
                    if let Some(slot) = into.color_clear_color.get_mut(index) {
                        *slot = Some(color(value));
                    }
                }
                _ => {}
            }
        }
        if let [switch] = value
            && (switch.is("true") || switch.is("false"))
        {
            set_shadow_switch(name, switch.is("true"), into);
        } else if let Some(value) = number(value) {
            set_shadow_number(name, value, into);
        }
    }
}

/// The shadow settings in a program. They are for the whole pack, so the last program that has one decides.
pub(crate) fn read_shadow(source: &Preprocessed, into: &mut ShadowConfig) {
    for comment in &source.comments {
        let Some(body) = comment_text(comment) else {
            continue;
        };
        let tokens = lex(body, comment.file, comment.line);
        read_shadow_constants(&tokens, into);
        if let [name, colon, value @ ..] = tokens.as_slice()
            && colon.is(":")
        {
            let name = match &*name.text {
                "SHADOWRES" => "shadowMapResolution",
                "SHADOWHPL" => "shadowDistance",
                "SHADOWFOV" => "shadowMapFov",
                _ => continue,
            };
            if let Some(value) = number(value) {
                set_shadow_number(name, value, into);
            }
        }
    }
    read_shadow_constants(&source.tokens, into);
}

/// `noiseTextureResolution` in one stage of a program. As with the shadow settings, the last one decides.
pub(crate) fn read_noise_resolution(source: &Preprocessed, into: &mut u32) {
    for (name, value) in constants(&source.tokens) {
        if name == "noiseTextureResolution"
            && let Some(value) = number(value)
        {
            // The cast turns what is below 0 into 0.
            let (least, most) = layout::NOISE_RESOLUTIONS.into_inner();
            *into = (value as u32).clamp(least, most);
        }
    }
}

pub(crate) struct Directives {
    pub draw_buffers: Vec<u8>,
    /// See [`TranslateOptions::attachments`].
    pub attachments: Vec<Option<u8>>,
    pub settings: BTreeMap<u8, BufferSettings>,
    pub warnings: Vec<String>,
}

/// The settings in a fragment shader: some are code, some are in comments. The last one counts. `buffers` is
/// how many buffers the program could draw to. Others are an error, unless `drop_unbacked` leaves them out.
pub(crate) fn directives(
    source: &Preprocessed,
    buffers: u32,
    drop_unbacked: bool,
) -> Result<Directives, Fault> {
    let mut found = Directives {
        draw_buffers: vec![0],
        attachments: vec![Some(0)],
        settings: BTreeMap::new(),
        warnings: Vec::new(),
    };
    for comment in &source.comments {
        let Some(body) = comment_text(comment) else {
            continue;
        };
        read_settings(&lex(body, comment.file, comment.line), &mut found.settings);
        let text = body.trim();
        read_old_format(text, &mut found.settings);
        let list: Option<Vec<&str>> = if let Some(list) = text.strip_prefix("DRAWBUFFERS:") {
            Some(list.trim().split("").filter(|c| !c.is_empty()).collect())
        } else {
            text.strip_prefix("RENDERTARGETS:")
                .map(|list| list.split(',').map(str::trim).collect())
        };
        let Some(list) = list else { continue };
        let mut draws = Vec::new();
        let mut attachments = Vec::new();
        // Each buffer once, however often the list names it.
        let mut dropped = BTreeSet::new();
        for name in &list {
            let buffer = name.parse::<u8>().ok();
            if let Some(buffer) = buffer.filter(|n| drop_unbacked && u32::from(*n) >= buffers) {
                // gl_FragData has no more places than draw buffers, so later ones have none to keep.
                if attachments.len() < layout::MAX_DRAW_BUFFERS {
                    attachments.push(None);
                }
                dropped.insert(buffer);
                continue;
            }
            let buffer = buffer.filter(|n| u32::from(*n) < buffers);
            let room = attachments.len() < layout::MAX_DRAW_BUFFERS;
            match buffer.filter(|buffer| room && !draws.contains(buffer)) {
                Some(buffer) => {
                    attachments.push(Some(draws.len() as u8));
                    draws.push(buffer);
                }
                None => {
                    return Err(Fault {
                        kind: SourceErrorKind::Unsupported,
                        file: source
                            .files
                            .get(comment.file as usize)
                            .cloned()
                            .unwrap_or_default(),
                        line: Some(comment.line),
                        message: format!(
                            "cannot draw to the buffers in \"{}\"",
                            shorten(text.to_owned())
                        ),
                    });
                }
            }
        }
        found.draw_buffers = draws;
        found.attachments = attachments;
        found.warnings.clear();
        if !dropped.is_empty() {
            let dropped: Vec<String> = dropped.iter().map(u8::to_string).collect();
            let missing = match dropped.as_slice() {
                [one] => format!("there is no buffer {one}"),
                _ => format!("there are no buffers {}", dropped.join(", ")),
            };
            let quoted = shorten(text.to_owned());
            found.warnings.push(shorten(format!(
                "{missing} to draw to, so \"{quoted}\" goes without it"
            )));
        }
    }
    read_settings(&source.tokens, &mut found.settings);
    Ok(found)
}

/// A program that went through the whole translation.
pub(crate) struct Translated {
    pub vertex_wgsl: String,
    pub fragment_wgsl: String,
    pub outputs: Vec<u8>,
    pub vertex_inputs: Vec<u32>,
    pub textures: Vec<u32>,
    /// Those of `textures` that are depth textures, because the program compares with them.
    pub comparisons: Vec<u32>,
    pub warnings: Vec<String>,
}

pub(crate) struct TranslateOptions<'a> {
    /// The attachment that each `gl_FragData` goes to. `None` is for buffers that do not exist.
    pub attachments: &'a [Option<u8>],
    /// What each attachment does to the colors it gets. Those without an entry keep them.
    pub clamps: &'a [OutputClamp],
    /// The settings of the whole pack.
    pub shadow: &'a ShadowConfig,
    /// Whether the program draws over the whole screen, so that `texture` is `colortex0`.
    pub fullscreen: bool,
    /// The uniforms the pack defines itself in `shaders.properties`.
    pub custom: &'a [CustomUniformSlot],
    /// The bindings that read a picture of the pack instead, unless the program compares with them. The first row
    /// of a picture is at v = 0.
    pub overridden: &'a BTreeSet<u32>,
}

/// `dump` gets each stage's name and code as soon as it exists, so also when the next step fails.
pub(crate) fn translate(
    mut vertex: Preprocessed,
    mut fragment: Preprocessed,
    options: &TranslateOptions,
    dump: &mut dyn FnMut(&str, &str),
    budget: &mut Budget,
) -> Result<Translated, Fault> {
    name_legacy_varyings(&mut vertex.tokens, ShaderStage::Vertex);
    name_legacy_varyings(&mut fragment.tokens, ShaderStage::Fragment);
    let vertex_reader = Reader {
        stage: ShaderStage::Vertex,
        tokens: &vertex.tokens,
        files: &vertex.files,
    };
    let fragment_reader = Reader {
        stage: ShaderStage::Fragment,
        tokens: &fragment.tokens,
        files: &fragment.files,
    };
    vertex_reader.check_nesting()?;
    fragment_reader.check_nesting()?;
    vertex_reader.check_structs()?;
    fragment_reader.check_structs()?;
    let vertex_items = vertex_reader.items()?;
    let fragment_items = fragment_reader.items()?;
    check_recursion(&vertex_reader, &vertex_items)?;
    check_recursion(&fragment_reader, &fragment_items)?;
    check_global_arrays(&vertex_reader, &vertex_items)?;
    check_global_arrays(&fragment_reader, &fragment_items)?;
    let mut warnings = Vec::new();
    let links = link(
        (&vertex_reader, &vertex_items),
        (&fragment_reader, &fragment_items),
        &mut warnings,
    )?;
    let shadows = Shadows::find(
        [
            (&vertex_reader, &vertex_items),
            (&fragment_reader, &fragment_items),
        ],
        options.shadow,
    );
    let too_large = |files: &[String]| Fault {
        kind: SourceErrorKind::Unsupported,
        file: files.first().cloned().unwrap_or_default(),
        line: None,
        message: "the translated code of the pack is too large".to_owned(),
    };
    let vertex_stage = rewrite_stage(vertex_reader, &vertex_items, &links, &shadows, &[], options)?;
    budget
        .output(vertex_stage.glsl.len())
        .ok_or_else(|| too_large(&vertex.files))?;
    dump("vsh.glsl", &vertex_stage.glsl);
    let fragment_stage = rewrite_stage(
        fragment_reader,
        &fragment_items,
        &links,
        &shadows,
        options.attachments,
        options,
    )?;
    budget
        .output(fragment_stage.glsl.len())
        .ok_or_else(|| too_large(&fragment.files))?;
    dump("fsh.glsl", &fragment_stage.glsl);
    let vertex_wgsl = to_wgsl(&vertex_stage, ShaderStage::Vertex, &vertex.files)?;
    budget
        .output(vertex_wgsl.len())
        .ok_or_else(|| too_large(&vertex.files))?;
    dump("vsh.wgsl", &vertex_wgsl);
    let fragment_wgsl = to_wgsl(&fragment_stage, ShaderStage::Fragment, &fragment.files)?;
    budget
        .output(fragment_wgsl.len())
        .ok_or_else(|| too_large(&fragment.files))?;
    dump("fsh.wgsl", &fragment_wgsl);
    let textures = vertex_stage.textures.union(&fragment_stage.textures);
    let textures: BTreeSet<u32> = textures.map(|texture| texture.binding).collect();
    warnings.extend(vertex_stage.warnings);
    warnings.extend(fragment_stage.warnings);
    Ok(Translated {
        vertex_wgsl,
        fragment_wgsl,
        outputs: fragment_stage.outputs,
        vertex_inputs: vertex_stage.attributes,
        comparisons: textures.intersection(&shadows.compared).copied().collect(),
        textures: textures.into_iter().collect(),
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::PackFiles;
    use crate::preprocess::preprocess;

    #[test]
    fn rejects_recursive_glsl_before_naga() {
        for op in [
            "- ",
            "+ ",
            "!",
            "~",
            "++",
            "--",
            "a = ",
            "a += ",
            "a ? b : ",
            "a ? ",
            "a ? b, ",
            "a + ",
            "a * ",
            "a << ",
            "a && ",
            "a == ",
            ".x",
            "[0]",
            "if(a)",
            "for(;;)",
            "do ",
            "if(a);else ",
            "while(a)",
        ] {
            let source = format!("void main() {{ {}x; }}", op.repeat(100_000));
            let error = failure(fragment(&source));
            assert!(error.contains("nested too deeply"), "{op}: {error}");
        }
    }

    /// A source that takes long or much memory must still end quickly: these run on a default test thread.
    fn quick(source: &str) -> Result<Built, String> {
        let started = std::time::Instant::now();
        let built = fragment(source);
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(10), "took {took:?}");
        built
    }

    #[test]
    fn unbraced_do_while_else_chains_are_nested() {
        // Review item 1, exactly; the count used to start again at `x++;`.
        let chain = "if (x>0.0) do x++; while (x<1.0) else ".repeat(50_000);
        let error = failure(quick(&format!(
            "void main() {{ float x = 0.0; {chain} x = 1.0; }}"
        )));
        assert!(error.contains("nested too deeply"), "{error}");
        // The valid form, with the `;` after `while`, and else-if chains.
        let chain = "if (x>0.0) do x++; while (x<1.0); else ".repeat(50_000);
        let error = failure(quick(&format!(
            "void main() {{ float x = 0.0; {chain} x = 1.0; }}"
        )));
        assert!(error.contains("nested too deeply"), "{error}");
        let chain = "if (x<0.0) x = 1.0; else ".repeat(50_000);
        let error = failure(quick(&format!(
            "void main() {{ float x = 0.0; {chain} x = 1.0; }}"
        )));
        assert!(error.contains("nested too deeply"), "{error}");
        // What real packs write still goes through.
        let fine = "void main() { float x = 0.0; int i = 0;
            do x++; while (x < 1.0);
            do { x++; } while (x < 2.0);
            if (x < 0.0) x = 1.0; else if (x < 1.0) x = 2.0; else if (x < 2.0) x = 3.0; else x = 4.0;
            for (i = 0; i < 4; i++) if (x > 1.0) x -= 1.0; else break;
            while (x > 8.0) x *= 0.5;
            gl_FragColor = vec4(x); }";
        if let Err(error) = quick(fine) {
            panic!("{error}");
        }
    }

    #[test]
    fn recursion_is_an_error_before_naga() {
        // Review item 2, exactly: naga's validator panicked on it.
        let error = failure(quick(
            "void g(); void f(){g();} void g(){f();} void main(){f();}",
        ));
        assert!(error.contains("GLSL does not allow recursion"), "{error}");
        for source in [
            "float f(float y) { return f(y); } void main() { gl_FragColor = vec4(f(1.0)); }",
            "float b(float y); float c(float y); float a(float y) { return b(y); }
             float b(float y) { return c(y); } float c(float y) { return a(y) + 1.0; }
             void main() { gl_FragColor = vec4(a(1.0)); }",
        ] {
            let error = failure(quick(source));
            assert!(error.contains("GLSL does not allow recursion"), "{error}");
        }
        // Overloads with as many parameters need their types to tell apart. Without the prototype, which goes so
        // that naga gets the functions in the order it needs, one of them is called before it exists.
        let overloads = "float h(float y); vec2 h(vec2 y) { return vec2(h(y.x), h(y.y)); }
             float h(float y) { return h(vec2(y)).x; } void main() { gl_FragColor = vec4(h(1.0)); }";
        assert!(quick(overloads).is_err());
        // Prototypes in another order than the functions are fine.
        let forward = "void a(); void b(); float y = 0.0; void a() { b(); } void b() { y = 1.0; }
            void main() { a(); gl_FragColor = vec4(y); }";
        if let Err(error) = quick(forward) {
            panic!("{error}");
        }
        // Overloads that call each other one way, as MakeUp's colour functions do, are fine.
        let overloads = "float s(float c) { return c * c; }
            vec3 s(vec3 c) { return vec3(s(c.r), s(c.g), s(c.b)); }
            void main() { gl_FragColor = vec4(s(vec3(0.5)), 1.0); }";
        assert!(quick(overloads).is_ok());
    }

    #[test]
    fn long_struct_chains_are_an_error() {
        // Review item 3.
        let mut source = "struct S0{float x;};".to_owned();
        for n in 1..10_000 {
            source += &format!("struct S{n}{{S{} x;}};", n - 1);
        }
        source += "void main() { gl_FragColor = vec4(1.0); }";
        let error = failure(quick(&source));
        assert!(error.contains("structs are nested too deeply"), "{error}");
        let short = "struct A { float x; }; struct B { A a; A b[2]; }; struct C { B b; };
            void main() { C c; c.b.a.x = 1.0; gl_FragColor = vec4(c.b.a.x); }";
        assert!(quick(short).is_ok());
    }

    #[test]
    fn nested_texel_fetch_levels_are_written_once() -> Result<(), String> {
        // Review item 4: the level of a flipped target was written twice, so each level doubled the code.
        let read = |depth: usize, call: &str| {
            let mut level = "0".to_owned();
            for _ in 0..depth {
                level = call.replace("LEVEL", &level);
            }
            format!(
                "#version 130\nuniform sampler2D colortex0;\nvoid main() {{ gl_FragColor = vec4(float({level})); }}"
            )
        };
        for call in [
            "int(texelFetch(colortex0, ivec2(0), LEVEL).x)",
            "int(texelFetchOffset(colortex0, ivec2(0), LEVEL, ivec2(1)).x)",
        ] {
            let one = quick(&read(1, call))?.glsl.len();
            let two = quick(&read(2, call))?.glsl.len();
            let sixteen = quick(&read(16, call))?.glsl.len();
            // Linear: every level adds as much as the first.
            assert!(
                sixteen <= one + 15 * (two - one) + 64,
                "{call}: {one} {two} {sixteen}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_shared_array_size_is_written_once() -> Result<(), String> {
        // Review item 7: `type[size] a, b, …` wrote the size again for each name. 1,000 names, so that the
        // limit on global arrays below does not end it first: 12 MB of code before.
        let size = format!("({}1)", "0, ".repeat(4_000));
        let names: Vec<String> = (0..1_000).map(|n| format!("u{n}")).collect();
        for declaration in [
            format!("uniform float[{size}] {};", names.join(", ")),
            format!(
                "float[{size}] {};",
                names
                    .iter()
                    .map(|n| format!("{n} = float[1](1.0)"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ] {
            let source = format!("{declaration} void main() {{ gl_FragColor = vec4(1.0); }}");
            // naga does not take a comma in a constant; an error has the code after its first line.
            let written = match quick(&source) {
                Ok(built) => built.glsl.len(),
                Err(error) => error.len(),
            };
            assert!(written < 500_000, "{written} bytes");
        }
        // naga's time grows with the square of the global arrays, so their number is limited.
        let arrays: String = (0..2_000).map(|n| format!("float u{n}[2];")).collect();
        let names: Vec<String> = (0..2_000).map(|n| format!("u{n}")).collect();
        let shared = format!("uniform float[2] {};", names.join(", "));
        for arrays in [arrays, shared] {
            let source = format!("{arrays} void main() {{ gl_FragColor = vec4(1.0); }}");
            let error = failure(quick(&source));
            assert!(error.contains("too many global arrays"), "{error}");
        }
        let size = "float[2] a, b; uniform float[1 + 1] c, d; void main() { a[1] = 1.0; gl_FragColor = vec4(a[1] + c[1]); }";
        let built = quick(size)?;
        assert_eq!(
            built.glsl.matches("mako_size_").count(),
            3,
            "{}",
            built.glsl
        );
        Ok(())
    }

    #[test]
    fn constants_without_a_semicolon_are_read_in_linear_time() {
        // Review item 10.
        let tokens = lex(&"const float a = 1.0 ".repeat(100_000), 0, 1);
        let started = std::time::Instant::now();
        assert_eq!(constants(&tokens).count(), 100_000);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        let tokens = lex("const int a = 1 const int b = 2;", 0, 1);
        let values: Vec<_> = constants(&tokens).collect();
        assert_eq!(values.len(), 2);
        assert!(values.iter().all(|(_, value)| value.len() == 1));
    }

    #[test]
    fn a_long_drawbuffers_list_makes_one_short_warning() -> Result<(), String> {
        // Review item 6, in a shadow program, which leaves out buffers it does not have.
        let files = PackFiles::from_texts(&[
            ("a.vsh", "void main() { gl_Position = ftransform(); }"),
            (
                "a.fsh",
                &format!(
                    "/* DRAWBUFFERS:{} */ void main() {{ gl_FragData[0] = vec4(1.0); }}",
                    "9".repeat(60_000)
                ),
            ),
        ]);
        let built = build_files(&files, &BTreeMap::new(), layout::SHADOWCOLOR_COUNT)?;
        let warnings = &built.translated.warnings;
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(
            warnings
                .iter()
                .all(|warning| warning.len() <= crate::budget::MAX_WARNING_BYTES)
        );
        Ok(())
    }

    #[test]
    fn extreme_output_location_returns_an_error() {
        let error = failure(fragment(
            "layout(location=4294967295) out vec4 a; out vec4 b; void main() {}",
        ));
        assert!(error.contains("output location"), "{error}");
    }

    #[test]
    fn a_deep_first_argument_cannot_hide_behind_a_comma() {
        let source = format!(
            "void main() {{ {}x{}; }}",
            "- - - f(".repeat(24),
            ", y)".repeat(24)
        );
        let tokens = lex(&source, 0, 1);
        let reader = Reader {
            stage: ShaderStage::Fragment,
            tokens: &tokens,
            files: &[],
        };
        assert!(reader.check_nesting().is_err());
    }

    struct Built {
        translated: Translated,
        draw_buffers: Vec<u8>,
        settings: BTreeMap<u8, BufferSettings>,
        shadow: ShadowConfig,
        glsl: String,
    }

    fn build(vertex: &str, fragment: &str) -> Result<Built, String> {
        let files = PackFiles::from_texts(&[("a.vsh", vertex), ("a.fsh", fragment)]);
        build_files(&files, &BTreeMap::new(), layout::COLORTEX_TOTAL)
    }

    fn build_files(
        files: &PackFiles,
        chosen: &BTreeMap<String, String>,
        buffers: u32,
    ) -> Result<Built, String> {
        build_custom(files, chosen, buffers, &[])
    }

    /// `a.vsh` and `a.fsh`, which can draw to that many buffers.
    fn build_custom(
        files: &PackFiles,
        chosen: &BTreeMap<String, String>,
        buffers: u32,
        custom: &[CustomUniformSlot],
    ) -> Result<Built, String> {
        let mut glsl = String::new();
        let mut run = || -> Result<Built, Fault> {
            let vertex = preprocess(files, "a.vsh", chosen)?;
            let fragment = preprocess(files, "a.fsh", chosen)?;
            let drop_unbacked = buffers == layout::SHADOWCOLOR_COUNT;
            let found = directives(&fragment, buffers, drop_unbacked)?;
            let mut shadow = ShadowConfig::default();
            read_shadow(&vertex, &mut shadow);
            read_shadow(&fragment, &mut shadow);
            let options = TranslateOptions {
                attachments: &found.attachments,
                clamps: &[],
                shadow: &shadow,
                fullscreen: false,
                custom,
                overridden: &BTreeSet::new(),
            };
            let mut dump = |name: &str, text: &str| {
                if name.ends_with("glsl") {
                    glsl += text;
                }
            };
            let mut budget = Budget::default();
            let mut translated = translate(vertex, fragment, &options, &mut dump, &mut budget)?;
            translated.warnings.extend(found.warnings);
            Ok(Built {
                translated,
                draw_buffers: found.draw_buffers,
                settings: found.settings,
                shadow: shadow.clone(),
                glsl: String::new(),
            })
        };
        let result = run();
        let mut built = result.map_err(|fault| {
            let line = fault.line.unwrap_or(0);
            format!("{}:{line}: {}\n{glsl}", fault.file, fault.message)
        })?;
        built.glsl = glsl;
        for wgsl in [
            &built.translated.vertex_wgsl,
            &built.translated.fragment_wgsl,
        ] {
            let module =
                naga::front::wgsl::parse_str(wgsl).map_err(|error| error.emit_to_string(wgsl))?;
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(&module)
            .map_err(|error| error.emit_to_string(wgsl))?;
        }
        Ok(built)
    }

    fn fragment(source: &str) -> Result<Built, String> {
        build(DEFAULT_VERTEX, source)
    }

    /// The error without the code after it.
    fn failure(result: Result<Built, String>) -> String {
        let error = result.err().unwrap_or_default();
        error.lines().next().unwrap_or_default().to_owned()
    }

    #[test]
    fn a_legacy_program_becomes_wgsl() -> Result<(), String> {
        let built = build(
            "#version 120
attribute vec3 mc_Entity;
varying vec2 uv; varying vec4 tint; varying float id; varying mat3 tbn; varying vec3 unused;
void main() {
    gl_Position = ftransform();
    uv = (gl_TextureMatrix[0] * gl_MultiTexCoord0).st;
    tint = gl_Color; id = mc_Entity.x; unused = gl_Normal;
    tbn = mat3(gl_NormalMatrix * gl_Normal, vec3(0.0), vec3(1.0));
    if (id > 5.0) return;
}",
            "#version 120
uniform sampler2D texture; uniform sampler2D gaux1; uniform sampler2D depthtex1;
varying mat3 tbn; varying vec4 tint; varying vec2 uv; varying float id;
void main() {
/* RENDERTARGETS: 0,3 */
    gl_FragData[0] = texture2D(texture, uv) * tint + texture2DLod(gaux1, uv, 1.0);
    gl_FragData[1] = vec4(tbn * vec3(id), texture2D(depthtex1, gl_FragCoord.xy).r);
}",
        )?;
        let Built {
            translated,
            draw_buffers,
            ..
        } = built;
        assert_eq!(draw_buffers, [0, 3]);
        assert_eq!(translated.outputs, [0, 1]);
        assert_eq!(translated.vertex_inputs, [0, 1, 2, 3, 5]);
        let bindings = [4, layout::DEPTHTEX0_BINDING + 1, layout::TEXTURE_BINDING];
        assert_eq!(translated.textures, bindings);
        assert!(translated.vertex_wgsl.contains("fn vs_main("));
        assert!(translated.fragment_wgsl.contains("fn fs_main("));
        for binding in [4, 9, 11, 14, 15] {
            let text = format!("@group(1) @binding({binding})");
            assert!(translated.fragment_wgsl.contains(&text), "{text}");
        }
        assert!(translated.warnings.is_empty(), "{:?}", translated.warnings);
        Ok(())
    }

    #[test]
    fn every_uniform_and_texture_translates() -> Result<(), String> {
        let mut declared = String::new();
        let mut used = String::new();
        for (name, ty, _) in UNIFORMS {
            if !name.starts_with("gl_") {
                declared += &format!("uniform {ty} {name};\n");
            }
            used += &match ty {
                "vec3" => format!("x += {name}.x;\n"),
                "ivec2" => format!("x += float({name}.x);\n"),
                "mat3" | "mat4" => format!("x += {name}[0][0];\n"),
                "mat4[]" => format!("x += {name}[1][0][0];\n"),
                _ => format!("x += float({name});\n"),
            };
        }
        let names = "colortex0 colortex1 colortex2 colortex3 colortex4 colortex5 colortex6 colortex7 \
            depthtex0 depthtex1 depthtex2 gtexture lightmap noisetex gcolor gdepth gnormal composite \
            gaux1 gaux2 gaux3 gaux4 texture colortex8 colortex9 colortex10 colortex11 colortex12 \
            colortex13 colortex14 colortex15 shadowtex0 shadowtex1 watershadow shadow shadowcolor \
            shadowcolor0 shadowcolor1 normals specular";
        for name in names.split_whitespace() {
            declared += &format!("uniform sampler2D {name};\n");
            used += &format!("x += texture2D({name}, vec2(x)).x;\n");
        }
        let built = fragment(&format!(
            "{declared}void main() {{ float x = 0.0;\n{used}gl_FragColor = vec4(x); }}"
        ))?;
        // The rest are samplers.
        let textures: Vec<u32> = (0..14).chain(18..30).chain(31..33).collect();
        assert_eq!(built.translated.textures, textures);
        assert!(built.translated.comparisons.is_empty());
        assert!(built.translated.warnings.is_empty());
        Ok(())
    }

    #[test]
    fn normals_and_specular_translate() -> Result<(), String> {
        let source = "#version 120
#define nMap 1 // [0 1 2]
uniform sampler2D texture; uniform sampler2D specular;
#if nMap > 0
uniform sampler2D normals;
#endif
varying vec2 texcoord;
void main() {
/* DRAWBUFFERS:01 */
    vec3 bump = vec3(0.0, 0.0, 1.0);
#if nMap == 1
    bump = texture2D(normals, texcoord).xyz * 2.0 - 1.0;
#elif nMap == 2
    bump = texture2DLod(normals, texcoord, 0.0).xyz * 2.0 - 1.0;
#endif
    gl_FragData[0] = texture2D(texture, texcoord) + texture2D(specular, texcoord);
    gl_FragData[1] = vec4(bump, 1.0);
}";
        let (own, normals) = (layout::TEXTURE_BINDING, layout::NORMALS_BINDING);
        let specular = layout::SPECULAR_BINDING;
        for (level, call, bindings) in [
            ("0", None, &[own, specular][..]),
            ("1", Some("textureSample("), &[own, normals, specular]),
            ("2", Some("textureSampleLevel("), &[own, normals, specular]),
        ] {
            let source = source.replace("nMap 1 ", &format!("nMap {level} "));
            let built = fragment(&source)?;
            assert_eq!(built.translated.textures, bindings, "{level}");
            let warnings = &built.translated.warnings;
            assert!(warnings.is_empty(), "{level}: {warnings:?}");
            // None of them is a render target.
            assert!(!built.glsl.contains("mako_uv"), "{}", built.glsl);
            let wgsl = &built.translated.fragment_wgsl;
            for binding in bindings {
                let text = format!("@group(1) @binding({binding})");
                assert!(wgsl.contains(&text), "{text}: {wgsl}");
            }
            if let Some(call) = call {
                let text = format!("{call}mako_tex_normals, mako_linear_sampler");
                assert!(wgsl.contains(&text), "{text}: {wgsl}");
            }
        }
        Ok(())
    }

    #[test]
    fn custom_uniforms_come_from_their_slots() -> Result<(), String> {
        use CustomUniformType::{Bool, Float, Int, Vec2, Vec3, Vec4};
        let types = [
            ("pixelSizeX", Float),
            ("phase", Int),
            ("swamp", Bool),
            ("taaOffset", Vec2),
            ("tint", Vec3),
            ("all", Vec4),
            // Also one we would have ourselves.
            ("wetness", Vec2),
        ];
        let custom: Vec<_> = (57..)
            .zip(types)
            .map(|(slot, (name, ty))| CustomUniformSlot {
                name: name.to_owned(),
                ty,
                slot,
            })
            .collect();
        let vertex = "uniform vec2 taaOffset; varying vec2 texcoord;
void main() { gl_Position = ftransform(); gl_Position.xy += taaOffset; texcoord = taaOffset; }";
        let run = |fragment: &str| {
            let files = PackFiles::from_texts(&[("a.vsh", vertex), ("a.fsh", fragment)]);
            build_custom(&files, &BTreeMap::new(), layout::COLORTEX_TOTAL, &custom)
        };
        let built = run(
            "uniform float pixelSizeX; uniform int phase; uniform bool swamp;
uniform vec3 tint; uniform vec4 all; uniform vec2 wetness; varying vec2 texcoord;
float twice = pixelSizeX * 2.0;
float half_of(float phase) { return phase * 0.5; }
void main() {
    int next = phase % 4;
    vec4 color = swamp ? all : vec4(tint, twice);
    gl_FragColor = color + vec4(texcoord + wetness, half_of(all.w), float(next));
}",
        )?;
        assert!(
            built.translated.warnings.is_empty(),
            "{:?}",
            built.translated.warnings
        );
        for text in [
            "mako.mako_custom[57].x",
            "int(mako.mako_custom[58].x)",
            "(mako.mako_custom[59].x != 0.0)",
            "mako.mako_custom[60].xy",
            "mako.mako_custom[61].xyz",
            "mako.mako_custom[62]",
            "mako.mako_custom[63].xy",
            "return phase * 0.5",
        ] {
            assert!(built.glsl.contains(text), "{text}: {}", built.glsl);
        }
        assert!(!built.glsl.contains("uniform float pixelSizeX"));
        for wgsl in [
            &built.translated.vertex_wgsl,
            &built.translated.fragment_wgsl,
        ] {
            assert!(wgsl.contains("array<vec4<f32>, 64>"), "{wgsl}");
        }
        // A pack can declare them as another type of the same size, but not as something larger.
        assert!(run("uniform float phase; void main() { gl_FragColor = vec4(phase); }").is_ok());
        let error = failure(run(
            "\nuniform vec3 pixelSizeX; void main() { gl_FragColor = pixelSizeX.xyzz; }",
        ));
        assert!(error.starts_with("a.fsh:2: "), "{error}");
        Ok(())
    }

    #[test]
    fn locals_hide_uniforms() -> Result<(), String> {
        let built = fragment(
            "uniform float far; uniform vec3 fogColor; uniform int worldTime; uniform float hideGUI;
struct Light { float far; };
float half_of(float far) { return far * 0.5; }
void main() {
    Light sample; sample.far = far;
    vec3 fogColor = normalize(fogColor), other = fogColor;
    { float far = 1.0, worldTime = far; far += worldTime; }
    gl_FragColor = vec4(fogColor + other, half_of(sample.far) + far + float(worldTime) + hideGUI);
}",
        )?;
        let glsl = &built.glsl;
        assert!(
            glsl.contains("vec3 fogColor = normalize( mako_u_fogColor), other = fogColor;"),
            "{glsl}"
        );
        assert!(
            glsl.contains("float far = 1.0, worldTime = far; far += worldTime;"),
            "{glsl}"
        );
        assert!(
            glsl.contains("float half_of(float far) { return far * 0.5; }"),
            "{glsl}"
        );
        Ok(())
    }

    #[test]
    fn target_reads_flip_and_samplers_can_be_parameters() -> Result<(), String> {
        let built = fragment(
            "#version 130
uniform sampler2D colortex1; uniform sampler2D lightmap; uniform sampler2D shadowtex0;
in vec2 texcoord; out vec4 color;
vec4 blur(sampler2D tex, vec2 uv) { return texture2D(tex, uv) + textureLod(tex, uv, 0); }
void main() {
    color = blur(colortex1, texcoord) + blur(lightmap, texcoord);
    color += texture(colortex1, texture(colortex1, texcoord).xy, 1.0);
    color += texelFetch(colortex1, ivec2(gl_FragCoord.xy), 0);
    color += textureOffset(colortex1, texcoord, ivec2(1, 0)) + texture2DProj(lightmap, vec3(texcoord, 1.0));
    color += textureGrad(colortex1, texcoord, dFdx(texcoord), dFdy(texcoord));
    color.xy += vec2(textureSize(colortex1, 0));
}",
        )?;
        let glsl = &built.glsl;
        assert!(
            glsl.contains("mako_tex_colortex1, mako_linear_sampler, 1.0"),
            "{glsl}"
        );
        assert!(
            glsl.contains("mako_tex_lightmap, mako_linear_sampler, 0.0"),
            "{glsl}"
        );
        assert!(glsl.contains("-dFdy"), "{glsl}");
        Ok(())
    }

    #[test]
    fn integers_are_flat_and_arrays_pass() -> Result<(), String> {
        let built = build(
            "#version 330 compatibility
out vec2 taps[3]; flat out int kind; out vec4 extra;
void main() {
    gl_Position = gl_ModelViewProjectionMatrix * gl_Vertex;
    for (int i = 0; i < 3; i++) { taps[i] = gl_MultiTexCoord0.xy * float(i); }
    kind = 3; extra = gl_Color;
}",
            "#version 330 compatibility
in vec2 taps[3]; in int kind; in vec3 missing;
layout(location = 0) out vec3 color;
void main() { color = vec3(taps[0] + taps[2], float(kind)) + missing; }",
        )?;
        assert!(
            built
                .glsl
                .contains("layout(location = 3) flat out int kind;")
        );
        assert!(
            built
                .glsl
                .contains("layout(location = 3) flat in int kind;")
        );
        assert!(!built.glsl.contains("out vec4 extra"));
        assert_eq!(built.translated.warnings.len(), 1);
        Ok(())
    }

    #[test]
    fn draw_buffers_and_settings() -> Result<(), String> {
        let main = "void main() { gl_FragColor = vec4(1.0); }";
        let plain = fragment(main)?;
        assert_eq!(
            (plain.draw_buffers, plain.translated.outputs),
            (vec![0], vec![0])
        );
        let built = fragment(&format!(
            "/*\nconst int colortex1Format = RGBA16F;\nconst int gaux1Format = R11F_G11F_B10F;\n*/
const bool colortex1Clear = false;
const vec4 colortex2ClearColor = vec4(0.5, -1.0, 0.0, 1.0);
#ifdef NEVER
/* DRAWBUFFERS:7 */
#else
/* DRAWBUFFERS:12 */
#endif
// /* DRAWBUFFERS:3 */
{main}"
        ))?;
        assert_eq!(built.draw_buffers, [1, 2]);
        // gl_FragColor goes to all of them.
        assert_eq!(built.translated.outputs, [0, 1]);
        let one = &built.settings[&1];
        assert_eq!(
            (one.format.as_deref(), one.clear),
            (Some("RGBA16F"), Some(false))
        );
        assert_eq!(built.settings[&4].format.as_deref(), Some("R11F_G11F_B10F"));
        assert_eq!(built.settings[&2].clear_color, Some([0.5, -1.0, 0.0, 1.0]));
        let extra =
            fragment("void main() { gl_FragData[0] = vec4(1.0); gl_FragData[2] = vec4(1.0); }")?;
        assert_eq!(extra.translated.outputs, [0]);
        for bad in [
            "DRAWBUFFERS:11",
            "RENDERTARGETS: 1,1",
            "RENDERTARGETS: 16",
            "RENDERTARGETS: 0,1,2,3,4,5,6,7,8",
        ] {
            let error = failure(fragment(&format!("\n/* {bad} */\n{main}")));
            assert!(error.starts_with("a.fsh:2: cannot draw"), "{error}");
        }
        Ok(())
    }

    #[test]
    fn draw_buffers_with_gaps_count_by_position() -> Result<(), String> {
        let built = fragment(
            "/* DRAWBUFFERS:024 */
void main() { gl_FragData[0] = vec4(0.0); gl_FragData[1] = vec4(1.0); gl_FragData[2] = vec4(2.0); }",
        )?;
        assert_eq!(built.draw_buffers, [0, 2, 4]);
        assert_eq!(built.translated.outputs, [0, 1, 2]);
        for location in 0..3 {
            let output = format!("layout(location = {location}) out vec4 mako_out{location};");
            assert!(built.glsl.contains(&output), "{}", built.glsl);
        }
        Ok(())
    }

    #[test]
    fn globals_start_with_values_that_are_not_constant() -> Result<(), String> {
        let built = fragment(
            "#version 120
uniform sampler2D gaux1; uniform float near; uniform float far; uniform int worldTime;
varying vec2 texcoord;
const float fixed_one = 1.0;
float comp = 1.0 - near / far, twice = comp * 2.0, unset;
float matflag = texture2D(gaux1, texcoord.xy).g;
float time = worldTime;
float light = dot(vec3(matflag), vec3(time));
float list[2] = float[2](comp, light);
vec3 sum() { return vec3(comp + twice + unset, matflag * light, list[1]); }
void main() { gl_FragColor = vec4(sum(), fixed_one); }",
        )?;
        let wgsl = &built.translated.fragment_wgsl;
        for name in ["comp", "twice", "matflag", "time", "light", "list"] {
            assert!(wgsl.contains(&format!("\n    {name} = ")), "{name}: {wgsl}");
        }
        assert!(!wgsl.contains("\n    unset = "), "{wgsl}");
        // The varyings have their values by then, and the pack's own code comes after it.
        let (_, main) = built.glsl.rsplit_once("void main()").ok_or("no main")?;
        let first = main.find("mako_init_globals();").ok_or("not called")?;
        assert!(main.find("mako_user_main();").is_some_and(|at| first < at));
        // Errors in a value still have their line.
        let error = failure(fragment(
            "uniform float far;\nfloat a = far;\nfloat b = missing;\nvoid main() { gl_FragColor = vec4(a + b); }",
        ));
        assert!(error.starts_with("a.fsh:3: "), "{error}");
        Ok(())
    }

    #[test]
    fn errors_point_at_the_packs_own_line() {
        let main = |code: &str| {
            failure(fragment(&format!(
                "uniform float far;\nuniform sampler2D mystery;\nvoid main() {{\n{code}\n}}"
            )))
        };
        for code in [
            "float x = missing;",
            "float x = 1.0 float y;",
            "vec3 x = vec4(1.0) * mat3(far);",
            "float x = far + vec3(1.0).w;",
            "gl_FragColor = texture2D(mystery, vec2(0.0));",
            "gl_FragColor = texture2D(far, vec2(0.0));",
        ] {
            let error = main(code);
            assert!(error.starts_with("a.fsh:4: "), "{code}: {error}");
        }
        let error = failure(fragment(
            "uniform sampler2D far;\nvarying vec3 texcoord;\nvoid main() { gl_FragColor = texcoord.xyzz; }",
        ));
        assert!(error.starts_with("a.fsh:2: "), "{error}");
        let deep = format!("float x = {}1.0{};", "(".repeat(9999), ")".repeat(9999));
        assert!(main(&deep).contains("nested"));
        for code in [
            "",
            "float x",
            "uniform",
            "uniform float",
            "void main(",
            "}",
            "void f() {}",
            "int[",
            "#",
        ] {
            assert!(fragment(code).is_err(), "{code}");
        }
    }

    #[test]
    fn all_sixteen_buffers_work() -> Result<(), String> {
        let built = fragment(
            "#version 330 compatibility
uniform sampler2D colortex8; uniform sampler2D colortex15;
in vec2 texcoord;
const int colortex12Format = R32UI; const bool colortex15MipmapEnabled = true;
/* GAUX4FORMAT:RGBA32F */
/* COLORTEX9FORMAT: RGB9_E5 */
/* RENDERTARGETS: 9,12 */
layout(location = 0) out vec4 one; layout(location = 1) out vec4 two;
void main() { one = texture(colortex8, texcoord); two = texture2D(colortex15, texcoord); }",
        )?;
        assert_eq!(built.draw_buffers, [9, 12]);
        assert_eq!(built.translated.outputs, [0, 1]);
        let bindings = [8, 15].map(|n| layout::colortex_binding(n).unwrap_or(0));
        assert_eq!(built.translated.textures, bindings);
        let format = |n: u8| built.settings[&n].buffer_format();
        assert_eq!(format(7), Some(BufferFormat::Rgba32F));
        assert_eq!(format(9), Some(BufferFormat::Rgb9E5));
        assert_eq!(format(12), Some(BufferFormat::R32Ui));
        assert_eq!(built.settings[&15].mipmap, Some(true));
        Ok(())
    }

    #[test]
    fn mip_levels_and_biases_reach_wgsl() -> Result<(), String> {
        let built = fragment(
            "#version 120
#extension GL_ARB_shader_texture_lod : enable
const bool colortex0MipmapEnabled = true; const bool gaux3MipmapEnabled = false;
uniform sampler2D colortex0; uniform sampler2D gaux3; varying vec2 texcoord;
vec3 tap(sampler2D from, float lod) { return texture2DLod(from, texcoord, lod).rgb; }
void main() {
    float lod = log2(16.0);
    vec4 color = texture2DLod(colortex0, texcoord, lod) + texture2DLod(gaux3, texcoord * 0.5, 3);
    color += texture2D(colortex0, texcoord, 2.0) + texture2D(gaux3, texcoord, lod);
    gl_FragColor = color + vec4(tap(colortex0, 5.0), 0.0);
}",
        )?;
        let wgsl = &built.translated.fragment_wgsl;
        let count = |name: &str| wgsl.matches(name).count();
        assert_eq!(count("textureSampleLevel("), 3, "{wgsl}");
        assert_eq!(count("textureSampleBias("), 2, "{wgsl}");
        assert!(!wgsl.contains("MipmapEnabled"), "{wgsl}");
        assert_eq!(built.settings[&0].mipmap, Some(true));
        assert_eq!(built.settings[&6].mipmap, Some(false));
        Ok(())
    }

    #[test]
    fn unknown_formats_change_nothing() -> Result<(), String> {
        let built = fragment(
            "const int gaux4Format = RGBA16;\nconst int colortex7Format = RGBA99;\n\
             void main() { gl_FragColor = vec4(1.0); }",
        )?;
        assert_eq!(
            built.settings[&7].buffer_format(),
            Some(BufferFormat::Rgba16)
        );
        Ok(())
    }

    #[test]
    fn shadow_programs_draw_to_their_own_buffers() -> Result<(), String> {
        let vertex = "#version 120
uniform mat4 shadowProjection; uniform mat4 shadowModelView; uniform mat4 shadowModelViewInverse;
attribute vec4 mc_Entity; varying vec2 uv; varying vec4 tint;
void main() {
    vec4 world = shadowModelViewInverse * gl_ModelViewMatrix * gl_Vertex;
    gl_Position = shadowProjection * shadowModelView * world;
    gl_Position.xy /= length(gl_Position.xy) * 0.85 + 0.15;
    uv = gl_MultiTexCoord0.st; tint = gl_Color * step(mc_Entity.x, 5.0);
}";
        let source = |list: &str| {
            format!(
                "#version 120
uniform sampler2D tex; uniform int renderStage; varying vec2 uv; varying vec4 tint;
void main() {{
/* DRAWBUFFERS:{list} */
    if (renderStage == MC_RENDER_STAGE_ENTITIES) discard;
    gl_FragData[0] = texture2D(tex, uv) * tint; gl_FragData[1] = vec4(1.0);
}}"
            )
        };
        let run = |list: &str| {
            let source = source(list);
            let files = PackFiles::from_texts(&[("a.vsh", vertex), ("a.fsh", &source)]);
            build_files(&files, &BTreeMap::new(), layout::SHADOWCOLOR_COUNT)
        };
        let built = run("01")?;
        assert_eq!(built.draw_buffers, [0, 1]);
        assert_eq!(built.translated.outputs, [0, 1]);
        assert!(built.translated.warnings.is_empty());
        // `gl_FragData` counts the buffers in the list, also those that do not exist.
        for (list, draws, outputs) in [
            ("20", &[0][..], &[0][..]),
            ("0", &[0], &[0]),
            ("2", &[], &[]),
        ] {
            let built = run(list)?;
            assert_eq!(built.draw_buffers, draws, "{list}");
            assert_eq!(built.translated.outputs, outputs, "{list}");
        }
        let moved = run("20")?.glsl;
        assert!(moved.contains("\nvec4 mako_out0;"), "{moved}");
        assert!(
            moved.contains("layout(location = 0) out vec4 mako_out1;"),
            "{moved}"
        );
        assert!(failure(run("00")).contains("cannot draw"));
        Ok(())
    }

    #[test]
    fn shadow_programs_drop_buffers_that_do_not_exist() -> Result<(), String> {
        let source = "#version 120
uniform sampler2D tex; varying vec2 texcoord;
void main() {
/* DRAWBUFFERS:02 */
    gl_FragData[0] = texture2D(tex, texcoord);
    gl_FragData[2] = vec4(1.0);
    gl_FragData[2].a *= 0.5;
}";
        let files = PackFiles::from_texts(&[("a.vsh", DEFAULT_VERTEX), ("a.fsh", source)]);
        let built = build_files(&files, &BTreeMap::new(), layout::SHADOWCOLOR_COUNT)?;
        assert_eq!(built.draw_buffers, [0]);
        assert_eq!(built.translated.outputs, [0]);
        let warnings = &built.translated.warnings;
        assert!(
            warnings.len() == 1 && warnings[0].contains("no buffer 2"),
            "{warnings:?}"
        );
        let wgsl = &built.translated.fragment_wgsl;
        let (_, results) = wgsl
            .split_once("struct FragmentOutput")
            .ok_or("no output")?;
        let (results, _) = results.split_once('}').ok_or("no output")?;
        assert_eq!(results.matches("@location(").count(), 1, "{wgsl}");
        Ok(())
    }

    #[test]
    fn dot_takes_floats() -> Result<(), String> {
        let built = fragment(
            "#version 120
const float weight = dot(vec3(1.0), vec3(0.5));
#define LUMA(c) dot(c, vec3(0.3, 0.6, 0.1))
varying vec2 texcoord;
float foo_dot(float a, float b) { return a + b; }
void main() {
    // dot(line)
    /* dot(block) */
    float d = texcoord.x;
    vec3 v3a = vec3(texcoord, d), v3b = vec3(d);
    float dot = dot(step(0.5, d), 1.0) + dot(v3a, v3b);
    dot += foo_dot(d, weight) + LUMA(v3a);
    gl_FragColor = vec4(dot);
}",
        )?;
        let glsl = &built.glsl;
        for text in [
            "mako_dot(step(0.5, d), 1.0)",
            "mako_dot(v3a, v3b)",
            " foo_dot(d, weight)",
            "float mako_dot(float a, float b) { return a * b; }",
            "float mako_dot(vec3 a, vec3 b) { return dot(a, b); }",
            "weight = dot(vec3(1.0), vec3(0.5))",
        ] {
            assert!(glsl.contains(text), "{text}: {glsl}");
        }
        // A pack's own function stays what it is.
        let own = "float dot(float a, float b) { return a * b; }";
        let own = fragment(&format!(
            "{own} void main() {{ gl_FragColor = vec4(dot(1.0, 2.0)); }}"
        ))?;
        assert!(!own.glsl.contains("mako_dot"));
        Ok(())
    }

    #[test]
    fn frame_time_is_a_known_uniform() -> Result<(), String> {
        let built = fragment(
            "uniform float frameTime;
void main() { gl_FragColor = vec4(exp(-frameTime * 1.25)); }",
        )?;
        let warnings = &built.translated.warnings;
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(
            built
                .glsl
                .contains("#define mako_u_frameTime mako.shadow_extra.w")
        );
        assert!(!built.glsl.contains("uniform float frameTime"));
        Ok(())
    }

    #[test]
    fn fog_mode_is_a_number() -> Result<(), String> {
        let built = fragment(
            "uniform int fogMode; const int GL_EXP = 2048;
void main() {
    gl_FragColor = vec4(0.0);
    if (fogMode == 9729) { gl_FragColor.r = 1.0; }
    else if (fogMode == GL_EXP || fogMode == 2049) { gl_FragColor.g = 1.0; }
}",
        )?;
        let warnings = &built.translated.warnings;
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(built.glsl.contains("mako_u_fogMode == 9729"));
        Ok(())
    }

    #[test]
    fn fullscreen_shadow_programs_translate() -> Result<(), String> {
        // As in shadowcomp, prepare and deferred.
        let built = fragment(
            "#version 120
uniform sampler2D shadowtex0; uniform sampler2D shadowtex1; uniform sampler2D shadowcolor;
uniform mat4 shadowProjectionInverse; uniform float shadowDistance; uniform float shadowIntervalSize;
uniform float sunPathRotation; uniform float shadowMapFov; uniform int shadowMapResolution;
varying vec2 texcoord;
void main() {
    float depth = texture2D(shadowtex0, texcoord).r - texture2D(shadowtex1, texcoord).r;
    vec4 at = shadowProjectionInverse * vec4(texcoord, depth, 1.0);
    float sum = shadowDistance + shadowIntervalSize + sunPathRotation + shadowMapFov + float(shadowMapResolution);
    gl_FragColor = texture2D(shadowcolor, at.xy) * sum;
}",
        )?;
        assert_eq!(built.translated.textures, [26, 27, 28]);
        assert!(built.translated.comparisons.is_empty());
        let wgsl = &built.translated.fragment_wgsl;
        assert!(!wgsl.contains("texture_depth_2d"), "{wgsl}");
        Ok(())
    }

    /// The program compares with exactly these.
    fn assert_compares(built: &Built, comparisons: &[u32]) {
        let Translated {
            fragment_wgsl,
            comparisons: found,
            ..
        } = &built.translated;
        assert_eq!(found, comparisons);
        for text in [
            "textureSampleCompare(",
            "texture_depth_2d",
            "sampler_comparison",
            "@group(1) @binding(30)",
        ] {
            assert!(fragment_wgsl.contains(text), "{text}: {fragment_wgsl}");
        }
    }

    #[test]
    fn hardware_filtering_compares() -> Result<(), String> {
        let built = fragment(
            "#version 120
const bool shadowHardwareFiltering0 = true;
const int shadowMapResolution = 2048;
uniform sampler2D shadowtex0; uniform sampler2D shadowtex1;
varying vec2 texcoord;
void main() {
    vec3 at = vec3(texcoord, 0.5 + 1.0 / float(shadowMapResolution));
    float lit = shadow2D(shadowtex0, at).x + texture2D(shadowtex0, at).r;
    lit += shadow2DLod(shadowtex0, at, 0.0).x + shadow2DProj(shadowtex0, vec4(at, 1.0)).x;
    float raw = texture2D(shadowtex0, at.xy).x + texelFetch(shadowtex0, ivec2(3), 0).x;
    raw += texture2D(shadowtex1, at.xy).x + float(textureSize(shadowtex0, 0).x);
    gl_FragColor = vec4(lit, raw, 0.0, 1.0);
}",
        )?;
        assert_compares(&built, &[layout::SHADOWTEX0_BINDING]);
        assert_eq!(built.translated.textures, [26, 27]);
        assert_eq!(built.shadow.hardware_filtering, [true, false]);
        assert_eq!(built.shadow.resolution, 2048);
        let wgsl = &built.translated.fragment_wgsl;
        assert!(wgsl.contains("textureLoad("), "{wgsl}");
        Ok(())
    }

    #[test]
    fn shadow_samplers_compare_without_a_setting() -> Result<(), String> {
        let built = fragment(
            "#version 330 compatibility
uniform sampler2DShadow shadowtex1; uniform sampler2DShadow shadow; uniform sampler2D watershadow;
in vec2 texcoord; out vec4 color;
float soft(sampler2DShadow map, vec3 at) {
    return texture(map, at) + textureLod(map, at, 0.0) + shadow2D(map, at).x
        + textureOffset(map, at, ivec2(1, 0)) + 1.0 / float(textureSize(map, 0).x);
}
float softer(sampler2DShadow map, vec3 at) { return soft(map, at) * 0.5; }
void main() {
    vec3 at = vec3(texcoord, 0.5);
    float shadow = texture(shadow, at);
    shadow += softer(shadowtex1, at) + textureProj(shadowtex1, vec4(at, 1.0));
    color = vec4(shadow + texture(watershadow, texcoord).x);
}",
        )?;
        // `shadow` is the second one because of `watershadow`.
        assert_compares(&built, &[layout::SHADOWTEX0_BINDING + 1]);
        assert_eq!(built.translated.textures, [26, 27]);
        let old = fragment(
            "uniform sampler2D shadow; void main() { gl_FragColor = shadow2D(shadow, vec3(0.5)); }",
        )?;
        assert_compares(&old, &[layout::SHADOWTEX0_BINDING]);
        Ok(())
    }

    #[test]
    fn both_stages_see_the_same_shadow_map() -> Result<(), String> {
        let built = build(
            "#version 120
uniform sampler2DShadow shadowtex0; varying float lit;
void main() { gl_Position = ftransform(); lit = shadow2D(shadowtex0, vec3(0.5)).x; }",
            "#version 120
uniform sampler2D shadowtex0; varying float lit;
void main() { gl_FragColor = texture2D(shadowtex0, vec2(0.5)) * lit; }",
        )?;
        assert_eq!(built.translated.comparisons, [layout::SHADOWTEX0_BINDING]);
        let Translated {
            vertex_wgsl,
            fragment_wgsl,
            ..
        } = &built.translated;
        assert!(vertex_wgsl.contains("textureSampleCompareLevel("));
        for wgsl in [vertex_wgsl, fragment_wgsl] {
            assert!(wgsl.contains("texture_depth_2d"), "{wgsl}");
        }
        Ok(())
    }

    #[test]
    fn what_cannot_compare_says_so() {
        let main = |code: &str| {
            failure(fragment(&format!(
                "uniform sampler2D shadowtex0; uniform sampler2D colortex1;\n\
                 const bool shadowHardwareFiltering = true;\n\
                 float f(sampler2D map) {{ return texture2D(map, vec2(0.5)).x; }}\n\
                 void main() {{\n{code}\n}}"
            )))
        };
        for code in [
            "gl_FragColor = vec4(f(shadowtex0));",
            "gl_FragColor = shadow2D(colortex1, vec3(0.5));",
        ] {
            let error = main(code);
            assert!(error.starts_with("a.fsh:5: "), "{code}: {error}");
        }
    }

    #[test]
    fn a_prototype_can_take_a_shadow_sampler() -> Result<(), String> {
        let built = fragment(
            "uniform sampler2DShadow shadowtex0;
float lit(sampler2DShadow map, vec3 at);
float tap(sampler2DShadow map, vec3 at);
void main() { gl_FragColor = vec4(lit(shadowtex0, vec3(0.5))); }
float lit(sampler2DShadow map, vec3 at) { return tap(map, at) * size; }
const float size = 0.5;
float tap(sampler2DShadow map, vec3 at) { return shadow2D(map, at).r; }",
        )?;
        assert!(
            built
                .translated
                .fragment_wgsl
                .contains("textureSampleCompare")
        );
        Ok(())
    }

    #[test]
    fn shadow_settings() -> Result<(), String> {
        let built = fragment(
            "/* SHADOWRES:512 */
/* SHADOWHPL:120.0 */
/*
const int shadowcolor0Format = RG16F;
const bool shadowcolor1Clear = false;
*/
const int shadowcolor1Format = RGBA8;
const vec4 shadowcolor0ClearColor = vec4(1.0, 0.5, 0.0, 1.0);
const float shadowMapFov = 90.0f;
const float shadowIntervalSize = 4.0;
const float sunPathRotation = -40.0;
const float shadowDistance = 0.0;
const int shadowMapResolution = 99999;
const bool generateShadowMipmap = true;
const bool shadowtex1Nearest = true;
const bool shadowColor0Nearest = true;
void main() { gl_FragColor = vec4(sunPathRotation); }",
        )?;
        let expected = ShadowConfig {
            resolution: 512,
            distance: 120.0,
            fov: Some(90.0),
            interval_size: 4.0,
            sun_path_rotation: -40.0,
            mipmap: [true; 2],
            nearest: [false, true],
            color_nearest: [true, false],
            color_format: [Some(BufferFormat::Rg16F), Some(BufferFormat::Rgba8)],
            color_clear: [true, false],
            color_clear_color: [Some([1.0, 0.5, 0.0, 1.0]), None],
            ..ShadowConfig::default()
        };
        assert_eq!(built.shadow, expected);
        Ok(())
    }

    #[test]
    fn options_change_the_translation() -> Result<(), String> {
        let source = "//#define FILTER
#define TAPS 2 // [2 4]
uniform sampler2D shadowtex0;
#ifdef FILTER
const bool shadowHardwareFiltering = true;
#define READ(at) shadow2D(shadowtex0, at).x
#else
#define READ(at) step(at.z, texture2D(shadowtex0, at.xy).x)
#endif
void main() {
    vec3 at = vec3(0.5);
    float lit = 0.0;
    for (int i = 0; i < TAPS; i++) { lit += READ(at); }
    gl_FragColor = vec4(lit);
}";
        let files = PackFiles::from_texts(&[("a.vsh", DEFAULT_VERTEX), ("a.fsh", source)]);
        let off = build_files(&files, &BTreeMap::new(), layout::COLORTEX_TOTAL)?;
        assert!(off.translated.comparisons.is_empty());
        let chosen = [("FILTER", "true"), ("TAPS", "4")]
            .map(|(name, value)| (name.to_owned(), value.to_owned()));
        let on = build_files(&files, &BTreeMap::from(chosen), layout::COLORTEX_TOTAL)?;
        assert_compares(&on, &[layout::SHADOWTEX0_BINDING]);
        assert!(on.glsl.contains("i < 4") && off.glsl.contains("i < 2"));
        Ok(())
    }
}
