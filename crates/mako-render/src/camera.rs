use glam::{DVec3, IVec3, Mat4, Vec3};

const MAX_PITCH: f32 = std::f32::consts::FRAC_PI_2 - 0.01;
const MOUSE_SENSITIVITY: f32 = 0.0025;
const NEAR: f32 = 0.05;
const DEFAULT_FAR: f32 = 1000.0;
const WORLD_DEPTH_SPAN: f32 = 320.0;
const FAR_MARGIN: f32 = 1.2;
const PRECISE_TOLERANCE: f64 = 0.25;

pub fn world_far(render_chunks: Option<u32>) -> f32 {
    let Some(chunks) = render_chunks else {
        return DEFAULT_FAR;
    };
    let side = (chunks as f32 + 1.0) * 16.0 * std::f32::consts::SQRT_2;
    let reach = side.hypot(WORLD_DEPTH_SPAN);
    DEFAULT_FAR.max(reach * FAR_MARGIN)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MoveInput {
    pub forward: f32,
    pub right: f32,
    pub up: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    pub position: Vec3,
    pub precise: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
}

impl Camera {
    pub fn new(position: Vec3, yaw: f32, pitch: f32) -> Self {
        Self {
            position,
            precise: position.as_dvec3(),
            yaw,
            pitch: pitch.clamp(-MAX_PITCH, MAX_PITCH),
            fov_y: 70.0_f32.to_radians(),
        }
    }

    pub fn forward(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        let (sin_pitch, cos_pitch) = self.pitch.sin_cos();
        Vec3::new(-sin_yaw * cos_pitch, sin_pitch, -cos_yaw * cos_pitch)
    }

    fn flat_forward(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        Vec3::new(-sin_yaw, 0.0, -cos_yaw)
    }

    fn flat_right(&self) -> Vec3 {
        let (sin_yaw, cos_yaw) = self.yaw.sin_cos();
        Vec3::new(cos_yaw, 0.0, -sin_yaw)
    }

    pub fn rotate(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * MOUSE_SENSITIVITY;
        self.pitch = (self.pitch - dy * MOUSE_SENSITIVITY).clamp(-MAX_PITCH, MAX_PITCH);
    }

    pub fn translate(&mut self, input: MoveInput, dt: f32, speed: f32) {
        let mut flat = self.flat_forward() * input.forward + self.flat_right() * input.right;
        if flat.length_squared() > 1.0 {
            flat = flat.normalize();
        }
        self.shift((flat + Vec3::Y * input.up.clamp(-1.0, 1.0)) * speed * dt);
    }

    pub fn set_eye(&mut self, eye: DVec3) {
        self.precise = eye;
        self.position = eye.as_vec3();
    }

    pub fn shift(&mut self, delta: Vec3) {
        self.set_eye(self.eye() + delta.as_dvec3());
    }

    pub fn shifted(&self, delta: Vec3) -> Self {
        let mut moved = *self;
        moved.shift(delta);
        moved
    }

    pub fn eye(&self) -> DVec3 {
        if (self.precise - self.position.as_dvec3())
            .abs()
            .max_element()
            <= PRECISE_TOLERANCE
        {
            self.precise
        } else {
            self.position.as_dvec3()
        }
    }

    pub fn render_origin(&self) -> IVec3 {
        self.eye().floor().as_ivec3()
    }

    pub fn eye_offset(&self) -> Vec3 {
        (self.eye() - self.render_origin().as_dvec3()).as_vec3()
    }

    pub fn relative_view_proj_reaching(&self, aspect: f32, eye: Mat4, far: f32) -> Mat4 {
        let proj = Mat4::perspective_rh(self.fov_y, aspect.max(0.01), NEAR, far);
        proj * eye * self.orientation() * Mat4::from_translation(-self.eye_offset())
    }

    /// The two halves of `relative_view_proj_reaching`.
    pub fn relative_view_and_proj(&self, aspect: f32, eye: Mat4, far: f32) -> (Mat4, Mat4) {
        (
            eye * self.orientation() * Mat4::from_translation(-self.eye_offset()),
            Mat4::perspective_rh(self.fov_y, aspect.max(0.01), NEAR, far),
        )
    }

    /// The camera-relative view-projection with the default far plane, the
    /// one entity culling uses. Same view as `view_proj_with`, but it maps
    /// positions relative to `render_origin` and keeps its precision there.
    pub fn relative_view_proj_with(&self, aspect: f32, eye: Mat4) -> Mat4 {
        self.relative_view_proj_reaching(aspect, eye, DEFAULT_FAR)
    }

    /// The entity cull frustum: `relative_view_proj_with` and its origin.
    pub fn origin_frustum(&self, aspect: f32, eye: Mat4) -> crate::OriginFrustum {
        crate::OriginFrustum::new(
            &self.relative_view_proj_with(aspect, eye),
            self.render_origin(),
        )
    }

    fn orientation(&self) -> Mat4 {
        Mat4::from_rotation_x(-self.pitch) * Mat4::from_rotation_y(-self.yaw)
    }

    pub fn sky_view_proj(&self, aspect: f32, near: f32, far: f32) -> Mat4 {
        self.sky_view_proj_with(aspect, near, far, Mat4::IDENTITY)
    }

    pub fn sky_view_proj_with(&self, aspect: f32, near: f32, far: f32, eye: Mat4) -> Mat4 {
        Mat4::perspective_rh(self.fov_y, aspect.max(0.01), near, far) * eye * self.orientation()
    }

    pub fn relative_view_proj(&self, eye: Mat4, projection: Mat4) -> Mat4 {
        projection * eye * self.orientation()
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.view_proj_with(aspect, Mat4::IDENTITY)
    }

    pub fn view_proj_with(&self, aspect: f32, eye: Mat4) -> Mat4 {
        self.view_proj_reaching(aspect, eye, DEFAULT_FAR)
    }

    pub fn view_proj_reaching(&self, aspect: f32, eye: Mat4, far: f32) -> Mat4 {
        let proj = Mat4::perspective_rh(self.fov_y, aspect.max(0.01), NEAR, far);
        proj * eye * self.orientation() * Mat4::from_translation(-self.position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-5
    }

    #[test]
    fn default_yaw_looks_north() {
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        assert!(close(camera.forward(), Vec3::NEG_Z));
    }

    #[test]
    fn mouse_right_turns_right() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        camera.rotate(100.0, 0.0);
        assert!(camera.forward().x > 0.0);
    }

    #[test]
    fn pitch_is_clamped() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        camera.rotate(0.0, -1.0e6);
        assert!(camera.pitch <= MAX_PITCH);
        camera.rotate(0.0, 1.0e6);
        assert!(camera.pitch >= -MAX_PITCH);
    }

    #[test]
    fn forward_moves_along_the_ground_plane() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.5);
        camera.translate(
            MoveInput {
                forward: 1.0,
                ..Default::default()
            },
            1.0,
            2.0,
        );
        assert!(close(camera.position, Vec3::new(0.0, 0.0, -2.0)));
    }

    #[test]
    fn diagonal_movement_is_not_faster() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        camera.translate(
            MoveInput {
                forward: 1.0,
                right: 1.0,
                up: 0.0,
            },
            1.0,
            3.0,
        );
        assert!((camera.position.length() - 3.0).abs() < 1e-5);
    }

    #[test]
    fn vertical_movement_ignores_pitch() {
        let mut camera = Camera::new(Vec3::ZERO, 1.0, 0.7);
        camera.translate(
            MoveInput {
                up: -1.0,
                ..Default::default()
            },
            0.5,
            2.0,
        );
        assert!(close(camera.position, Vec3::new(0.0, -1.0, 0.0)));
    }

    #[test]
    fn point_ahead_projects_inside_clip_volume() {
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let clip = camera.view_proj(16.0 / 9.0) * Vec3::new(0.0, 0.0, -5.0).extend(1.0);
        let ndc = clip.truncate() / clip.w;
        assert!(ndc.x.abs() < 1e-5 && ndc.y.abs() < 1e-5);
        assert!((0.0..1.0).contains(&ndc.z));
    }

    fn ndc(camera: &Camera, point: Vec3) -> Vec3 {
        let clip = camera.view_proj(1.0) * point.extend(1.0);
        clip.truncate() / clip.w
    }

    #[test]
    fn view_matches_look_direction_at_normal_angles() {
        let camera = Camera::new(Vec3::new(3.0, 70.0, -2.0), 1.0, 0.5);
        let expected = Mat4::perspective_rh(camera.fov_y, 1.0, 0.05, 1000.0)
            * Mat4::look_to_rh(camera.position, camera.forward(), Vec3::Y);
        let actual = camera.view_proj(1.0);
        for (a, b) in actual.to_cols_array().iter().zip(expected.to_cols_array()) {
            assert!((a - b).abs() < 1e-4, "{actual} != {expected}");
        }
    }

    #[test]
    fn looking_straight_down_does_not_flip() {
        for yaw in [0.0, 1.3, -2.4] {
            let mut camera = Camera::new(Vec3::ZERO, yaw, 0.0);
            let ahead = Vec3::new(-yaw.sin(), -5.0, -yaw.cos());
            for pitch in [-1.5, -1.57, -std::f32::consts::FRAC_PI_2] {
                camera.pitch = pitch;
                let below = ndc(&camera, Vec3::new(0.0, -5.0, 0.0));
                assert!(below.is_finite());
                let point = ndc(&camera, ahead);
                assert!(point.is_finite() && point.y > 0.0, "pitch {pitch}: {point}");
                assert!(point.x.abs() < 1e-3, "pitch {pitch}: {point}");
            }
        }
    }

    #[test]
    fn the_picture_turns_with_the_yaw_at_the_steepest_looks() {
        for yaw in [0.0_f32, 1.3, -2.4] {
            for pitch in [-89.999_f32, 89.999] {
                let mut camera = Camera::new(Vec3::ZERO, yaw, 0.0);
                camera.pitch = pitch.to_radians();
                let flat = Vec3::new(-yaw.sin(), 0.0, -yaw.cos());
                let right = camera.forward().cross(Vec3::Y).normalize();
                let along = Vec3::Y * 5.0 * pitch.signum();
                assert!((right - flat.cross(Vec3::Y)).length() < 1e-3, "{right}");
                let side = ndc(&camera, along + right);
                assert!(side.x > 0.1 && side.y.abs() < 1e-3, "{yaw} {pitch}: {side}");
                // Looking up, what is ahead on the ground is at the bottom of the picture.
                let ahead = ndc(&camera, along + flat);
                assert!(
                    ahead.y * -pitch.signum() > 0.1 && ahead.x.abs() < 1e-3,
                    "{yaw} {pitch}: {ahead}"
                );
            }
        }
    }

    fn far_camera() -> Camera {
        let mut camera = Camera::new(Vec3::ZERO, 0.7, -0.3);
        camera.set_eye(DVec3::new(433357.383, 92.0, 433495.542));
        camera
    }

    #[test]
    fn far_eye_keeps_its_fraction_relative_to_the_render_origin() {
        let camera = far_camera();
        assert_eq!(camera.render_origin(), IVec3::new(433357, 92, 433495));
        let offset = camera.eye_offset();
        assert!((offset - Vec3::new(0.383, 0.0, 0.542)).abs().max_element() < 1e-5);
        let section = IVec3::new(433344, 80, 433488) - camera.render_origin();
        assert_eq!(section, IVec3::new(-13, -12, -7));
    }

    #[test]
    fn far_projection_matches_the_same_view_near_the_origin() {
        let far = far_camera();
        let near = {
            let mut near = far;
            near.set_eye(DVec3::new(0.383, 92.0, 0.542));
            near
        };
        for point in [
            Vec3::new(-13.0, -12.0, -7.0),
            Vec3::new(2.0625, -1.5, -3.25),
            Vec3::new(0.5, 0.0, -1.0),
        ] {
            let relative =
                far.relative_view_proj_reaching(1.0, Mat4::IDENTITY, 1000.0) * point.extend(1.0);
            let expected = near.view_proj(1.0) * (point + Vec3::new(0.0, 92.0, 0.0)).extend(1.0);
            let (a, b) = (
                relative.truncate() / relative.w,
                expected.truncate() / expected.w,
            );
            assert!((a - b).abs().max_element() < 1e-4, "{point}: {a} != {b}");
        }
    }

    #[test]
    fn view_and_projection_halves_multiply_to_the_whole() {
        let camera = far_camera();
        let bob = Mat4::from_rotation_z(0.1);
        let (view, proj) = camera.relative_view_and_proj(1.5, bob, 1000.0);
        let whole = camera.relative_view_proj_reaching(1.5, bob, 1000.0);
        assert!((proj * view).abs_diff_eq(whole, 1e-5));
    }

    #[test]
    fn far_projection_moves_smoothly_with_the_camera() {
        let mut camera = far_camera();
        let point = Vec3::new(-13.0, -12.0, -7.0);
        let project = |camera: &Camera| {
            assert_eq!(camera.render_origin(), IVec3::new(433357, 92, 433495));
            let clip =
                camera.relative_view_proj_reaching(1.0, Mat4::IDENTITY, 1000.0) * point.extend(1.0);
            clip.truncate() / clip.w
        };
        let before = project(&camera);
        camera.shift(Vec3::new(1e-3, 0.0, 0.0));
        let after = project(&camera);
        let moved = (after - before).abs().max_element();
        assert!(moved > 0.0 && moved < 1e-3, "{moved}");
    }

    #[test]
    fn a_position_set_without_the_precise_eye_is_still_used() {
        let mut camera = far_camera();
        camera.position = Vec3::new(10.0, 70.0, 10.0);
        assert_eq!(camera.render_origin(), IVec3::new(10, 70, 10));
    }

    #[test]
    fn default_render_distances_keep_the_old_far_plane() {
        for chunks in [None, Some(2), Some(12), Some(32)] {
            assert_eq!(world_far(chunks), DEFAULT_FAR);
        }
    }

    #[test]
    fn the_farthest_section_stays_in_front_of_the_sky_at_every_render_distance() {
        const SKY_DEPTH: f32 = 0.9999995;
        let eye = Vec3::new(8.0, 300.0, 8.0);
        for chunks in 2..=128u32 {
            let far = world_far(Some(chunks));
            let side = (chunks as f32 + 1.0) * 16.0;
            for corner in [
                Vec3::new(side, -300.0, side),
                Vec3::new(-side, -300.0, -side),
            ] {
                let target = eye + corner;
                let offset = corner.normalize();
                let camera = Camera::new(eye, (-offset.x).atan2(-offset.z), offset.y.asin());
                let clip = camera.view_proj_reaching(1.0, Mat4::IDENTITY, far) * target.extend(1.0);
                let depth = clip.z / clip.w;
                assert!(depth > 0.0 && depth < SKY_DEPTH, "{chunks} chunks: {depth}");
            }
        }
    }

    #[test]
    fn point_behind_is_clipped() {
        let camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        let clip = camera.view_proj(1.0) * Vec3::new(0.0, 0.0, 5.0).extend(1.0);
        assert!(clip.w < 0.0);
    }
}
