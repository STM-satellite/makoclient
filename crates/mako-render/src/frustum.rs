use glam::{DVec3, IVec3, Mat4, Vec3, Vec4};

#[derive(Debug, Clone, Copy)]
pub struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    pub fn from_view_proj(m: &Mat4) -> Self {
        let r0 = m.row(0);
        let r1 = m.row(1);
        let r2 = m.row(2);
        let r3 = m.row(3);
        Self {
            planes: [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2],
        }
    }

    pub fn planes(&self) -> [[f32; 4]; 6] {
        self.planes.map(|p| p.to_array())
    }

    pub fn forward(&self) -> Vec3 {
        (self.planes[0] + self.planes[1])
            .truncate()
            .normalize_or_zero()
    }

    pub fn intersects_aabb(&self, min: Vec3, max: Vec3) -> bool {
        self.planes.iter().all(|p| {
            let n = p.truncate();
            let far = Vec3::new(
                if n.x >= 0.0 { max.x } else { min.x },
                if n.y >= 0.0 { max.y } else { min.y },
                if n.z >= 0.0 { max.z } else { min.z },
            );
            n.dot(far) + p.w >= 0.0
        })
    }

    /// Tests all that a box passes on its way along `sweep`.
    pub fn intersects_swept(&self, min: Vec3, max: Vec3, sweep: Vec3) -> bool {
        self.planes.iter().all(|p| {
            let n = p.truncate();
            let far = Vec3::select(n.cmpge(Vec3::ZERO), max, min);
            n.dot(far) + n.dot(sweep).max(0.0) + p.w >= 0.0
        })
    }
}

/// A frustum from a camera-relative view-projection
/// (`Camera::relative_view_proj_*`) and the render origin it is relative to.
///
/// World positions are moved to the origin in f64 before the test, so culling
/// keeps the same precision at 900,000 or 29,999,000 blocks as at 0,0. The
/// absolute f32 view-projection loses whole blocks there and culled boxes that
/// were in plain view.
#[derive(Debug, Clone, Copy)]
pub struct OriginFrustum {
    frustum: Frustum,
    origin: IVec3,
}

impl OriginFrustum {
    /// `relative_view_proj` must map positions relative to `origin`.
    pub fn new(relative_view_proj: &Mat4, origin: IVec3) -> Self {
        Self {
            frustum: Frustum::from_view_proj(relative_view_proj),
            origin,
        }
    }

    pub fn origin(&self) -> IVec3 {
        self.origin
    }

    /// The frustum in origin-relative coordinates.
    pub fn relative(&self) -> &Frustum {
        &self.frustum
    }

    /// `at` relative to the origin, subtracted in f64.
    pub fn rel(&self, at: DVec3) -> Vec3 {
        (at - self.origin.as_dvec3()).as_vec3()
    }

    /// Tests the box from `at + min` to `at + max`; `at` is a world position.
    pub fn intersects_around(&self, at: DVec3, min: Vec3, max: Vec3) -> bool {
        let at = self.rel(at);
        self.frustum.intersects_aabb(at + min, at + max)
    }

    /// As `intersects_around`, for all that the box passes on its way along `sweep`.
    pub fn intersects_swept(&self, at: DVec3, min: Vec3, max: Vec3, sweep: Vec3) -> bool {
        let at = self.rel(at);
        self.frustum.intersects_swept(at + min, at + max, sweep)
    }

    /// Tests a box already given relative to the origin.
    pub fn intersects_relative(&self, min: Vec3, max: Vec3) -> bool {
        self.frustum.intersects_aabb(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Camera;

    fn frustum() -> Frustum {
        Frustum::from_view_proj(&Camera::new(Vec3::ZERO, 0.0, 0.0).view_proj(16.0 / 9.0))
    }

    fn cube(c: Vec3) -> (Vec3, Vec3) {
        (c - Vec3::splat(0.5), c + Vec3::splat(0.5))
    }

    #[test]
    fn box_ahead_is_visible() {
        let (a, b) = cube(Vec3::new(0.0, 0.0, -10.0));
        assert!(frustum().intersects_aabb(a, b));
    }

    #[test]
    fn wide_fov_keeps_the_screen_edges_and_stays_valid() {
        let aspect = 16.0 / 9.0;
        for degrees in [110.0_f32, 150.0, 170.0] {
            let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
            camera.fov_y = degrees.to_radians();
            let proj = camera.view_proj(aspect);
            assert!(proj.to_cols_array().iter().all(|v| v.is_finite()));
            let frustum = Frustum::from_view_proj(&proj);
            let half_h = (camera.fov_y * 0.5).tan();
            let half_w = half_h * aspect;
            for depth in [4.0_f32, 20.0, 100.0] {
                // Just inside each screen edge at this depth.
                for (x, y) in [
                    (0.97, 0.0),
                    (-0.97, 0.0),
                    (0.0, 0.97),
                    (0.0, -0.97),
                    (0.97, 0.97),
                ] {
                    let c = Vec3::new(x * half_w * depth, y * half_h * depth, -depth);
                    let (a, b) = cube(c);
                    assert!(frustum.intersects_aabb(a, b), "{degrees} {x} {y} {depth}");
                }
                // Well outside is still culled.
                let c = Vec3::new(2.0 * half_w * depth + 5.0, 0.0, -depth);
                let (a, b) = cube(c);
                assert!(!frustum.intersects_aabb(a, b), "{degrees} {depth}");
            }
        }
    }

    #[test]
    fn box_behind_is_culled() {
        let (a, b) = cube(Vec3::new(0.0, 0.0, 10.0));
        assert!(!frustum().intersects_aabb(a, b));
    }

    #[test]
    fn box_far_to_the_side_is_culled() {
        let (a, b) = cube(Vec3::new(100.0, 0.0, -10.0));
        assert!(!frustum().intersects_aabb(a, b));
        let (a, b) = cube(Vec3::new(0.0, -100.0, -10.0));
        assert!(!frustum().intersects_aabb(a, b));
    }

    #[test]
    fn box_beyond_far_plane_is_culled() {
        let (a, b) = cube(Vec3::new(0.0, 0.0, -2000.0));
        assert!(!frustum().intersects_aabb(a, b));
    }

    #[test]
    fn forward_follows_the_camera() {
        let camera = Camera::new(Vec3::ZERO, 1.0, 0.3);
        let forward = Frustum::from_view_proj(&camera.view_proj(16.0 / 9.0)).forward();
        assert!(forward.dot(camera.forward()) > 0.999);
    }

    #[test]
    fn box_around_camera_is_visible() {
        assert!(frustum().intersects_aabb(Vec3::splat(-8.0), Vec3::splat(8.0)));
    }

    const ASPECT: f32 = 16.0 / 9.0;
    const PLAYER_MIN: Vec3 = Vec3::new(-0.3, 0.0, -0.3);
    const PLAYER_MAX: Vec3 = Vec3::new(0.3, 1.8, 0.3);

    fn camera_at(eye: DVec3, yaw: f32, pitch: f32) -> Camera {
        let mut camera = Camera::new(eye.as_vec3(), yaw, pitch);
        camera.set_eye(eye);
        camera
    }

    /// Yaw every 15 degrees, pitch from -85 to 85 and both ends of the game camera.
    fn look_grid() -> impl Iterator<Item = (f32, f32)> {
        // The last two are the game camera's steepest looks.
        (0..24).flat_map(|yaw| {
            (-5..=5)
                .map(|pitch| pitch as f32 * 17.0)
                .chain([-89.999, 89.999])
                .map(move |pitch: f32| ((yaw as f32 * 15.0).to_radians(), pitch.to_radians()))
        })
    }

    /// Feet of a player whose body centre is `distance` blocks along the
    /// camera's view (negative: behind it).
    fn player_along(camera: &Camera, distance: f64) -> DVec3 {
        camera.eye() + camera.forward().as_dvec3() * distance - DVec3::Y * 0.9
    }

    fn player_seen(frustum: &OriginFrustum, feet: DVec3) -> bool {
        frustum.intersects_around(feet, PLAYER_MIN, PLAYER_MAX)
    }

    #[test]
    fn a_player_in_front_passes_the_cull_far_from_the_origin() {
        for base in [900_000.0, 29_999_000.0] {
            let eye = DVec3::new(base + 0.37, 70.62, base + 0.71);
            for (yaw, pitch) in look_grid() {
                let camera = camera_at(eye, yaw, pitch);
                let frustum = camera.origin_frustum(ASPECT, Mat4::IDENTITY);
                assert!(
                    player_seen(&frustum, player_along(&camera, 3.0)),
                    "{base}: yaw {yaw} pitch {pitch}"
                );
                assert!(
                    !player_seen(&frustum, player_along(&camera, -3.0)),
                    "{base}: behind, yaw {yaw} pitch {pitch}"
                );
            }
        }
    }

    #[test]
    fn the_absolute_frustum_loses_players_at_the_world_edge() {
        let eye = DVec3::new(29_999_000.37, 70.62, 29_999_000.71);
        let missed = look_grid()
            .filter(|&(yaw, pitch)| {
                let camera = camera_at(eye, yaw, pitch);
                let absolute = Frustum::from_view_proj(&camera.view_proj(ASPECT));
                let feet = player_along(&camera, 3.0).as_vec3();
                !absolute.intersects_aabb(feet + PLAYER_MIN, feet + PLAYER_MAX)
            })
            .count();
        assert!(missed > 0);
    }

    #[test]
    fn origin_frustum_matches_the_absolute_one_near_zero() {
        let mut checked = 0;
        for (yaw, pitch) in look_grid() {
            let camera = camera_at(DVec3::new(0.37, 70.62, -0.71), yaw, pitch);
            let absolute = Frustum::from_view_proj(&camera.view_proj(ASPECT));
            let relative = camera.origin_frustum(ASPECT, Mat4::IDENTITY);
            for x in -6..=6 {
                for y in -6..=6 {
                    for z in -6..=6 {
                        let at = DVec3::new(
                            f64::from(x) * 7.3 + 0.13,
                            70.0 + f64::from(y) * 7.3 + 0.29,
                            f64::from(z) * 7.3 - 0.41,
                        );
                        let world = at.as_vec3();
                        assert_eq!(
                            absolute.intersects_aabb(world + PLAYER_MIN, world + PLAYER_MAX),
                            relative.intersects_around(at, PLAYER_MIN, PLAYER_MAX),
                            "yaw {yaw} pitch {pitch} at {at}"
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 0);
    }
}
