//! The uniforms of OptiFine packs.

use glam::{DVec3, IVec3, Mat3, Mat4, Vec3, Vec4};
use mako_shaderpack::expr::{CustomUniforms, ExprInputs, ExprState};
use mako_shaderpack::layout::{
    CUSTOM_UNIFORM_SLOTS, FogMode, MakoPackGlobals, RenderStage, ShadowConfig,
};
use mako_world::Medium;
use mako_world::biome::{PLAINS, biome_climate};

use crate::daylight::{Environment, FogShape, UNLIMITED_FOG_CHUNKS};
use crate::shader_pipeline::{COUNTER_WRAP, DAY_TICKS, FRAME_WRAP, POSITION_WRAP, ease_wetness};
use crate::shadow_pass::{ShadowCamera, light_direction, path_tilt, sun_direction};

/// How long OptiFine's sun, moon and up vectors are.
const DIRECTION_LENGTH: f32 = 100.0;
const EYE_BRIGHTNESS_HALF_LIFE: f32 = 0.5;
const BLINDNESS_FADE_TICKS: f32 = 20.0;
const NEAR: f32 = 0.05;
/// `frameTime` when no time has passed, as on the first frame.
const DEFAULT_FRAME_TIME: f32 = 1.0 / 60.0;
/// Where the sky is in the depth buffer, as in `sky.wgsl`.
const SKY_DEPTH: f32 = 0.999_999_5;
/// OpenGL's clip space depth from ours.
const TO_GL: Mat4 = Mat4::from_cols(
    Vec4::X,
    Vec4::Y,
    Vec4::new(0.0, 0.0, 2.0, 0.0),
    Vec4::new(0.0, 0.0, -1.0, 1.0),
);

/// What only OptiFine packs want to know about the player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShaderPlayer {
    /// The 1.8.9 id of the item in the hand, -1 for none.
    pub held_item: i32,
    /// The light level of that item as a block.
    pub held_light: u8,
    /// Block and sky light level at the eyes, 0 to 15.
    pub eye_light: [u8; 2],
    /// The 1.8.9 id of the biome at the eyes.
    pub biome: u8,
    pub hide_gui: bool,
}

impl Default for ShaderPlayer {
    fn default() -> Self {
        Self {
            held_item: -1,
            held_light: 0,
            eye_light: [0, 15],
            biome: PLAINS,
            hide_gui: false,
        }
    }
}

/// Everything a frame needs, in Mako's own terms.
pub(crate) struct GlslFrame<'a> {
    /// Maps positions relative to `origin`.
    pub view: Mat4,
    pub proj: Mat4,
    pub hand_view: Mat4,
    pub hand_proj: Mat4,
    pub feet: DVec3,
    pub origin: IVec3,
    /// The eye relative to `origin`.
    pub eye: Vec3,
    pub seconds: f64,
    pub world_time: f64,
    pub environment: &'a Environment,
    pub medium: Medium,
    pub night_vision: f32,
    pub blindness: i32,
    pub render_chunks: Option<u32>,
    pub strength: f32,
    pub debug_view: bool,
    pub player: ShaderPlayer,
}

/// Where the vertices of a draw are: each has its own matrices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Space {
    /// Positions relative to the render origin.
    World,
    /// Positions relative to the eye, at the back of the depth range.
    Sky,
    /// The same, turned with the path of the sun.
    SkyPath,
    /// Positions relative to the eye.
    Clouds,
    Hand,
    /// Positions relative to the render origin, seen from the light.
    Shadow,
    /// Positions from (0, 0) at the bottom left to (1, 1).
    Screen,
}

macro_rules! slots {
    ($($slot:ident: $space:ident $stage:ident $shadow_map:literal;)*) => {
        /// What is drawn: each has a uniform block of its own, in this order.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(super) enum Slot {
            $($slot,)*
        }

        pub(super) const SLOTS: &[Slot] = &[$(Slot::$slot,)*];

        impl Slot {
            /// Its space, its `renderStage`, and whether it draws to the shadow map.
            fn parts(self) -> (Space, RenderStage, bool) {
                match self {
                    $(Self::$slot => (Space::$space, RenderStage::$stage, $shadow_map),)*
                }
            }
        }
    };
}

slots! {
    Solid: World TerrainSolid false;
    Cutout: World TerrainCutout false;
    Translucent: World TerrainTranslucent false;
    Entities: World Entities false;
    BlockEntities: World BlockEntities false;
    Cracks: World Destroy false;
    Sky: Sky Sky false;
    Sunset: Sky Sunset false;
    Stars: SkyPath Stars false;
    Sun: SkyPath Sun false;
    Moon: SkyPath Moon false;
    Weather: World RainSnow false;
    Clouds: Clouds Clouds false;
    Particles: World Particles false;
    Hand: Hand HandSolid false;
    Screen: Screen None false;
    ShadowSolid: Shadow TerrainSolid true;
    ShadowCutout: Shadow TerrainCutout true;
    ShadowTranslucent: Shadow TerrainTranslucent true;
    ShadowEntities: Shadow Entities true;
    ShadowBlockEntities: Shadow BlockEntities true;
    ShadowScreen: Screen None true;
}

/// What carries over from one frame to the next.
#[derive(Debug, Default)]
pub(super) struct History {
    frame: u32,
    last: Option<Last>,
    /// The uniforms of the pack's own, and what they remember.
    custom: CustomUniforms,
    state: ExprState,
}

impl History {
    pub fn new(custom: CustomUniforms) -> Self {
        Self {
            custom,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Last {
    seconds: f64,
    feet: DVec3,
    wetness: f32,
    eye_brightness: [f32; 2],
    /// `MakoPackGlobals::view`, so relative to `cameraPosition`.
    view: Mat4,
    proj: Mat4,
}

fn fog_mode_of(shape: FogShape) -> FogMode {
    match shape {
        FogShape::Distance | FogShape::Linear { .. } => FogMode::Linear,
        FogShape::Exponential(_) => FogMode::Exp,
    }
}

fn wrap(position: DVec3) -> Vec3 {
    DVec3::new(
        position.x % POSITION_WRAP,
        position.y,
        position.z % POSITION_WRAP,
    )
    .as_vec3()
}

/// The uniform `frameTime`: always finite and above 0, since packs divide by it.
fn frame_time(delta: f32) -> f32 {
    if !delta.is_finite() || delta <= 0.0 {
        DEFAULT_FRAME_TIME
    } else {
        delta.clamp(1.0 / 1000.0, 0.25)
    }
}

fn normal_matrix(model_view: Mat4) -> Mat4 {
    let part = Mat3::from_mat4(model_view);
    let normal = part.inverse().transpose();
    Mat4::from_mat3(if normal.is_finite() { normal } else { part })
}

impl GlslFrame<'_> {
    /// From positions relative to the render origin to those relative to `cameraPosition`.
    fn camera_from_origin(&self) -> Mat4 {
        Mat4::from_translation((self.origin.as_dvec3() - self.feet).as_vec3())
    }

    fn shadow_camera(&self, config: &ShadowConfig) -> ShadowCamera {
        ShadowCamera::new(config, self.environment.angle, self.feet)
    }

    /// What the light sees, for positions relative to the render origin.
    pub fn shadow_view_proj(&self, config: &ShadowConfig) -> Mat4 {
        let camera = self.shadow_camera(config);
        camera.projection * camera.model_view * self.camera_from_origin()
    }

    /// The projection for `space` (with our depth range) and what goes before it.
    fn matrices(&self, space: Space, tilt: f32, shadow: &ShadowCamera) -> (Mat4, Mat4) {
        let from_eye = self.view * Mat4::from_translation(self.eye);
        match space {
            Space::World => (self.proj, self.view),
            Space::Clouds => (self.proj, from_eye),
            Space::Sky => {
                let mut rows = self.proj.transpose();
                rows.z_axis = rows.w_axis * SKY_DEPTH;
                (rows.transpose(), from_eye)
            }
            Space::SkyPath => {
                let (proj, view) = self.matrices(Space::Sky, tilt, shadow);
                (proj, view * path_tilt(tilt))
            }
            Space::Shadow => (
                shadow.projection,
                shadow.model_view * self.camera_from_origin(),
            ),
            Space::Hand => (self.hand_proj, self.hand_view),
            Space::Screen => (
                Mat4::orthographic_rh(0.0, 1.0, 0.0, 1.0, -1.0, 1.0),
                Mat4::IDENTITY,
            ),
        }
    }

    /// The uniform block for each of [`SLOTS`].
    pub(super) fn globals(
        &self,
        size: (u32, u32),
        config: &ShadowConfig,
        history: &mut History,
    ) -> Vec<MakoPackGlobals> {
        let env = self.environment;
        let light = self.player.eye_light;
        let eye_brightness = light.map(|level| f32::from(level.min(15)) * 16.0);
        // `view` is relative to the origin, but a pack's gbufferModelView is relative to cameraPosition.
        let view =
            self.view * Mat4::from_translation((self.feet - self.origin.as_dvec3()).as_vec3());
        // On the first frame nothing has moved.
        let last = history.last.unwrap_or(Last {
            seconds: self.seconds,
            feet: self.feet,
            wetness: env.weather.rain,
            eye_brightness,
            view,
            proj: self.proj,
        });
        let passed = (self.seconds - last.seconds).max(0.0) as f32;
        let delta = frame_time((self.seconds - last.seconds) as f32);
        let extra = |stage| {
            let mut extra = config.extra(stage, fog_mode_of(env.shape));
            extra[3] = delta;
            extra
        };
        let wetness = ease_wetness(last.wetness, env.weather.rain, passed);
        let keep = 0.5_f32.powf(passed / EYE_BRIGHTNESS_HALF_LIFE);
        let [block, sky] = eye_brightness;
        let smooth = [
            block + (last.eye_brightness[0] - block) * keep,
            sky + (last.eye_brightness[1] - sky) * keep,
        ];
        let frame = history.frame;
        history.frame = (frame + 1) % FRAME_WRAP;
        history.last = Some(Last {
            seconds: self.seconds,
            feet: self.feet,
            wetness,
            eye_brightness: smooth,
            view,
            proj: self.proj,
        });

        let camera = wrap(self.feet);
        // The step since the last frame stays right where the position wraps.
        let previous = camera - (self.feet - last.feet).as_vec3();
        let toward = |direction: Vec3| {
            let turned = view.transform_vector3(direction).normalize_or_zero();
            (turned * DIRECTION_LENGTH).extend(0.0).to_array()
        };
        let sun_angle = (env.angle + 0.25).rem_euclid(1.0);
        let tilt = config.sun_path_rotation;
        let sun = sun_direction(env.angle, tilt);
        let shadow_light = light_direction(env.angle, tilt);
        let shadow = self.shadow_camera(config);
        let far = self.render_chunks.unwrap_or(UNLIMITED_FOG_CHUNKS) as f32 * 16.0;
        let (fog_start, fog_end, fog_density) = match env.shape {
            FogShape::Distance => (env.far * env.fog_start, env.far, 0.0),
            FogShape::Linear { start, end } => (start, end, 0.0),
            FogShape::Exponential(density) => (env.far * env.fog_start, env.far, density),
        };
        let medium = match self.medium {
            Medium::Air => 0.0,
            Medium::Water => 1.0,
            Medium::Lava => 2.0,
        };
        let flag = |on: bool| f32::from(u8::from(on));
        let screen_size = |(width, height): (u32, u32)| {
            let (width, height) = (width as f32, height as f32);
            [width, height, 1.0 / width, 1.0 / height]
        };
        let mut base = MakoPackGlobals {
            view: view.to_cols_array_2d(),
            view_inv: view.inverse().to_cols_array_2d(),
            proj: self.proj.to_cols_array_2d(),
            proj_inv: self.proj.inverse().to_cols_array_2d(),
            camera_pos: camera.extend(0.0).to_array(),
            render_origin: camera.extend(0.0).to_array(),
            screen_size: screen_size(size),
            time: [
                (self.seconds % COUNTER_WRAP) as f32,
                self.world_time.rem_euclid(DAY_TICKS) as f32,
                frame as f32,
                sun_angle,
            ],
            fog_color: Vec3::from(env.fog).extend(1.0).to_array(),
            env: [
                env.weather.rain,
                wetness,
                self.strength,
                flag(self.debug_view),
            ],
            prev_camera_pos: previous.extend(0.0).to_array(),
            sun_pos: toward(sun),
            moon_pos: toward(-sun),
            shadow_light_pos: toward(shadow_light),
            up_pos: toward(Vec3::Y),
            sky_color: Vec3::from(env.sky).extend(1.0).to_array(),
            fog_params: [fog_start, fog_end, fog_density, medium],
            eye_params: [block, sky, smooth[0], smooth[1]],
            vision_params: [
                self.night_vision,
                (self.blindness as f32 / BLINDNESS_FADE_TICKS).clamp(0.0, 1.0),
                NEAR,
                far,
            ],
            misc_params: [
                size.0 as f32 / size.1 as f32,
                self.player.held_item as f32,
                f32::from(self.player.held_light),
                flag(self.player.hide_gui),
            ],
            model_view: Mat4::IDENTITY.to_cols_array_2d(),
            projection: Mat4::IDENTITY.to_cols_array_2d(),
            model_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
            normal_mat: Mat4::IDENTITY.to_cols_array_2d(),
            texture_mat: Mat4::IDENTITY.to_cols_array_2d(),
            shadow_model_view: shadow.model_view.to_cols_array_2d(),
            shadow_model_view_inv: shadow.model_view_inv.to_cols_array_2d(),
            shadow_proj: shadow.projection.to_cols_array_2d(),
            shadow_proj_inv: shadow.projection_inv.to_cols_array_2d(),
            shadow_params: config.params(),
            shadow_extra: extra(RenderStage::None),
            custom_uniforms: [[0.0; 4]; CUSTOM_UNIFORM_SLOTS],
            gbuffer_previous_model_view: last.view.to_cols_array_2d(),
            gbuffer_previous_projection: last.proj.to_cols_array_2d(),
        };
        if !history.custom.is_empty() {
            let climate = biome_climate(self.player.biome);
            let inputs = ExprInputs {
                globals: &base,
                frame_time: passed,
                biome: i32::from(self.player.biome),
                temperature: climate.temperature,
                rainfall: climate.rainfall,
            };
            base.custom_uniforms = history.custom.evaluate(&mut history.state, &inputs);
        }
        let slots = SLOTS.iter().map(|slot| {
            let (space, stage, on_shadow_map) = slot.parts();
            let (proj, model_view) = self.matrices(space, tilt, &shadow);
            let projection = TO_GL * proj;
            // `gl_FragCoord` counts from the bottom of what is drawn to.
            let drawn = if on_shadow_map {
                (config.resolution, config.resolution)
            } else {
                size
            };
            MakoPackGlobals {
                screen_size: screen_size(drawn),
                shadow_extra: extra(stage),
                model_view: model_view.to_cols_array_2d(),
                projection: projection.to_cols_array_2d(),
                model_view_proj: (projection * model_view).to_cols_array_2d(),
                normal_mat: normal_matrix(model_view).to_cols_array_2d(),
                ..base
            }
        });
        slots.collect()
    }
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;

    use mako_shaderpack::layout::GLOBALS_SIZE;

    use super::super::GLOBALS_STRIDE;
    use super::*;
    use crate::daylight::{SkyState, WeatherView};
    use crate::shader_pipeline::MakoPackGlobals as Native;

    fn environment(time: f64) -> Environment {
        let state = SkyState {
            time,
            ..SkyState::default()
        };
        Environment::with_weather(state, Some(8), WeatherView::default())
    }

    fn frame(environment: &Environment) -> GlslFrame<'_> {
        let eye = Vec3::new(0.5, 0.62, 0.25);
        GlslFrame {
            view: Mat4::from_rotation_x(0.3)
                * Mat4::from_rotation_y(0.7)
                * Mat4::from_translation(-eye),
            proj: Mat4::perspective_rh(1.2, 1.5, 0.05, 1000.0),
            hand_view: Mat4::IDENTITY,
            hand_proj: Mat4::perspective_rh(1.2, 1.5, 0.05, 10.0),
            feet: DVec3::new(1_000_025.5, 64.0, -1_000_026.75),
            origin: IVec3::new(1_000_025, 65, -1_000_027),
            eye,
            seconds: 10.0,
            world_time: 6000.0,
            environment,
            medium: Medium::Water,
            night_vision: 0.5,
            blindness: 10,
            render_chunks: Some(8),
            strength: 1.0,
            debug_view: false,
            player: ShaderPlayer {
                held_item: 276,
                held_light: 14,
                eye_light: [3, 15],
                biome: 6,
                hide_gui: true,
            },
        }
    }

    fn point(matrix: [[f32; 4]; 4], at: Vec3) -> Vec3 {
        Mat4::from_cols_array_2d(&matrix).project_point3(at)
    }

    #[test]
    fn the_first_352_bytes_are_the_block_wgsl_packs_get() {
        assert_eq!(size_of::<Native>(), 352);
        assert_eq!(offset_of!(MakoPackGlobals, prev_camera_pos), 352);
        macro_rules! same {
            ($($field:ident)*) => {
                $(assert_eq!(offset_of!(MakoPackGlobals, $field), offset_of!(Native, $field));)*
            };
        }
        same!(view view_inv proj proj_inv camera_pos render_origin screen_size time fog_color env);
        // Not only the offsets: the bytes of one, read as the other, are the same fields.
        let env = environment(6000.0);
        let glsl = frame(&env).globals(
            (640, 480),
            &ShadowConfig::default(),
            &mut History::default(),
        )[0];
        let bytes = &bytemuck::bytes_of(&glsl)[..352];
        let native: Native = bytemuck::pod_read_unaligned(bytes);
        assert_eq!(bytemuck::bytes_of(&native), bytes);
        assert_eq!(native.env, glsl.env);
        assert_eq!(native.view, glsl.view);
    }

    #[test]
    fn world_positions_agree_through_every_matrix() {
        let env = environment(6000.0);
        let input = frame(&env);
        let made = input.globals(
            (640, 480),
            &ShadowConfig::default(),
            &mut History::default(),
        );
        let at = |slot: Slot| made[slot as usize];
        let (world, screen) = (at(Slot::Solid), at(Slot::Screen));
        let (sky, clouds) = (at(Slot::Sky), at(Slot::Clouds));
        // A vertex relative to the origin, and the same place relative to cameraPosition.
        let vertex = Vec3::new(3.0, -1.0, -7.0);
        let relative = vertex - (input.feet - input.origin.as_dvec3()).as_vec3();
        let in_view = point(world.model_view, vertex);
        assert!(in_view.abs_diff_eq(point(world.view, relative), 1e-4));
        assert!(point(world.view_inv, in_view).abs_diff_eq(relative, 1e-4));
        // OpenGL's depth from -1 to 1, ours from 0 to 1.
        let gl = point(world.model_view_proj, vertex);
        let ours = input.proj.project_point3(in_view);
        assert!((gl.z - (ours.z * 2.0 - 1.0)).abs() < 1e-5);
        assert_eq!(world.proj, input.proj.to_cols_array_2d());
        // The eye is where the clouds and the sky are measured from.
        assert!(point(clouds.model_view, Vec3::ZERO).abs_diff_eq(Vec3::ZERO, 1e-5));
        let ahead = input.view.inverse().transform_vector3(Vec3::NEG_Z);
        let depth = point(sky.model_view_proj, ahead * 16.0).z;
        assert!((depth * 0.5 + 0.5 - SKY_DEPTH).abs() < 1e-6, "{depth}");
        // (0, 0) is the bottom left of the screen.
        let corner = point(screen.model_view_proj, Vec3::ZERO);
        assert!(corner.truncate().abs_diff_eq(glam::Vec2::NEG_ONE, 1e-6));
        assert_eq!(screen.texture_mat, Mat4::IDENTITY.to_cols_array_2d());
    }

    #[test]
    fn every_uniform_has_its_value() {
        let env = environment(6000.0);
        let input = frame(&env);
        let mut history = History::default();
        let first = input.globals((640, 480), &ShadowConfig::default(), &mut history)[0];
        assert_eq!(first.camera_pos, [1.5, 64.0, -2.75, 0.0]);
        assert_eq!(first.camera_pos, first.prev_camera_pos);
        assert_eq!(first.render_origin, first.camera_pos);
        assert_eq!(first.eye_params, [48.0, 240.0, 48.0, 240.0]);
        assert_eq!(first.vision_params, [0.5, 0.5, 0.05, 128.0]);
        assert_eq!(first.misc_params, [640.0 / 480.0, 276.0, 14.0, 1.0]);
        assert_eq!(first.fog_params[3], 1.0);
        assert!((first.time[3] - 0.25).abs() < 1e-3);
        // Noon: the sun is straight up, and it is what casts shadows.
        for axis in 0..3 {
            assert!((first.sun_pos[axis] - first.up_pos[axis]).abs() < 0.5);
            assert_eq!(first.sun_pos[axis], -first.moon_pos[axis]);
        }
        assert_eq!(first.shadow_light_pos, first.sun_pos);
        assert!((Vec4::from(first.up_pos).length() - 100.0).abs() < 1e-3);

        // Crossing the wrap keeps the step between the frames.
        let mut next = frame(&env);
        next.feet.x += POSITION_WRAP - 1.0;
        next.seconds += 0.5;
        next.player.eye_light = [3, 0];
        let mut before = History::default();
        let mut close = frame(&env);
        close.feet.x = next.feet.x - 2.0;
        close.globals((640, 480), &ShadowConfig::default(), &mut before);
        let second = next.globals((640, 480), &ShadowConfig::default(), &mut before)[0];
        assert!((second.camera_pos[0] - second.prev_camera_pos[0] - 2.0).abs() < 1e-3);
        assert_eq!(second.time[2], 1.0);
        assert!((second.eye_params[3] - 120.0).abs() < 1e-3);

        let night = environment(18_000.0);
        let night = frame(&night).globals((640, 480), &ShadowConfig::default(), &mut history)[0];
        assert_eq!(night.shadow_light_pos, night.moon_pos);
        assert!(night.time[3] > 0.5);
    }

    #[test]
    fn globals_fill_their_stride() {
        assert_eq!(GLOBALS_SIZE, 2272);
        assert_eq!(GLOBALS_SIZE.next_multiple_of(256), GLOBALS_STRIDE);
    }

    #[test]
    fn previous_matrices_are_those_of_the_frame_before() {
        let env = environment(6000.0);
        let (size, config) = ((640, 480), ShadowConfig::default());
        let mut input = frame(&env);
        let mut history = History::default();
        let first = input.globals(size, &config, &mut history);
        input.view = Mat4::from_rotation_y(0.2) * input.view;
        input.proj = Mat4::perspective_rh(1.0, 1.5, 0.05, 1000.0);
        input.feet += DVec3::new(0.25, 0.5, -0.75);
        let second = input.globals(size, &config, &mut history);
        input.view = Mat4::from_rotation_x(-0.1) * input.view;
        input.proj = Mat4::perspective_rh(0.8, 1.5, 0.05, 1000.0);
        input.feet.x += 1.0;
        let third = input.globals(size, &config, &mut history);
        // A pack that was just loaded has no frame before this one.
        let reloaded = input.globals(size, &config, &mut History::new(CustomUniforms::default()));
        assert_ne!(first[0].view, second[0].view);
        assert_ne!(first[0].proj, second[0].proj);
        assert_ne!(second[0].view, third[0].view);
        assert_ne!(second[0].proj, third[0].proj);
        for (made, before) in [
            (&first, &first[0]),
            (&second, &first[0]),
            (&third, &second[0]),
            (&reloaded, &third[0]),
        ] {
            assert_eq!(made.len(), SLOTS.len());
            for globals in made {
                assert_eq!(globals.gbuffer_previous_model_view, before.view);
                assert_eq!(globals.gbuffer_previous_projection, before.proj);
            }
        }
        assert_eq!(first[0].prev_camera_pos, first[0].camera_pos);
        assert_ne!(second[0].prev_camera_pos, second[0].camera_pos);
        assert_eq!(reloaded[0].prev_camera_pos, reloaded[0].camera_pos);
    }

    #[test]
    fn what_stands_still_is_reprojected_to_where_it_was() {
        let env = environment(6000.0);
        let (size, config) = ((640, 480), ShadowConfig::default());
        let mut history = History::default();
        // The step between the frames crosses the wrap of cameraPosition, and the origin moves along.
        let mut before = frame(&env);
        before.feet.x -= 2.0;
        before.origin.x -= 2;
        let mut now = frame(&env);
        now.view = Mat4::from_rotation_x(0.2)
            * Mat4::from_rotation_y(0.8)
            * Mat4::from_translation(-now.eye);
        now.proj = Mat4::perspective_rh(1.0, 1.5, 0.05, 1000.0);
        let first = before.globals(size, &config, &mut history)[0];
        let second = now.globals(size, &config, &mut history)[0];
        assert!((first.camera_pos[0] - second.camera_pos[0]).abs() > 1000.0);

        let in_view = Vec3::new(1.0, -0.5, -8.0);
        let vertex = before.view.inverse().transform_point3(in_view);
        let world = before.origin.as_dvec3() + vertex.as_dvec3();
        let expected = before.proj.project_point3(in_view);
        // As a pack does it: from the depth buffer to the player, and from there to the last frame.
        let vertex = (world - now.origin.as_dvec3()).as_vec3();
        let screen = (now.proj * now.view).project_point3(vertex);
        let player = point(second.view_inv, point(second.proj_inv, screen));
        let camera = |position: [f32; 4]| Vec4::from(position).truncate();
        let step = camera(second.camera_pos) - camera(second.prev_camera_pos);
        let previous = point(second.gbuffer_previous_model_view, player + step);
        assert!(previous.abs_diff_eq(in_view, 1e-2), "{previous}");
        let found = point(second.gbuffer_previous_projection, previous);
        assert!(found.abs_diff_eq(expected, 1e-3), "{found} {expected}");
        assert!(!screen.abs_diff_eq(expected, 1e-2));
    }

    #[test]
    fn custom_uniforms_are_worked_out_once_per_frame() {
        use mako_shaderpack::layout::{CustomEntry, CustomUniformType};
        let entry = |slot, name: &str, expression: &str| CustomEntry {
            name: name.to_owned(),
            ty: CustomUniformType::Float,
            slot: Some(slot),
            expression: expression.to_owned(),
        };
        let custom = CustomUniforms::new(&[
            entry(0, "pixelSizeX", "1.0 / viewWidth"),
            entry(
                1,
                "wet",
                "smooth(1, if(biome == BIOME_SWAMP, 1, 0), 10, 10)",
            ),
            entry(2, "step", "frameTime"),
            entry(3, "dice", "random()"),
        ]);
        let mut history = History::new(custom);
        let env = environment(6000.0);
        let mut input = frame(&env);
        let size = (640, 480);
        let first = input.globals(size, &ShadowConfig::default(), &mut history);
        // The shadow map has another size, but the uniforms stay those of the screen.
        for globals in &first {
            assert_eq!(globals.custom_uniforms, first[0].custom_uniforms);
        }
        let values = first[0].custom_uniforms;
        assert_eq!((values[0][0], values[1][0]), (1.0 / 640.0, 1.0));
        input.player.biome = 1;
        input.seconds += 0.5;
        let second = input.globals(size, &ShadowConfig::default(), &mut history)[0];
        let values = second.custom_uniforms;
        assert_eq!(values[2][0], 0.5);
        assert!((values[1][0] - (-0.05_f32).exp()).abs() < 1e-5);
    }

    #[test]
    fn frame_time_is_always_above_zero() {
        let env = environment(6000.0);
        let mut input = frame(&env);
        let mut history = History::default();
        // The first frame, no time passed, time going back, not a number, a step and a long stall.
        for (seconds, expected) in [
            (10.0, DEFAULT_FRAME_TIME),
            (10.0, DEFAULT_FRAME_TIME),
            (9.0, DEFAULT_FRAME_TIME),
            (f64::NAN, DEFAULT_FRAME_TIME),
            (20.0, DEFAULT_FRAME_TIME),
            (20.125, 0.125),
            (99.0, 0.25),
        ] {
            input.seconds = seconds;
            let made = input.globals((640, 480), &ShadowConfig::default(), &mut history);
            assert!(
                made.iter()
                    .all(|globals| globals.shadow_extra[3] == expected),
                "{seconds}: {}",
                made[0].shadow_extra[3]
            );
        }
        assert_eq!(frame_time(f32::INFINITY), DEFAULT_FRAME_TIME);
        assert_eq!(frame_time(1e-9), 1.0 / 1000.0);
    }

    #[test]
    fn fog_mode_follows_the_fog() {
        let linear = FogShape::Linear {
            start: 1.0,
            end: 2.0,
        };
        for (shape, mode) in [
            (FogShape::Distance, 9729.0),
            (linear, 9729.0),
            (FogShape::Exponential(0.1), 2048.0),
        ] {
            let mut env = environment(6000.0);
            env.shape = shape;
            let made = frame(&env).globals(
                (640, 480),
                &ShadowConfig::default(),
                &mut History::default(),
            );
            assert!(made.iter().all(|globals| globals.shadow_extra[2] == mode));
        }
    }

    #[test]
    fn entities_near_the_camera_are_on_the_shadow_map() {
        let config = ShadowConfig::default();
        for time in [500.0, 3000.0, 6000.0, 11000.0, 18000.0] {
            let env = environment(time);
            let input = frame(&env);
            let made = input.globals((640, 480), &config, &mut History::default());
            let (entities, solid) = (
                made[Slot::ShadowEntities as usize],
                made[Slot::ShadowSolid as usize],
            );
            assert_eq!(entities.model_view_proj, solid.model_view_proj);
            // Entity vertices are relative to the render origin, as those of the terrain are.
            for at in [
                Vec3::ZERO,
                Vec3::new(9.0, -3.0, -20.0),
                Vec3::new(-40.0, 2.0, 30.0),
            ] {
                let mut mesh = crate::EntityMesh::default();
                mesh.set_origin(input.origin);
                mesh.leash_knot(at, crate::Lamp::FULL);
                assert!(!mesh.is_empty());
                for vertex in mesh.positions() {
                    let clip = point(entities.model_view_proj, vertex);
                    let depth = clip.z * 0.5 + 0.5;
                    assert!(
                        clip.x.abs() < 1.0 && clip.y.abs() < 1.0,
                        "{time} {at}: {clip}"
                    );
                    assert!((0.0..=1.0).contains(&depth), "{time} {at}: {clip}");
                    // The same place as in the matrix that culls what the light sees.
                    let world =
                        (input.origin.as_dvec3() + vertex.as_dvec3() - input.feet).as_vec3();
                    let shadow = input.shadow_camera(&config);
                    let seen = (shadow.projection * shadow.model_view).project_point3(world);
                    assert!((clip.truncate() - seen.truncate()).length() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn weather_particles_and_cracks_have_stages_of_their_own() {
        let env = environment(6000.0);
        let config = ShadowConfig::default();
        let made = frame(&env).globals((640, 480), &config, &mut History::default());
        let solid = made[Slot::Solid as usize];
        for (slot, stage, value) in [
            (Slot::Weather, RenderStage::RainSnow, 20.0),
            (Slot::Particles, RenderStage::Particles, 18.0),
            (Slot::Cracks, RenderStage::Destroy, 12.0),
        ] {
            assert_eq!(slot.parts(), (Space::World, stage, false));
            let globals = made[slot as usize];
            assert_eq!(globals.shadow_extra[1], value, "{slot:?}");
            // Their vertices are relative to the render origin, as those of the terrain are.
            assert_eq!(globals.model_view_proj, solid.model_view_proj);
            assert_eq!(globals.screen_size, solid.screen_size);
        }
    }

    #[test]
    fn the_shadow_map_has_its_own_size_stage_and_matrices() {
        let env = environment(9000.0);
        let input = frame(&env);
        let config = ShadowConfig {
            resolution: 2048,
            sun_path_rotation: -30.0,
            ..ShadowConfig::default()
        };
        let made = input.globals((640, 480), &config, &mut History::default());
        assert_eq!(made.len(), SLOTS.len());
        for (n, slot) in SLOTS.iter().enumerate() {
            assert_eq!(*slot as usize, n);
        }
        let shadow = made[Slot::ShadowTranslucent as usize];
        assert_eq!(shadow.screen_size[..2], [2048.0, 2048.0]);
        assert_eq!(made[Slot::ShadowScreen as usize].screen_size[0], 2048.0);
        let stage = |slot: Slot| made[slot as usize].shadow_extra[1];
        assert_eq!(
            stage(Slot::ShadowTranslucent),
            RenderStage::TerrainTranslucent as u32 as f32
        );
        assert_eq!(stage(Slot::Screen), 0.0);
        assert_eq!(shadow.shadow_params, [2048.0, 160.0, 0.0, -30.0]);

        // The way a pack looks a world position up is the way its shadow program drew it.
        let vertex = Vec3::new(3.0, -1.0, -7.0);
        let world = made[Slot::Solid as usize];
        assert_eq!(world.screen_size[..2], [640.0, 480.0]);
        let player = point(world.view_inv, point(world.model_view, vertex));
        let looked_up = point(world.shadow_proj, point(world.shadow_model_view, player));
        let drawn = point(shadow.model_view_proj, vertex);
        assert!(drawn.truncate().abs_diff_eq(looked_up.truncate(), 1e-4));
        assert!((drawn.z * 0.5 + 0.5 - looked_up.z).abs() < 1e-4);
        let culled = input.shadow_view_proj(&config).project_point3(vertex);
        assert!(culled.abs_diff_eq(looked_up, 1e-4));

        // The sun in the sky is where the uniform says.
        let angle = input.environment.angle;
        let sky = made[Slot::Sun as usize];
        let straight = sun_direction(angle, 0.0);
        let shown = Mat4::from_cols_array_2d(&sky.model_view).transform_vector3(straight) * 100.0;
        assert!(shown.abs_diff_eq(Vec4::from(world.sun_pos).truncate(), 1e-2));
    }
}
