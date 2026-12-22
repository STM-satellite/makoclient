//! What a translated program expects from the renderer: the uniform block, the bindings and the vertex inputs.

/// `@group` of the uniform block.
pub const GLOBALS_GROUP: u32 = 0;
pub const GLOBALS_BINDING: u32 = 0;

/// `@group` of the textures and samplers.
pub const TEXTURES_GROUP: u32 = 1;
/// `colortexN` is `COLORTEX0_BINDING + N`, for N up to 7.
pub const COLORTEX0_BINDING: u32 = 0;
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
} mako;
";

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
        let rust = offsets!(view view_inv proj proj_inv camera_pos render_origin screen_size time
            fog_color env prev_camera_pos sun_pos moon_pos shadow_light_pos up_pos sky_color fog_params
            eye_params vision_params misc_params model_view projection model_view_proj normal_mat texture_mat);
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
        assert_eq!(GLOBALS_SIZE, 832);
        // The part WGSL packs already use.
        assert_eq!(offset_of!(MakoPackGlobals, camera_pos), 256);
        assert_eq!(offset_of!(MakoPackGlobals, env), 336);
        assert_eq!(offset_of!(MakoPackGlobals, prev_camera_pos), 352);
        Ok(())
    }
}
