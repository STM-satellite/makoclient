//! What a translated program expects from the renderer: the uniform block, the bindings and the vertex inputs.
//! Also the types for what a pack asks of the renderer: buffer formats, blending, shadows and its properties.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::sync::Arc;

/// `@group` of the uniform block.
pub const GLOBALS_GROUP: u32 = 0;
pub const GLOBALS_BINDING: u32 = 0;

/// `@group` of the textures and samplers.
pub const TEXTURES_GROUP: u32 = 1;
/// `colortexN` is `COLORTEX0_BINDING + N`, for N up to 7. [`colortex_binding`] knows all of them.
pub const COLORTEX0_BINDING: u32 = 0;
/// How many `colortex` have their bindings from [`COLORTEX0_BINDING`] on. There are [`COLORTEX_TOTAL`].
pub const COLORTEX_COUNT: u32 = 8;
/// `depthtexN` is `DEPTHTEX0_BINDING + N`, for N up to 2. Bound as unfilterable float, not as a depth texture.
pub const DEPTHTEX0_BINDING: u32 = 8;
pub const DEPTHTEX_COUNT: u32 = 3;
/// `texture`, also called `gtexture` or `tex`: the block atlas or the entity texture.
pub const TEXTURE_BINDING: u32 = 11;
pub const LIGHTMAP_BINDING: u32 = 12;
pub const NOISETEX_BINDING: u32 = 13;
/// Reads everything but `depthtexN`.
pub const LINEAR_SAMPLER_BINDING: u32 = 14;
/// Reads `depthtexN`; non-filtering.
pub const NEAREST_SAMPLER_BINDING: u32 = 15;
// The renderer has samplers of its own at 16 and 17.
/// `colortexN` is `COLORTEX8_BINDING + N - 8`, for N from 8 to 15.
pub const COLORTEX8_BINDING: u32 = 18;
pub const COLORTEX_TOTAL: u32 = 16;
/// `shadowtexN` is `SHADOWTEX0_BINDING + N`. A depth texture for the programs that list it in
/// [`crate::CompiledProgram::comparisons`], unfilterable float for the others.
pub const SHADOWTEX0_BINDING: u32 = 26;
pub const SHADOWTEX_COUNT: u32 = 2;
/// `shadowcolorN` is `SHADOWCOLOR0_BINDING + N`.
pub const SHADOWCOLOR0_BINDING: u32 = 28;
pub const SHADOWCOLOR_COUNT: u32 = 2;
/// Compares with `shadowtexN`: 1 where the reference is less than or equal to the depth.
pub const SHADOW_CMP_SAMPLER_BINDING: u32 = 30;
/// `normals`: the `_n` textures of a resource pack, with the same places as in `texture`.
pub const NORMALS_BINDING: u32 = 31;
/// `specular`: the same for the `_s` textures.
pub const SPECULAR_BINDING: u32 = 32;
// The renderer has two more samplers of its own at 33 and 34.

/// All textures of [`TEXTURES_GROUP`]. A program only reads those in [`crate::CompiledProgram::textures`].
pub const SAMPLED_TEXTURE_COUNT: u32 =
    COLORTEX_TOTAL + DEPTHTEX_COUNT + SHADOWTEX_COUNT + SHADOWCOLOR_COUNT + 5;
/// The `max_sampled_textures_per_shader_stage` the layout has to fit in.
pub const MAX_SAMPLED_TEXTURES: u32 = 32;
const _: () = assert!(SAMPLED_TEXTURE_COUNT <= MAX_SAMPLED_TEXTURES);

/// The side of `noisetex` if the pack has no `const int noiseTextureResolution`.
pub const DEFAULT_NOISE_RESOLUTION: u32 = 256;
/// What `noiseTextureResolution` is clamped to.
pub const NOISE_RESOLUTIONS: RangeInclusive<u32> = 16..=2048;

/// A picture from the pack's own files that takes the place of a sampler (`texture.<stage>.<sampler>`). It has no
/// binding of its own: [`crate::CompiledProgram::custom_textures`] says which one it is read from. Its first row is
/// at v = 0, also where it replaces a render target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomTexture {
    /// Below `shaders/`.
    pub path: String,
    /// The PNG file as it is in the pack.
    pub png: Arc<[u8]>,
    /// Linear filtering and not nearest, from `<path>.mcmeta`.
    pub blur: bool,
    /// Clamped to the edge and not repeated.
    pub clamp: bool,
}

/// The most attachments a program can draw to.
pub const MAX_DRAW_BUFFERS: usize = 8;

/// The binding of `colortex{index}`.
pub const fn colortex_binding(index: u32) -> Option<u32> {
    if index < COLORTEX_COUNT {
        Some(COLORTEX0_BINDING + index)
    } else if index < COLORTEX_TOTAL {
        Some(COLORTEX8_BINDING + index - COLORTEX_COUNT)
    } else {
        None
    }
}

/// The entry points of the translated modules.
pub const VERTEX_ENTRY: &str = "vs_main";
pub const FRAGMENT_ENTRY: &str = "fs_main";

/// `@location` of the vertex inputs. All are floats; a program only declares those it reads.
pub mod vertex {
    /// `gl_Vertex`, before the model-view matrix.
    pub const POSITION: u32 = 0;
    pub const COLOR: u32 = 1;
    pub const NORMAL: u32 = 2;
    /// `gl_MultiTexCoord0`.
    pub const TEX_COORD: u32 = 3;
    /// `gl_MultiTexCoord1`: block and sky light from 0 to 240. The texture matrix scales it to the lightmap.
    pub const LIGHT_COORD: u32 = 4;
    /// `mc_Entity`: the id from `block.properties` (or the block's own id) in x.
    pub const ENTITY: u32 = 5;
    pub const MID_TEX_COORD: u32 = 6;
    pub const TANGENT: u32 = 7;
}

/// The uniform block. Only `vec4` and `mat4` fields, so `repr(C)` and `std140` are the same.
///
/// The first 352 bytes are what WGSL packs get. For GLSL packs, `view` has to map positions relative to
/// `camera_pos` (so `render_origin` equals `camera_pos`), because that is what `gbufferModelView` means.
/// `proj` keeps depth from 0 to 1 as everywhere in the renderer; the translated code converts it for the pack.
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct MakoPackGlobals {
    pub view: [[f32; 4]; 4],
    pub view_inv: [[f32; 4]; 4],
    pub proj: [[f32; 4]; 4],
    pub proj_inv: [[f32; 4]; 4],
    pub camera_pos: [f32; 4],
    pub render_origin: [f32; 4],
    /// Width, height, 1 / width, 1 / height.
    pub screen_size: [f32; 4],
    /// Seconds, world time in ticks, frame number, sun angle from 0 to 1.
    pub time: [f32; 4],
    pub fog_color: [f32; 4],
    /// Rain, wetness, effect strength, debug view.
    pub env: [f32; 4],
    pub prev_camera_pos: [f32; 4],
    /// This and the next three are directions in view space, 100 long.
    pub sun_pos: [f32; 4],
    pub moon_pos: [f32; 4],
    pub shadow_light_pos: [f32; 4],
    pub up_pos: [f32; 4],
    pub sky_color: [f32; 4],
    /// `fogStart`, `fogEnd`, `fogDensity`, `isEyeInWater`.
    pub fog_params: [f32; 4],
    /// `eyeBrightness` in xy, `eyeBrightnessSmooth` in zw.
    pub eye_params: [f32; 4],
    /// `nightVision`, `blindness`, `near`, `far`.
    pub vision_params: [f32; 4],
    /// `aspectRatio`, `heldItemId`, `heldBlockLightValue`, `hideGUI`.
    pub misc_params: [f32; 4],
    /// `gl_ModelViewMatrix`.
    pub model_view: [[f32; 4]; 4],
    /// `gl_ProjectionMatrix`, with OpenGL's depth from -1 to 1 (as is `model_view_proj`).
    pub projection: [[f32; 4]; 4],
    pub model_view_proj: [[f32; 4]; 4],
    /// `gl_NormalMatrix` in the upper left 3x3.
    pub normal_mat: [[f32; 4]; 4],
    /// `gl_TextureMatrix[0]`.
    pub texture_mat: [[f32; 4]; 4],
    /// From positions relative to `camera_pos` to the light's view space.
    pub shadow_model_view: [[f32; 4]; 4],
    pub shadow_model_view_inv: [[f32; 4]; 4],
    /// Depth from 0 to 1, like `proj`.
    pub shadow_proj: [[f32; 4]; 4],
    pub shadow_proj_inv: [[f32; 4]; 4],
    /// `shadowMapResolution`, `shadowDistance`, `shadowMapFov`, `sunPathRotation`: [`ShadowConfig::params`].
    pub shadow_params: [f32; 4],
    /// `shadowIntervalSize`, `renderStage` (a [`RenderStage`]), `fogMode` (a [`FogMode`]), `frameTime`
    /// (seconds; [`ShadowConfig::extra`] leaves it 0 for the renderer to fill in).
    pub shadow_extra: [f32; 4],
    /// The pack's own uniforms, by [`CustomUniformSlot::slot`].
    pub custom_uniforms: [[f32; 4]; CUSTOM_UNIFORM_SLOTS],
    /// Last frame's `view`.
    pub gbuffer_previous_model_view: [[f32; 4]; 4],
    /// Last frame's `proj`. Depth from 0 to 1, like `proj`.
    pub gbuffer_previous_projection: [[f32; 4]; 4],
}

/// How many `uniform.<type>.<name>` lines of `shaders.properties` have room in the block.
pub const CUSTOM_UNIFORM_SLOTS: usize = 64;

/// The types a pack can give the uniforms and variables in `shaders.properties`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CustomUniformType {
    Float,
    Int,
    Bool,
    Vec2,
    Vec3,
    Vec4,
}

impl CustomUniformType {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "float" => Self::Float,
            "int" => Self::Int,
            "bool" => Self::Bool,
            "vec2" => Self::Vec2,
            "vec3" => Self::Vec3,
            "vec4" => Self::Vec4,
            _ => return None,
        })
    }

    /// The name in GLSL.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Float => "float",
            Self::Int => "int",
            Self::Bool => "bool",
            Self::Vec2 => "vec2",
            Self::Vec3 => "vec3",
            Self::Vec4 => "vec4",
        }
    }

    /// How many numbers a value has.
    pub const fn components(self) -> usize {
        match self {
            Self::Float | Self::Int | Self::Bool => 1,
            Self::Vec2 => 2,
            Self::Vec3 => 3,
            Self::Vec4 => 4,
        }
    }
}

/// Where a uniform of the pack is in [`MakoPackGlobals::custom_uniforms`]. Whole numbers and truth values are
/// floats there, in x.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomUniformSlot {
    pub name: String,
    pub ty: CustomUniformType,
    pub slot: usize,
}

/// A `uniform.<type>.<name>` or `variable.<type>.<name>` line of `shaders.properties`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomEntry {
    pub name: String,
    pub ty: CustomUniformType,
    /// `None` for variables, which only other expressions see, and for uniforms there is no room for.
    pub slot: Option<usize>,
    /// What comes after the `=`, as written.
    pub expression: String,
}

pub const GLOBALS_SIZE: u64 = size_of::<MakoPackGlobals>() as u64;

/// [`MakoPackGlobals`] in GLSL.
pub(crate) const GLOBALS_GLSL: &str = "\
layout(set = 0, binding = 0, std140) uniform MakoPackGlobals {
    mat4 view;
    mat4 view_inv;
    mat4 proj;
    mat4 proj_inv;
    vec4 camera_pos;
    vec4 render_origin;
    vec4 screen_size;
    vec4 time;
    vec4 fog_color;
    vec4 env;
    vec4 prev_camera_pos;
    vec4 sun_pos;
    vec4 moon_pos;
    vec4 shadow_light_pos;
    vec4 up_pos;
    vec4 sky_color;
    vec4 fog_params;
    vec4 eye_params;
    vec4 vision_params;
    vec4 misc_params;
    mat4 model_view;
    mat4 projection;
    mat4 model_view_proj;
    mat4 normal_mat;
    mat4 texture_mat;
    mat4 shadow_model_view;
    mat4 shadow_model_view_inv;
    mat4 shadow_proj;
    mat4 shadow_proj_inv;
    vec4 shadow_params;
    vec4 shadow_extra;
    vec4 mako_custom[64];
    mat4 gbuffer_previous_model_view;
    mat4 gbuffer_previous_projection;
} mako;
";

macro_rules! render_stages {
    ($none:ident, $none_define:literal; $($stage:ident = $value:literal, $define:literal;)*) => {
        /// What is being drawn, for the uniform `renderStage`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
        #[repr(u32)]
        pub enum RenderStage {
            #[default]
            $none = 0,
            $($stage = $value,)*
        }

        /// The macros packs compare `renderStage` with.
        pub const RENDER_STAGES: &[(&str, RenderStage)] = &[
            ($none_define, RenderStage::$none),
            $(($define, RenderStage::$stage),)*
        ];
    };
}

render_stages! {
    None, "MC_RENDER_STAGE_NONE";
    Sky = 1, "MC_RENDER_STAGE_SKY";
    Sunset = 2, "MC_RENDER_STAGE_SUNSET";
    Sun = 3, "MC_RENDER_STAGE_SUN";
    Moon = 4, "MC_RENDER_STAGE_MOON";
    Stars = 5, "MC_RENDER_STAGE_STARS";
    Void = 6, "MC_RENDER_STAGE_VOID";
    TerrainSolid = 7, "MC_RENDER_STAGE_TERRAIN_SOLID";
    TerrainCutoutMipped = 8, "MC_RENDER_STAGE_TERRAIN_CUTOUT_MIPPED";
    TerrainCutout = 9, "MC_RENDER_STAGE_TERRAIN_CUTOUT";
    Entities = 10, "MC_RENDER_STAGE_ENTITIES";
    BlockEntities = 11, "MC_RENDER_STAGE_BLOCK_ENTITIES";
    Destroy = 12, "MC_RENDER_STAGE_DESTROY";
    Outline = 13, "MC_RENDER_STAGE_OUTLINE";
    Debug = 14, "MC_RENDER_STAGE_DEBUG";
    HandSolid = 15, "MC_RENDER_STAGE_HAND_SOLID";
    TerrainTranslucent = 16, "MC_RENDER_STAGE_TERRAIN_TRANSLUCENT";
    Tripwire = 17, "MC_RENDER_STAGE_TRIPWIRE";
    Particles = 18, "MC_RENDER_STAGE_PARTICLES";
    Clouds = 19, "MC_RENDER_STAGE_CLOUDS";
    RainSnow = 20, "MC_RENDER_STAGE_RAIN_SNOW";
    WorldBorder = 21, "MC_RENDER_STAGE_WORLD_BORDER";
    HandTranslucent = 22, "MC_RENDER_STAGE_HAND_TRANSLUCENT";
}

/// The kind of fog, for the uniform `fogMode`: OpenGL's own numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum FogMode {
    /// `GL_LINEAR`
    #[default]
    Linear = 9729,
    /// `GL_EXP`
    Exp = 2048,
    /// `GL_EXP2`
    Exp2 = 2049,
}

macro_rules! buffer_formats {
    ($($format:ident $name:literal;)*) => {
        /// The formats a pack can ask for with `const int colortexNFormat = ...`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum BufferFormat {
            $($format,)*
        }

        impl BufferFormat {
            pub const ALL: &[Self] = &[$(Self::$format,)*];

            /// The OpenGL name, like `RGBA16F`.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Self::$format => $name,)*
                }
            }
        }
    };
}

buffer_formats! {
    R8 "R8";
    Rg8 "RG8";
    Rgb8 "RGB8";
    Rgba8 "RGBA8";
    R8Snorm "R8_SNORM";
    Rg8Snorm "RG8_SNORM";
    Rgb8Snorm "RGB8_SNORM";
    Rgba8Snorm "RGBA8_SNORM";
    R8I "R8I";
    Rg8I "RG8I";
    Rgb8I "RGB8I";
    Rgba8I "RGBA8I";
    R8Ui "R8UI";
    Rg8Ui "RG8UI";
    Rgb8Ui "RGB8UI";
    Rgba8Ui "RGBA8UI";
    R16 "R16";
    Rg16 "RG16";
    Rgb16 "RGB16";
    Rgba16 "RGBA16";
    R16Snorm "R16_SNORM";
    Rg16Snorm "RG16_SNORM";
    Rgb16Snorm "RGB16_SNORM";
    Rgba16Snorm "RGBA16_SNORM";
    R16F "R16F";
    Rg16F "RG16F";
    Rgb16F "RGB16F";
    Rgba16F "RGBA16F";
    R16I "R16I";
    Rg16I "RG16I";
    Rgb16I "RGB16I";
    Rgba16I "RGBA16I";
    R16Ui "R16UI";
    Rg16Ui "RG16UI";
    Rgb16Ui "RGB16UI";
    Rgba16Ui "RGBA16UI";
    R32F "R32F";
    Rg32F "RG32F";
    Rgb32F "RGB32F";
    Rgba32F "RGBA32F";
    R32I "R32I";
    Rg32I "RG32I";
    Rgb32I "RGB32I";
    Rgba32I "RGBA32I";
    R32Ui "R32UI";
    Rg32Ui "RG32UI";
    Rgb32Ui "RGB32UI";
    Rgba32Ui "RGBA32UI";
    Rgba2 "RGBA2";
    Rgba4 "RGBA4";
    R3G3B2 "R3_G3_B2";
    Rgb565 "RGB565";
    Rgb5A1 "RGB5_A1";
    Rgb10A2 "RGB10_A2";
    Rgb10A2Ui "RGB10_A2UI";
    R11fG11fB10f "R11F_G11F_B10F";
    Rgb9E5 "RGB9_E5";
}

/// What OpenGL does to a color when it writes it to a buffer. The renderer's own format can hold more than the one
/// the pack asked for (half floats instead of `RGBA16`), so the translated programs do it themselves.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OutputClamp {
    None,
    /// From 0 to 1.
    Unorm,
    /// From -1 to 1.
    Snorm,
    /// At least 0.
    NonNegative,
}

impl BufferFormat {
    /// What a buffer has if the pack does not say.
    pub const DEFAULT: Self = Self::Rgba8;

    /// The range of what a program writes to this format.
    pub fn output_clamp(self) -> OutputClamp {
        match self {
            Self::R11fG11fB10f | Self::Rgb9E5 => OutputClamp::NonNegative,
            _ if self.is_integer() || self.name().ends_with('F') => OutputClamp::None,
            _ if self.name().ends_with("_SNORM") => OutputClamp::Snorm,
            _ => OutputClamp::Unorm,
        }
    }

    /// Also takes `RGBA` and `RGB`, which mean 8 bits.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "RGBA" => Some(Self::Rgba8),
            "RGB" => Some(Self::Rgb8),
            _ => Self::ALL.iter().copied().find(|known| known.name() == name),
        }
    }

    /// Integer formats cannot be filtered or blended.
    pub fn is_integer(self) -> bool {
        self.name().ends_with('I')
    }

    pub fn has_alpha(self) -> bool {
        let name = self.name();
        name.starts_with("RGBA") || name.contains("_A")
    }
}

macro_rules! blend_factors {
    ($($factor:ident $name:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum BlendFactor {
            $($factor,)*
        }

        impl BlendFactor {
            pub fn parse(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$factor),)*
                    _ => None,
                }
            }
        }
    };
}

blend_factors! {
    Zero "ZERO";
    One "ONE";
    SrcColor "SRC_COLOR";
    OneMinusSrcColor "ONE_MINUS_SRC_COLOR";
    DstColor "DST_COLOR";
    OneMinusDstColor "ONE_MINUS_DST_COLOR";
    SrcAlpha "SRC_ALPHA";
    OneMinusSrcAlpha "ONE_MINUS_SRC_ALPHA";
    DstAlpha "DST_ALPHA";
    OneMinusDstAlpha "ONE_MINUS_DST_ALPHA";
    SrcAlphaSaturate "SRC_ALPHA_SATURATE";
}

/// `blend.<program>` or `blend.<program>.<buffer>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlendOverride {
    Off,
    Factors {
        src: BlendFactor,
        dst: BlendFactor,
        src_alpha: BlendFactor,
        dst_alpha: BlendFactor,
    },
}

/// The shadow map, from the `const` lines of a pack.
#[derive(Debug, Clone, PartialEq)]
pub struct ShadowConfig {
    /// `shadowMapResolution`: width and height.
    pub resolution: u32,
    /// `shadowDistance`: half the size of the orthographic box, in blocks.
    pub distance: f32,
    /// `shadowDistanceRenderMul`: what is further away than this many `distance` casts no shadow. Negative
    /// means no limit.
    pub distance_render_mul: f32,
    /// `shadowMapFov`: a perspective projection with this angle in degrees. `None` is orthographic.
    pub fov: Option<f32>,
    /// `shadowIntervalSize`: the light's view moves in steps of this many blocks.
    pub interval_size: f32,
    /// `sunPathRotation` in degrees.
    pub sun_path_rotation: f32,
    /// `shadowHardwareFiltering`, `shadowHardwareFiltering0` and `shadowHardwareFiltering1`, by `shadowtex`.
    pub hardware_filtering: [bool; 2],
    /// `generateShadowMipmap`, `shadowtexMipmap`, `shadowtex0Mipmap`, `shadowtex1Mipmap`.
    pub mipmap: [bool; 2],
    /// `shadowtexNearest`, `shadowtex0Nearest`, `shadow0MinMagNearest`, and the same for 1.
    pub nearest: [bool; 2],
    /// `generateShadowColorMipmap`, `shadowcolor0Mipmap`, `shadowcolor1Mipmap`.
    pub color_mipmap: [bool; 2],
    /// `shadowcolor0Nearest`, `shadowColor0MinMagNearest`, and the same for 1.
    pub color_nearest: [bool; 2],
    /// `shadowcolor0Format`, `shadowcolor1Format`.
    pub color_format: [Option<BufferFormat>; 2],
    /// `shadowcolor0Clear`, `shadowcolor1Clear`.
    pub color_clear: [bool; 2],
    /// `shadowcolor0ClearColor`, `shadowcolor1ClearColor`.
    pub color_clear_color: [Option<[f32; 4]>; 2],
}

impl Default for ShadowConfig {
    fn default() -> Self {
        Self {
            resolution: 1024,
            distance: 160.0,
            distance_render_mul: -1.0,
            fov: None,
            interval_size: 2.0,
            sun_path_rotation: 0.0,
            hardware_filtering: [false; 2],
            mipmap: [false; 2],
            nearest: [false; 2],
            color_mipmap: [false; 2],
            color_nearest: [false; 2],
            color_format: [None; 2],
            color_clear: [true; 2],
            color_clear_color: [None; 2],
        }
    }
}

impl ShadowConfig {
    /// [`MakoPackGlobals::shadow_params`]. An orthographic shadow map has 0 as its angle.
    pub fn params(&self) -> [f32; 4] {
        [
            self.resolution as f32,
            self.distance,
            self.fov.unwrap_or(0.0),
            self.sun_path_rotation,
        ]
    }

    /// [`MakoPackGlobals::shadow_extra`].
    pub fn extra(&self, stage: RenderStage, fog: FogMode) -> [f32; 4] {
        let (stage, fog) = (stage as u32 as f32, fog as u32 as f32);
        [self.interval_size, stage, fog, 0.0]
    }
}

/// Chosen option values by name; toggles have `true` and `false`.
pub type OptionValues = BTreeMap<String, String>;

/// One place in a settings screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenEntry {
    Option(String),
    /// `[NAME]`: opens `screen.NAME`.
    Screen(String),
    /// `<profile>`
    Profile,
    /// `<empty>`
    Empty,
    /// `*`: all options that are on no screen.
    Rest,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Screen {
    pub entries: Vec<ScreenEntry>,
    pub columns: Option<u32>,
}

/// What `shaders.properties` says about the settings screen and the renderer. `None` is the game's default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackProperties {
    /// `screen`
    pub main_screen: Option<Screen>,
    /// `screen.<NAME>`
    pub screens: BTreeMap<String, Screen>,
    pub sliders: Vec<String>,
    /// `program.<name>.enabled`, by name (which can have a folder, `world-1/composite`), as written.
    pub program_enabled: BTreeMap<String, String>,
    /// By program and `colortex` number; `None` is for all buffers of the program.
    pub blend: BTreeMap<(String, Option<u8>), BlendOverride>,
    pub vignette: Option<bool>,
    pub underwater_overlay: Option<bool>,
    pub weather: Option<bool>,
    pub old_lighting: Option<bool>,
    pub old_hand_light: Option<bool>,
    pub separate_ao: Option<bool>,
    pub shadow_terrain: Option<bool>,
    pub shadow_translucent: Option<bool>,
    pub shadow_entities: Option<bool>,
    pub shadow_block_entities: Option<bool>,
    /// The game's round shadows, not the shadow map: see [`PackProperties::effective_entity_shadow`].
    pub entity_shadow: Option<bool>,
}

impl PackProperties {
    /// How `program` blends into `colortex{buffer}`, if the pack says so.
    pub fn blend(&self, program: &str, buffer: u8) -> Option<BlendOverride> {
        let get = |buffer| self.blend.get(&(program.to_owned(), buffer)).copied();
        get(Some(buffer)).or_else(|| get(None))
    }

    /// Whether the game's round shadows under entities are drawn. Without a word from the pack, only if it has
    /// no shadow map to take their place.
    pub fn effective_entity_shadow(&self, has_shadow_program: bool) -> bool {
        self.entity_shadow.unwrap_or(!has_shadow_program)
    }
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;

    use super::*;

    #[test]
    fn the_glsl_block_has_the_same_layout() -> Result<(), Box<dyn std::error::Error>> {
        macro_rules! offsets {
            ($($field:ident)*) => {
                vec![$((stringify!($field), offset_of!(MakoPackGlobals, $field) as u32)),*]
            };
        }
        let mut rust = offsets!(view view_inv proj proj_inv camera_pos render_origin screen_size time
            fog_color env prev_camera_pos sun_pos moon_pos shadow_light_pos up_pos sky_color fog_params
            eye_params vision_params misc_params model_view projection model_view_proj normal_mat texture_mat
            shadow_model_view shadow_model_view_inv shadow_proj shadow_proj_inv shadow_params shadow_extra);
        let custom = offset_of!(MakoPackGlobals, custom_uniforms);
        rust.push(("mako_custom", custom as u32));
        rust.extend(offsets!(gbuffer_previous_model_view gbuffer_previous_projection));
        let source = format!(
            "#version 450 core\n{GLOBALS_GLSL}void main() {{ gl_Position = mako.camera_pos; }}"
        );
        let module = naga::front::glsl::Frontend::default()
            .parse(&naga::ShaderStage::Vertex.into(), &source)?;
        let block = module
            .types
            .iter()
            .find_map(|(_, ty)| match &ty.inner {
                naga::TypeInner::Struct { members, span }
                    if ty.name.as_deref() == Some("MakoPackGlobals") =>
                {
                    Some((members, *span))
                }
                _ => None,
            })
            .ok_or("no block")?;
        let glsl: Vec<_> = block
            .0
            .iter()
            .map(|member| (member.name.as_deref().unwrap_or(""), member.offset))
            .collect();
        assert_eq!(glsl, rust);
        assert_eq!(u64::from(block.1), GLOBALS_SIZE);
        assert_eq!(GLOBALS_SIZE, 2272);
        // The part WGSL packs already use.
        assert_eq!(offset_of!(MakoPackGlobals, camera_pos), 256);
        assert_eq!(offset_of!(MakoPackGlobals, env), 336);
        assert_eq!(offset_of!(MakoPackGlobals, prev_camera_pos), 352);
        // And what came with the first GLSL packs.
        assert_eq!(offset_of!(MakoPackGlobals, model_view), 512);
        assert_eq!(offset_of!(MakoPackGlobals, shadow_model_view), 832);
        assert_eq!(offset_of!(MakoPackGlobals, shadow_extra), 1104);
        assert_eq!(custom, 1120);
        let previous = offset_of!(MakoPackGlobals, gbuffer_previous_model_view);
        assert_eq!(previous, 2144);
        let previous = offset_of!(MakoPackGlobals, gbuffer_previous_projection);
        assert_eq!(previous, 2208);
        Ok(())
    }

    #[test]
    fn bindings_do_not_overlap() {
        let mut bindings: Vec<u32> = (0..COLORTEX_TOTAL).filter_map(colortex_binding).collect();
        bindings.extend(DEPTHTEX0_BINDING..DEPTHTEX0_BINDING + DEPTHTEX_COUNT);
        bindings.extend([TEXTURE_BINDING, LIGHTMAP_BINDING, NOISETEX_BINDING]);
        bindings.extend([NORMALS_BINDING, SPECULAR_BINDING]);
        bindings.extend(SHADOWTEX0_BINDING..SHADOWTEX0_BINDING + SHADOWTEX_COUNT);
        bindings.extend(SHADOWCOLOR0_BINDING..SHADOWCOLOR0_BINDING + SHADOWCOLOR_COUNT);
        assert_eq!(bindings.len(), SAMPLED_TEXTURE_COUNT as usize);
        assert_eq!(SAMPLED_TEXTURE_COUNT, 28);
        bindings.extend([
            LINEAR_SAMPLER_BINDING,
            NEAREST_SAMPLER_BINDING,
            SHADOW_CMP_SAMPLER_BINDING,
        ]);
        // The renderer's own.
        bindings.extend([16, 17, 33, 34]);
        bindings.sort_unstable();
        assert_eq!(bindings, (0..=34).collect::<Vec<_>>());
    }

    #[test]
    fn formats_and_stages_have_names() {
        for format in BufferFormat::ALL {
            assert_eq!(BufferFormat::parse(format.name()), Some(*format));
        }
        assert_eq!(BufferFormat::parse("RGBA"), Some(BufferFormat::Rgba8));
        assert_eq!(BufferFormat::parse("RGBA7"), None);
        assert!(BufferFormat::Rgb10A2.has_alpha() && !BufferFormat::R11fG11fB10f.has_alpha());
        assert!(BufferFormat::R32Ui.is_integer() && !BufferFormat::R32F.is_integer());
        for (format, expected) in [
            (BufferFormat::DEFAULT, OutputClamp::Unorm),
            (BufferFormat::R3G3B2, OutputClamp::Unorm),
            (BufferFormat::Rgb565, OutputClamp::Unorm),
            (BufferFormat::Rgb5A1, OutputClamp::Unorm),
            (BufferFormat::Rgb10A2, OutputClamp::Unorm),
            (BufferFormat::R16, OutputClamp::Unorm),
            (BufferFormat::Rg16Snorm, OutputClamp::Snorm),
            (BufferFormat::Rgb9E5, OutputClamp::NonNegative),
            (BufferFormat::Rgb32F, OutputClamp::None),
            (BufferFormat::Rgb10A2Ui, OutputClamp::None),
        ] {
            assert_eq!(format.output_clamp(), expected, "{format:?}");
        }
        for (value, (name, stage)) in (0..).zip(RENDER_STAGES) {
            assert_eq!(*stage as u32, value, "{name}");
        }
    }
}
