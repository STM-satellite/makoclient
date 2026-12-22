//! The shadow map of a GLSL pack: where the light looks from, and the textures it draws to.

use std::f32::consts::TAU;

use glam::{DVec3, Mat4, Vec3};
use mako_shaderpack::CompiledPack;
use mako_shaderpack::layout::{PackProperties, SHADOWCOLOR_COUNT, ShadowConfig};

pub(crate) const SHADOW_COLORS: usize = SHADOWCOLOR_COUNT as usize;
pub(crate) const SHADOW_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// From the camera to the eye of the light, in blocks.
const EYE_DISTANCE: f32 = 100.0;
const NEAR: f32 = 0.05;
const FAR: f32 = 256.0;

/// What casts shadows. Everything does unless the pack says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShadowParts {
    pub terrain: bool,
    pub translucent: bool,
    pub entities: bool,
    pub block_entities: bool,
}

impl ShadowParts {
    pub fn new(properties: &PackProperties) -> Self {
        Self {
            terrain: properties.shadow_terrain.unwrap_or(true),
            translucent: properties.shadow_translucent.unwrap_or(true),
            entities: properties.shadow_entities.unwrap_or(true),
            block_entities: properties.shadow_block_entities.unwrap_or(true),
        }
    }
}

/// What a pack wants of its shadow map, within what the device can do.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShadowSetup {
    pub config: ShadowConfig,
    pub parts: ShadowParts,
}

impl ShadowSetup {
    /// `None` if the pack has no use for a shadow map. `max_size` is the largest texture of the device.
    pub fn new(pack: &CompiledPack, max_size: u32) -> Option<Self> {
        if !pack.uses_shadows() {
            return None;
        }
        let mut config = pack.shadow.clone();
        let wanted = config.resolution;
        config.resolution = wanted.clamp(1, max_size.max(1));
        if config.resolution < wanted {
            log::warn!(
                "shader pack {}: a shadow map of {wanted} is too large, using {}",
                pack.name,
                config.resolution
            );
        }
        Some(Self {
            config,
            parts: ShadowParts::new(&pack.properties.pack),
        })
    }

    /// How far from the camera casters are drawn, in blocks. `None` is no limit.
    pub fn reach(&self) -> Option<f32> {
        let mul = self.config.distance_render_mul;
        (mul >= 0.0).then_some(self.config.distance * mul)
    }

    /// Along the light, as far as the shadow of an entity may be seen. `None` if entities cast none.
    pub fn entity_sweep(&self, angle: f32) -> Option<Vec3> {
        let light = light_direction(angle, self.config.sun_path_rotation);
        let length = self.config.distance.clamp(0.0, FAR);
        self.parts.entities.then_some(-light * length)
    }
}

/// Turns the path of the sun, moon and stars. `sun_path_rotation` is in degrees.
pub(crate) fn path_tilt(sun_path_rotation: f32) -> Mat4 {
    Mat4::from_rotation_x(-sun_path_rotation.to_radians())
}

/// Unit vector to the sun. `angle` is the celestial angle: 0 is noon, 0.5 midnight.
pub(crate) fn sun_direction(angle: f32, sun_path_rotation: f32) -> Vec3 {
    let (sin, cos) = (TAU * angle).sin_cos();
    path_tilt(sun_path_rotation).transform_vector3(Vec3::new(-sin, cos, 0.0))
}

/// Unit vector to what casts shadows: the sun by day and the moon, which is opposite, by night.
pub(crate) fn light_direction(angle: f32, sun_path_rotation: f32) -> Vec3 {
    let sun = sun_direction(angle, sun_path_rotation);
    if (angle + 0.25).rem_euclid(1.0) < 0.5 {
        sun
    } else {
        -sun
    }
}

/// The matrices of the light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShadowCamera {
    /// From positions relative to the camera position to the light's view space (light looks along -z).
    pub model_view: Mat4,
    pub model_view_inv: Mat4,
    /// Depth from 0 to 1, y up.
    pub projection: Mat4,
    pub projection_inv: Mat4,
}

impl ShadowCamera {
    /// `camera` is the world position that all others are relative to.
    pub fn new(config: &ShadowConfig, angle: f32, camera: DVec3) -> Self {
        let light = light_direction(angle, config.sun_path_rotation);
        // The axis of the light's path is never parallel to the light, unlike the world's up.
        let up = path_tilt(config.sun_path_rotation).transform_vector3(Vec3::Z);
        let look = Mat4::look_to_rh(light * EYE_DISTANCE, -light, up);
        let model_view = look * Mat4::from_translation(snap(camera, config.interval_size));
        let projection = match config.fov {
            Some(degrees) => Mat4::perspective_rh(degrees.to_radians(), 1.0, NEAR, FAR),
            None => {
                // Beyond these the matrix has no inverse in 32 bits.
                let half = config.distance.clamp(0.01, 1.0e6);
                Mat4::orthographic_rh(-half, half, -half, half, NEAR, FAR)
            }
        };
        Self {
            model_view,
            model_view_inv: model_view.inverse(),
            projection,
            projection_inv: projection.inverse(),
        }
    }
}

/// Where the camera is in its cell of `interval` blocks, from the middle of the cell. Moving the world by this
/// ties the shadow map to the cell, so shadow edges do not crawl while the camera moves.
fn snap(camera: DVec3, interval: f32) -> Vec3 {
    if interval <= 0.0 {
        return Vec3::ZERO;
    }
    let interval = DVec3::splat(f64::from(interval));
    (camera.rem_euclid(interval) - interval * 0.5).as_vec3()
}

/// How one `shadowcolor` is stored.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ShadowColor {
    pub format: wgpu::TextureFormat,
    /// Without it, the pack's format has no alpha, which then has to read as 1.
    pub alpha: bool,
    /// Has a second copy, because `shadowcomp` programs write it.
    pub doubled: bool,
}

/// How to clear one `shadowcolor`.
struct Clear {
    value: wgpu::Color,
    /// Without it, only a new texture is cleared.
    always: bool,
    doubled: bool,
}

/// The textures of the shadow map.
pub(crate) struct ShadowMap {
    pub resolution: u32,
    /// `shadowtex0`
    pub depth: wgpu::TextureView,
    /// `shadowtex1`: without what is translucent.
    pub opaque: wgpu::TextureView,
    /// Both views are of the same texture unless it is doubled.
    pub colors: [Option<[wgpu::TextureView; 2]>; SHADOW_COLORS],
    clears: [Option<Clear>; SHADOW_COLORS],
}

impl ShadowMap {
    pub fn new(
        device: &wgpu::Device,
        config: &ShadowConfig,
        colors: [Option<ShadowColor>; SHADOW_COLORS],
    ) -> Self {
        use wgpu::TextureUsages as Usage;
        let size = extent(config.resolution);
        let make = |label: &str, format: wgpu::TextureFormat, usage: Usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: usage | Usage::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let drawn = Usage::RENDER_ATTACHMENT | Usage::COPY_SRC;
        let views = colors.map(|color| {
            color.map(|color| {
                let make = |label: &str| make(label, color.format, drawn | Usage::COPY_DST);
                let main = make("shadowcolor main");
                let alt = if color.doubled {
                    make("shadowcolor alt")
                } else {
                    main.clone()
                };
                [main, alt]
            })
        });
        let clears = std::array::from_fn(|n| {
            colors[n].map(|color| Clear {
                value: clear_value(config.color_clear_color[n], color.alpha),
                always: config.color_clear[n],
                doubled: color.doubled,
            })
        });
        Self {
            resolution: config.resolution,
            depth: make("shadowtex0", SHADOW_DEPTH_FORMAT, drawn),
            opaque: make("shadowtex1", SHADOW_DEPTH_FORMAT, Usage::COPY_DST),
            colors: views,
            clears,
        }
    }

    /// Gets the textures ready for a new frame. `fresh` is for when nothing was drawn to them yet: it also
    /// clears the colors that the pack wants to keep.
    pub fn clear(&self, encoder: &mut wgpu::CommandEncoder, fresh: bool) {
        for copy in 0..2 {
            let attachments: [_; SHADOW_COLORS] = std::array::from_fn(|n| {
                let (Some(views), Some(clear)) = (&self.colors[n], &self.clears[n]) else {
                    return None;
                };
                let wanted = (clear.always || fresh) && (copy == 0 || clear.doubled);
                wanted.then(|| wgpu::RenderPassColorAttachment {
                    view: &views[copy],
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear.value),
                        store: wgpu::StoreOp::Store,
                    },
                })
            });
            let with_depth = copy == 0;
            if !with_depth && attachments.iter().all(Option::is_none) {
                continue;
            }
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow map clear"),
                color_attachments: &attachments,
                depth_stencil_attachment: with_depth.then_some(
                    wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    },
                ),
                ..Default::default()
            });
        }
    }

    /// Copies `shadowtex0` to `shadowtex1`. Runs after the opaque casters and before the translucent ones.
    pub fn keep_opaque(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.copy_texture_to_texture(
            self.depth.texture().as_image_copy(),
            self.opaque.texture().as_image_copy(),
            extent(self.resolution),
        );
    }
}

fn extent(resolution: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: resolution,
        height: resolution,
        depth_or_array_layers: 1,
    }
}

/// White unless the pack has a color of its own.
fn clear_value(color: Option<[f32; 4]>, alpha: bool) -> wgpu::Color {
    let [r, g, b, a] = color.unwrap_or([1.0; 4]).map(f64::from);
    wgpu::Color {
        r,
        g,
        b,
        a: if alpha { a } else { 1.0 },
    }
}

/// Reads 1 where the reference is not behind the shadow map. With hardware filtering for either `shadowtex`,
/// it blends the results of the four closest texels.
pub(crate) fn compare_sampler(device: &wgpu::Device, config: &ShadowConfig) -> wgpu::Sampler {
    let filter = if config.hardware_filtering.contains(&true) {
        wgpu::FilterMode::Linear
    } else {
        wgpu::FilterMode::Nearest
    };
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("shadow compare"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: filter,
        min_filter: filter,
        compare: Some(wgpu::CompareFunction::LessEqual),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAMERA: DVec3 = DVec3::new(12.3, 70.6, -45.1);

    fn config() -> ShadowConfig {
        ShadowConfig {
            sun_path_rotation: -40.0,
            ..ShadowConfig::default()
        }
    }

    /// Where a point relative to the camera is on the map, and its depth.
    fn project(shadow: &ShadowCamera, point: Vec3) -> Vec3 {
        let view = shadow.model_view.transform_point3(point);
        shadow.projection.project_point3(view)
    }

    /// Celestial angles all around the day.
    fn angles() -> impl Iterator<Item = f32> {
        (0..48).map(|n| n as f32 / 48.0)
    }

    #[test]
    fn the_light_is_above_at_noon_and_at_midnight() {
        assert!(sun_direction(0.0, 0.0).abs_diff_eq(Vec3::Y, 1e-6));
        assert!(sun_direction(0.5, 0.0).abs_diff_eq(Vec3::NEG_Y, 1e-6));
        assert!(sun_direction(0.25, 0.0).abs_diff_eq(Vec3::NEG_X, 1e-6));
        for angle in [0.0, 0.5, 1.0] {
            assert!(light_direction(angle, 0.0).abs_diff_eq(Vec3::Y, 1e-6));
            assert!(light_direction(angle, -40.0).y > 0.7);
        }
        // The path rotates about x by minus the angle: positive ones lean to the north.
        assert!(sun_direction(0.0, 30.0).z < -0.49);
    }

    #[test]
    fn the_light_never_comes_from_below() {
        for angle in angles() {
            assert!(light_direction(angle, 25.0).y > -1e-5, "{angle}");
        }
    }

    #[test]
    fn the_axis_of_the_path_is_perpendicular_to_the_light() {
        for tilt in [-90.0, -40.0, 0.0, 25.0, 90.0] {
            let up = path_tilt(tilt).transform_vector3(Vec3::Z);
            for angle in angles() {
                let light = light_direction(angle, tilt);
                assert!(light.dot(up).abs() < 1e-5, "{angle} {tilt}");
                assert!((light.length() - 1.0).abs() < 1e-5, "{angle} {tilt}");
            }
        }
    }

    #[test]
    fn what_is_closer_to_the_light_has_less_depth() {
        for fov in [None, Some(90.0)] {
            let config = ShadowConfig { fov, ..config() };
            for angle in angles() {
                let shadow = ShadowCamera::new(&config, angle, CAMERA);
                let light = light_direction(angle, config.sun_path_rotation);
                let near = project(&shadow, light * 20.0).z;
                let far = project(&shadow, light * -20.0).z;
                assert!(0.0 < near && near < far && far < 1.0, "{near} {far}");
            }
        }
    }

    #[test]
    fn the_camera_is_near_the_middle_of_the_map() {
        for angle in angles() {
            let shadow = ShadowCamera::new(&config(), angle, CAMERA);
            let at = project(&shadow, Vec3::ZERO);
            assert!(at.x.abs() < 0.02 && at.y.abs() < 0.02, "{at}");
        }
    }

    #[test]
    fn the_orthographic_box_ends_at_the_distance() {
        let config = ShadowConfig {
            interval_size: 0.0,
            distance: 80.0,
            ..config()
        };
        let shadow = ShadowCamera::new(&config, 0.1, CAMERA);
        let right = shadow.model_view_inv.transform_vector3(Vec3::X);
        let up = shadow.model_view_inv.transform_vector3(Vec3::Y);
        for side in [-1.0, 1.0] {
            let x = project(&shadow, right * 80.0 * side);
            let y = project(&shadow, up * 80.0 * side);
            assert!((x.x - side).abs() < 1e-4 && x.y.abs() < 1e-4, "{x}");
            assert!((y.y - side).abs() < 1e-4 && y.x.abs() < 1e-4, "{y}");
        }
    }

    #[test]
    fn a_place_in_the_world_stays_put_while_the_camera_moves_in_a_cell() {
        // `y` and `z` are in the cells from 64 and from -8.
        for x in [0.0, 1_000_000.0, -30_000_000.0] {
            let cameras = [
                DVec3::new(x + 0.3, 64.2, -7.9),
                DVec3::new(x + 1.7, 65.9, -6.1),
            ];
            let point = DVec3::new(x + 10.5, 70.0, -20.25);
            let [a, b] = cameras.map(|camera| {
                let shadow = ShadowCamera::new(&config(), 0.1, camera);
                let relative = (point - camera).as_vec3();
                shadow.model_view.transform_point3(relative)
            });
            assert!(a.abs_diff_eq(b, 1e-3), "{x}: {a} {b}");
        }
    }

    #[test]
    fn without_an_interval_the_view_does_not_depend_on_the_place() {
        let config = ShadowConfig {
            interval_size: 0.0,
            ..config()
        };
        let here = ShadowCamera::new(&config, 0.1, CAMERA);
        let there = ShadowCamera::new(&config, 0.1, CAMERA + DVec3::splat(0.7));
        assert_eq!(here, there);
        let middle = here.model_view.transform_point3(Vec3::ZERO);
        assert!(middle.abs_diff_eq(Vec3::NEG_Z * EYE_DISTANCE, 1e-3));
    }

    #[test]
    fn the_matrices_have_inverses() {
        for fov in [None, Some(60.0)] {
            let config = ShadowConfig { fov, ..config() };
            for angle in angles() {
                let shadow = ShadowCamera::new(&config, angle, CAMERA * 100_000.0);
                for (matrix, inverse) in [
                    (shadow.model_view, shadow.model_view_inv),
                    (shadow.projection, shadow.projection_inv),
                ] {
                    assert!(matrix.is_finite() && inverse.is_finite(), "{angle}");
                    let same = matrix * inverse;
                    assert!(same.abs_diff_eq(Mat4::IDENTITY, 1e-3), "{same}");
                }
            }
        }
    }

    #[test]
    fn everything_casts_shadows_unless_the_pack_says_no() {
        let mut properties = PackProperties::default();
        let mut expected = ShadowParts {
            terrain: true,
            translucent: true,
            entities: true,
            block_entities: true,
        };
        assert_eq!(ShadowParts::new(&properties), expected);
        properties.shadow_terrain = Some(true);
        properties.shadow_translucent = Some(false);
        properties.shadow_entities = Some(false);
        expected.translucent = false;
        expected.entities = false;
        assert_eq!(ShadowParts::new(&properties), expected);
    }

    #[test]
    fn a_negative_multiplier_is_no_limit() {
        let reach = |distance_render_mul| {
            let setup = ShadowSetup {
                config: ShadowConfig {
                    distance: 120.0,
                    distance_render_mul,
                    ..ShadowConfig::default()
                },
                parts: ShadowParts::new(&PackProperties::default()),
            };
            setup.reach()
        };
        assert_eq!(reach(-1.0), None);
        assert_eq!(reach(0.5), Some(60.0));
        assert_eq!(reach(0.0), Some(0.0));
    }

    #[test]
    fn entities_cast_their_shadows_away_from_the_light() {
        let mut setup = ShadowSetup {
            config: ShadowConfig {
                sun_path_rotation: 0.0,
                distance: 80.0,
                ..ShadowConfig::default()
            },
            parts: ShadowParts::new(&PackProperties::default()),
        };
        let noon = setup.entity_sweep(0.0).unwrap_or_default();
        assert!(noon.abs_diff_eq(Vec3::NEG_Y * 80.0, 1e-3), "{noon}");
        setup.parts.entities = false;
        assert_eq!(setup.entity_sweep(0.0), None);
    }

    #[test]
    fn colors_are_cleared_to_white_and_without_alpha_to_opaque() {
        assert_eq!(clear_value(None, true), wgpu::Color::WHITE);
        let color = Some([0.5, 0.0, 0.25, 0.0]);
        let mut expected = wgpu::Color {
            r: 0.5,
            g: 0.0,
            b: 0.25,
            a: 0.0,
        };
        assert_eq!(clear_value(color, true), expected);
        expected.a = 1.0;
        assert_eq!(clear_value(color, false), expected);
    }
}
