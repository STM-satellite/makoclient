use glam::Vec3;
use mako_physics::Player;
use mako_render::Camera;
use mako_world::entities::FLAG_SNEAKING;
use mako_world::{Entities, Entity, EntityKind, FixedPos};

use crate::animation::{Animator, Sample};
use crate::net::EntityEvent;

pub const THIRD_PERSON_DISTANCE: f32 = 4.0;
pub const FIRST_PERSON_OFFSET: f32 = 0.1;
const CLIP_OFFSET: f32 = 0.1;
const SELF_ID: i32 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Perspective {
    #[default]
    First,
    Back,
    Front,
}

impl Perspective {
    pub fn next(self) -> Self {
        match self {
            Self::First => Self::Back,
            Self::Back => Self::Front,
            Self::Front => Self::First,
        }
    }

    pub fn is_third(self) -> bool {
        self != Self::First
    }
}

pub fn clipped_distance(
    eye: Vec3,
    direction: Vec3,
    trace: &mut impl FnMut(Vec3, Vec3) -> Option<Vec3>,
) -> f32 {
    let mut distance = THIRD_PERSON_DISTANCE;
    for corner in 0..8u32 {
        let offset = Vec3::new(
            ((corner & 1) as f32 * 2.0 - 1.0) * CLIP_OFFSET,
            ((corner >> 1 & 1) as f32 * 2.0 - 1.0) * CLIP_OFFSET,
            ((corner >> 2 & 1) as f32 * 2.0 - 1.0) * CLIP_OFFSET,
        );
        let start = eye + offset;
        let end = start + direction * THIRD_PERSON_DISTANCE;
        if let Some(hit) = trace(start, end) {
            distance = distance.min((hit - eye).length());
        }
    }
    distance
}

pub fn render_camera(
    first: &Camera,
    perspective: Perspective,
    mut trace: impl FnMut(Vec3, Vec3) -> Option<Vec3>,
) -> Camera {
    let look = first.forward();
    match perspective {
        Perspective::First => first.shifted(-look * FIRST_PERSON_OFFSET),
        Perspective::Back => {
            let distance = clipped_distance(first.position, -look, &mut trace);
            first.shifted(-look * distance)
        }
        Perspective::Front => {
            let distance = clipped_distance(first.position, look, &mut trace);
            Camera {
                yaw: first.yaw + std::f32::consts::PI,
                pitch: -first.pitch,
                ..first.shifted(look * distance)
            }
        }
    }
}

fn angle_byte(degrees: f32) -> i8 {
    ((degrees * 256.0 / 360.0).floor() as i64 & 0xff) as u8 as i8
}

#[derive(Debug, Default)]
pub struct SelfModel {
    entities: Entities,
    animator: Animator,
}

impl SelfModel {
    pub fn clear(&mut self) {
        self.entities.clear();
        self.animator.clear();
    }

    pub fn update(&mut self, dt: f32, player: &Player) {
        let pos = FixedPos {
            x: (player.x * 32.0).round() as i32,
            y: (player.y * 32.0).round() as i32,
            z: (player.z * 32.0).round() as i32,
        };
        let (yaw, pitch) = (angle_byte(player.yaw), angle_byte(player.pitch));
        if self.entities.get(SELF_ID).is_none() {
            let entity = Entity::new(EntityKind::Player { uuid: 0 }, pos, yaw, pitch);
            self.entities.spawn(SELF_ID, entity);
        } else {
            self.entities
                .teleport(SELF_ID, pos, yaw, pitch, player.on_ground);
        }
        self.entities
            .head_look(SELF_ID, angle_byte(player.head_yaw));
        self.entities
            .set_flags(SELF_ID, if player.sneaking { FLAG_SNEAKING } else { 0 });
        self.animator.track(&self.entities);
        self.animator.advance(dt, &self.entities);
    }

    pub fn swing(&mut self) {
        self.animator.event(SELF_ID, EntityEvent::Swing);
    }

    pub fn sample(&self) -> Option<Sample> {
        self.sample_at(self.animator.partial())
    }

    pub fn sample_at(&self, t: f32) -> Option<Sample> {
        self.animator.get(SELF_ID).map(|motion| motion.sample(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_physics::{Aabb, trace_any_block_point};
    use mako_world::{BlockState, Column, ColumnPos, World};

    fn flat_world() -> World {
        let mut world = World::new();
        for x in -1..=1 {
            for z in -1..=1 {
                world.insert_column(ColumnPos { x, z }, Column::empty());
            }
        }
        world
    }

    fn world_trace<'a>(
        world: &'a World,
        scratch: &'a mut Vec<Aabb>,
    ) -> impl FnMut(Vec3, Vec3) -> Option<Vec3> + 'a {
        move |from, to| {
            trace_any_block_point(
                world,
                from.as_dvec3().to_array(),
                to.as_dvec3().to_array(),
                scratch,
            )
            .map(|hit| glam::DVec3::from_array(hit).as_vec3())
        }
    }

    fn back_distance(world: &World, eye: Vec3, yaw: f32, pitch: f32) -> f32 {
        let mut scratch = Vec::new();
        let first = Camera::new(eye, yaw, pitch);
        let view = render_camera(&first, Perspective::Back, world_trace(world, &mut scratch));
        view.position.distance(eye)
    }

    fn fill(world: &mut World, from: [i32; 3], to: [i32; 3], id: u16, meta: u8) {
        for x in from[0]..=to[0] {
            for y in from[1]..=to[1] {
                for z in from[2]..=to[2] {
                    world.set_block(x, y, z, BlockState::new(id, meta));
                }
            }
        }
    }

    fn camera() -> Camera {
        Camera::new(Vec3::new(0.5, 70.0, 0.5), 0.0, 0.0)
    }

    #[test]
    fn f5_cycles_through_three_views() {
        let mut view = Perspective::First;
        let mut seen = Vec::new();
        for _ in 0..4 {
            view = view.next();
            seen.push(view);
        }
        assert_eq!(
            seen,
            [
                Perspective::Back,
                Perspective::Front,
                Perspective::First,
                Perspective::Back
            ]
        );
        assert!(!Perspective::First.is_third() && Perspective::Front.is_third());
    }

    #[test]
    fn first_person_steps_back_by_the_vanilla_offset() {
        let first = camera();
        let view = render_camera(&first, Perspective::First, |_, _| Some(Vec3::ZERO));
        assert!(
            ((first.eye() - view.eye()) - (first.forward() * FIRST_PERSON_OFFSET).as_dvec3())
                .length()
                < 1e-6
        );
        assert_eq!(
            (view.yaw, view.pitch, view.fov_y),
            (first.yaw, first.pitch, first.fov_y)
        );
    }

    #[test]
    fn back_view_sits_four_blocks_behind_the_eye_in_open_air() {
        let first = camera();
        let back = render_camera(&first, Perspective::Back, |_, _| None);
        assert!((back.position.distance(first.position) - THIRD_PERSON_DISTANCE).abs() < 1e-4);
        assert!(back.forward().dot(first.forward()) > 0.999);
        assert!(back.position.z > first.position.z);
    }

    #[test]
    fn front_view_looks_back_at_the_player() {
        let mut first = camera();
        first.pitch = 0.3;
        let front = render_camera(&first, Perspective::Front, |_, _| None);
        assert!((front.position.distance(first.position) - THIRD_PERSON_DISTANCE).abs() < 1e-4);
        let to_player = (first.position - front.position).normalize();
        assert!(front.forward().dot(to_player) > 0.999);
    }

    #[test]
    fn solid_walls_pull_the_camera_in() {
        let mut world = flat_world();
        fill(&mut world, [-1, 60, 3], [1, 80, 3], 1, 0);
        let gap = back_distance(&world, Vec3::new(0.5, 70.0, 0.5), 0.0, 0.0);
        assert!((gap - 2.5).abs() < 0.2, "{gap}");
    }

    #[test]
    fn water_and_lava_do_not_block_the_camera() {
        let mut world = flat_world();
        for id in [8u16, 9, 10, 11] {
            fill(&mut world, [-1, 60, 0], [1, 80, 6], id, 0);
            let gap = back_distance(&world, Vec3::new(0.5, 70.0, 0.5), 0.0, 0.0);
            assert!((gap - THIRD_PERSON_DISTANCE).abs() < 1e-4, "{id} {gap}");
        }
    }

    fn gaps_all_round(world: &World, eye: Vec3) -> Vec<f32> {
        (0..16)
            .map(|turn| back_distance(world, eye, (turn as f32 * 22.5).to_radians(), 0.0))
            .collect()
    }

    #[test]
    fn plants_below_the_eye_do_not_trap_the_camera() {
        let eye = Vec3::new(0.5, 70.95, 0.5);
        for (id, meta) in [(31u16, 1u8), (38, 0), (37, 0), (50, 5)] {
            let mut world = flat_world();
            fill(&mut world, [0, 70, 0], [0, 70, 0], id, meta);
            for gap in gaps_all_round(&world, eye) {
                assert!(gap > 3.9, "block {id} meta {meta}: {gap}");
            }
        }
    }

    #[test]
    fn flat_blocks_below_the_eye_do_not_trap_the_camera() {
        let eye = Vec3::new(0.5, 70.75, 0.5);
        for (id, meta) in [(78u16, 0u8), (171, 0), (44, 0), (72, 0)] {
            let mut world = flat_world();
            fill(&mut world, [0, 70, 0], [0, 70, 0], id, meta);
            for gap in gaps_all_round(&world, eye) {
                assert!(gap > 3.9, "block {id} meta {meta}: {gap}");
            }
        }
    }

    #[test]
    fn a_top_slab_above_the_eye_does_not_trap_the_camera() {
        let mut world = flat_world();
        fill(&mut world, [0, 70, 0], [0, 70, 0], 44, 8);
        for gap in gaps_all_round(&world, Vec3::new(0.5, 70.25, 0.5)) {
            assert!(gap > 3.9, "{gap}");
        }
    }

    #[test]
    fn plates_on_the_cell_edge_only_stop_rays_that_reach_them() {
        let eye = Vec3::new(0.5, 70.5, 0.5);
        for (id, metas) in [(65u16, 2u8..=5), (68, 2..=5), (64, 4..=7)] {
            for meta in metas {
                let mut world = flat_world();
                fill(&mut world, [0, 70, 0], [0, 70, 0], id, meta);
                let gaps = gaps_all_round(&world, eye);
                assert!(
                    gaps.iter().all(|&gap| gap > 0.3),
                    "block {id} meta {meta}: {gaps:?}"
                );
                assert!(
                    gaps.iter().filter(|&&gap| gap > 3.9).count() >= 8,
                    "block {id} meta {meta}: {gaps:?}"
                );
            }
        }
    }

    #[test]
    fn climbing_a_ladder_keeps_the_camera_distance_steady() {
        let mut world = flat_world();
        fill(&mut world, [0, 60, 0], [0, 80, 0], 65, 3);
        fill(&mut world, [-8, 60, -1], [8, 80, -1], 1, 0);
        for turn in 0..16 {
            let yaw = (turn as f32 * 22.5).to_radians();
            let mut last: Option<f32> = None;
            for step in 0..60 {
                let eye = Vec3::new(0.5, 62.0 + step as f32 * 0.1176, 0.5);
                let gap = back_distance(&world, eye, yaw, 0.1);
                assert!(gap > 0.3, "yaw {turn} step {step}: {gap}");
                if let Some(previous) = last {
                    assert!(
                        (gap - previous).abs() < 0.3,
                        "yaw {turn} step {step}: {previous} {gap}"
                    );
                }
                last = Some(gap);
            }
        }
    }

    #[test]
    fn turning_round_inside_a_ladder_changes_the_distance_smoothly() {
        let mut world = flat_world();
        fill(&mut world, [0, 70, 0], [0, 70, 0], 65, 3);
        fill(&mut world, [-8, 60, -1], [8, 80, -1], 1, 0);
        fill(&mut world, [-8, 60, 2], [8, 80, 2], 1, 0);
        let eye = Vec3::new(0.5, 70.5, 0.5);
        let mut last = back_distance(&world, eye, 0.0, 0.0);
        for quarter in 1..=1440 {
            let degree = quarter as f32 * 0.25;
            let gap = back_distance(&world, eye, degree.to_radians(), 0.0);
            assert!(gap > 0.3, "{degree}: {gap}");
            assert!((gap - last).abs() < 0.35, "{degree}: {last} {gap}");
            last = gap;
        }
    }

    #[test]
    fn own_model_walks_when_the_player_moves() {
        let mut model = SelfModel::default();
        assert!(model.sample().is_none());
        let mut player = Player::new(0.0, 64.0, 0.0, 0.0, 0.0);
        model.update(0.0, &player);
        for _ in 0..30 {
            player.x += 0.2;
            model.update(0.05, &player);
        }
        let sample = model.sample().unwrap();
        assert!(sample.limb_amount > 0.2);
        model.swing();
        model.update(0.05, &player);
        model.update(0.05, &player);
        assert!(model.sample().unwrap().swing > 0.0);
        model.clear();
        assert!(model.sample().is_none());
    }

    #[test]
    fn angles_wrap_into_bytes() {
        assert_eq!(angle_byte(0.0), 0);
        assert_eq!(angle_byte(90.0), 64);
        assert_eq!(angle_byte(-90.0), -64);
        assert_eq!(angle_byte(360.0 + 90.0), 64);
    }
}
