use crate::aabb::Aabb;
use crate::collision::CollisionWorld;
use crate::math::floor_double;

/// Fraction of the interaction ray length by which an inside-block hit moves forward.
/// Oracle `door_inside` moves z=0.90 to z=0.8955 at survival reach 4.5, while
/// `door_inside_creative` moves it to z=0.895 at creative reach 5.
const INSIDE_HIT_FRACTION: f64 = 0.001;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Down,
    Up,
    North,
    South,
    West,
    East,
}

impl Direction {
    pub fn id(self) -> i32 {
        match self {
            Self::Down => 0,
            Self::Up => 1,
            Self::North => 2,
            Self::South => 3,
            Self::West => 4,
            Self::East => 5,
        }
    }

    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(Self::Down),
            1 => Some(Self::Up),
            2 => Some(Self::North),
            3 => Some(Self::South),
            4 => Some(Self::West),
            5 => Some(Self::East),
            _ => None,
        }
    }

    pub fn offset(self) -> (i32, i32, i32) {
        match self {
            Self::Down => (0, -1, 0),
            Self::Up => (0, 1, 0),
            Self::North => (0, 0, -1),
            Self::South => (0, 0, 1),
            Self::West => (-1, 0, 0),
            Self::East => (1, 0, 0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlockHit {
    pub pos: [i32; 3],
    pub face: Direction,
    pub hit: [f64; 3],
    pub inside: bool,
}

impl BlockHit {
    pub fn cursor(&self) -> [f32; 3] {
        [
            (self.hit[0] - f64::from(self.pos[0])) as f32,
            (self.hit[1] - f64::from(self.pos[1])) as f32,
            (self.hit[2] - f64::from(self.pos[2])) as f32,
        ]
    }
}

fn intersect_aabb(origin: [f64; 3], direction: [f64; 3], b: &Aabb) -> Option<(f64, Direction)> {
    let mins = [b.min_x, b.min_y, b.min_z];
    let maxs = [b.max_x, b.max_y, b.max_z];
    let mut t_enter = f64::NEG_INFINITY;
    let mut t_exit = f64::INFINITY;
    let mut enter_axis = 0usize;
    for axis in 0..3 {
        let d = direction[axis];
        if d == 0.0 {
            if origin[axis] < mins[axis] || origin[axis] > maxs[axis] {
                return None;
            }
            continue;
        }
        let mut near = (mins[axis] - origin[axis]) / d;
        let mut far = (maxs[axis] - origin[axis]) / d;
        if near > far {
            std::mem::swap(&mut near, &mut far);
        }
        if near > t_enter {
            t_enter = near;
            enter_axis = axis;
        }
        t_exit = t_exit.min(far);
        if t_enter > t_exit {
            return None;
        }
    }
    let face = match (enter_axis, direction[enter_axis] > 0.0) {
        (0, true) => Direction::West,
        (0, false) => Direction::East,
        (1, true) => Direction::Down,
        (1, false) => Direction::Up,
        (2, true) => Direction::North,
        (2, false) => Direction::South,
        _ => return None,
    };
    Some((t_enter.max(0.0), face))
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    t: f64,
    pos: [i32; 3],
    face: Direction,
    hit: [f64; 3],
    inside: bool,
}

#[derive(Clone, Copy)]
struct Ray {
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
}

/// Where the crosshair ray meets a box, as the game works it out: the ray runs from the eye to a
/// point `range` blocks along the view, and the hit is the eye plus the share of that segment up
/// to the face plane. A coordinate on the face plane is therefore not always exactly the plane
/// (a west face at x = -2 gave a cursor of -4.4e-16 in `matrix_stairs_a`).
fn pick_hit(ray: &Ray, b: &Aabb, face: Direction) -> [f64; 3] {
    let to = [
        ray.origin[0] + ray.direction[0] * ray.max_distance,
        ray.origin[1] + ray.direction[1] * ray.max_distance,
        ray.origin[2] + ray.direction[2] * ray.max_distance,
    ];
    let delta = [
        to[0] - ray.origin[0],
        to[1] - ray.origin[1],
        to[2] - ray.origin[2],
    ];
    let (axis, plane) = match face {
        Direction::West => (0, b.min_x),
        Direction::East => (0, b.max_x),
        Direction::Down => (1, b.min_y),
        Direction::Up => (1, b.max_y),
        Direction::North => (2, b.min_z),
        Direction::South => (2, b.max_z),
    };
    let share = (plane - ray.origin[axis]) / delta[axis];
    [
        ray.origin[0] + share * delta[0],
        ray.origin[1] + share * delta[1],
        ray.origin[2] + share * delta[2],
    ]
}

fn probe(
    world: &impl CollisionWorld,
    ray: Ray,
    pos: [i32; 3],
    pick: bool,
    boxes: &mut Vec<Aabb>,
    best: &mut Option<Candidate>,
) {
    boxes.clear();
    if pick {
        world.pick_boxes(pos[0], pos[1], pos[2], boxes);
    } else {
        world.block_boxes(pos[0], pos[1], pos[2], boxes);
    }
    for b in boxes.iter() {
        let Some((t, face)) = intersect_aabb(ray.origin, ray.direction, b) else {
            continue;
        };
        if t > ray.max_distance {
            continue;
        }
        let inside = ray.origin[0] >= b.min_x
            && ray.origin[0] <= b.max_x
            && ray.origin[1] >= b.min_y
            && ray.origin[1] <= b.max_y
            && ray.origin[2] >= b.min_z
            && ray.origin[2] <= b.max_z;
        if best.is_none_or(|hit| t < hit.t) {
            let hit = if pick {
                pick_hit(&ray, b, face)
            } else {
                let mut hit = [
                    ray.origin[0] + ray.direction[0] * t,
                    ray.origin[1] + ray.direction[1] * t,
                    ray.origin[2] + ray.direction[2] * t,
                ];
                // `buttons_faces` pins wall-plane cursor coordinates to exact zero; a diagonal
                // multiply/divide round-trip can otherwise leave them one ulp nonzero.
                match face {
                    Direction::West => hit[0] = b.min_x,
                    Direction::East => hit[0] = b.max_x,
                    Direction::Down => hit[1] = b.min_y,
                    Direction::Up => hit[1] = b.max_y,
                    Direction::North => hit[2] = b.min_z,
                    Direction::South => hit[2] = b.max_z,
                }
                hit
            };
            *best = Some(Candidate {
                t,
                pos,
                face,
                hit,
                inside,
            });
        }
    }
}

pub fn raycast_block(
    world: &impl CollisionWorld,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
) -> Option<BlockHit> {
    raycast_block_in(world, origin, direction, max_distance, &mut Vec::new())
}

/// The crosshair raycast, which uses interaction outlines rather than collision boxes.
/// Rails, buttons and levers have those outlines without being projectile collisions.
pub fn raycast_pick_block(
    world: &impl CollisionWorld,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
) -> Option<BlockHit> {
    raycast_pick_block_in(world, origin, direction, max_distance, &mut Vec::new())
}

/// [`raycast_block`] with a caller-owned scratch list for the block boxes, for
/// callers that trace every tick (projectiles).
pub fn raycast_block_in(
    world: &impl CollisionWorld,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
    boxes: &mut Vec<Aabb>,
) -> Option<BlockHit> {
    raycast_block_in_mode(world, origin, direction, max_distance, false, boxes)
}

/// [`raycast_pick_block`] with a caller-owned scratch list for the outline boxes.
pub fn raycast_pick_block_in(
    world: &impl CollisionWorld,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
    boxes: &mut Vec<Aabb>,
) -> Option<BlockHit> {
    raycast_block_in_mode(world, origin, direction, max_distance, true, boxes)
}

fn raycast_block_in_mode(
    world: &impl CollisionWorld,
    origin: [f64; 3],
    direction: [f64; 3],
    max_distance: f64,
    pick: bool,
    boxes: &mut Vec<Aabb>,
) -> Option<BlockHit> {
    // A NaN or infinite input would keep the walk below from ever ending.
    if direction.iter().all(|&d| d == 0.0)
        || max_distance <= 0.0
        || !max_distance.is_finite()
        || !origin.iter().chain(&direction).all(|v| v.is_finite())
    {
        return None;
    }
    let start = [
        floor_double(origin[0]),
        floor_double(origin[1]),
        floor_double(origin[2]),
    ];
    let ray = Ray {
        origin,
        direction,
        max_distance,
    };
    let mut best: Option<Candidate> = None;
    probe(world, ray, start, pick, boxes, &mut best);

    let mut step = [0i32; 3];
    let mut t_max = [f64::INFINITY; 3];
    let mut t_delta = [f64::INFINITY; 3];
    for axis in 0..3 {
        let d = direction[axis];
        if d > 0.0 {
            step[axis] = 1;
            t_max[axis] = (f64::from(start[axis]) + 1.0 - origin[axis]) / d;
        } else if d < 0.0 {
            step[axis] = -1;
            t_max[axis] = (f64::from(start[axis]) - origin[axis]) / d;
        }
        t_delta[axis] = 1.0 / d.abs();
    }

    let mut block = start;
    loop {
        let axis = if t_max[0] <= t_max[1] && t_max[0] <= t_max[2] {
            0
        } else if t_max[1] <= t_max[2] {
            1
        } else {
            2
        };
        if t_max[axis] > max_distance {
            break;
        }
        block[axis] += step[axis];
        t_max[axis] += t_delta[axis];
        probe(world, ray, block, pick, boxes, &mut best);
    }

    best.map(|c| {
        // `door_inside_diag` moves the hit by the same reach fraction along x and z;
        // `door_outside_samecell` hits the door face exactly and sends inside=false.
        let t = if c.inside {
            c.t + max_distance * INSIDE_HIT_FRACTION
        } else {
            c.t
        };
        let hit = if c.inside {
            [
                origin[0] + direction[0] * t,
                origin[1] + direction[1] * t,
                origin[2] + direction[2] * t,
            ]
        } else {
            c.hit
        };
        BlockHit {
            pos: c.pos,
            face: c.face,
            hit,
            inside: c.inside,
        }
    })
}

#[cfg(test)]
mod tests {
    use rustc_hash::FxHashMap;

    use super::*;
    use crate::collision::{BlockKind, BlockPhysics, push_block_boxes};
    use crate::outline;

    #[derive(Default)]
    struct Shapes {
        blocks: FxHashMap<(i32, i32, i32), BlockPhysics>,
    }

    impl Shapes {
        fn solid(&mut self, x: i32, y: i32, z: i32) {
            self.blocks.insert((x, y, z), BlockPhysics::SOLID);
        }

        fn floor(&mut self, top: i32, radius: i32) {
            for x in -radius..=radius {
                for z in -radius..=radius {
                    self.solid(x, top - 1, z);
                }
            }
        }

        fn set(&mut self, x: i32, y: i32, z: i32, physics: BlockPhysics) {
            self.blocks.insert((x, y, z), physics);
        }
    }

    impl CollisionWorld for Shapes {
        fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
            self.blocks
                .get(&(x, y, z))
                .copied()
                .unwrap_or(BlockPhysics::AIR)
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    fn hit_pos(hit: &BlockHit) -> (i32, i32, i32) {
        (hit.pos[0], hit.pos[1], hit.pos[2])
    }

    #[test]
    fn non_finite_rays_end_without_a_hit() {
        let shapes = Shapes::default();
        let mut boxes = Vec::new();
        for (origin, direction) in [
            ([f64::NAN, 64.0, 0.5], [0.3, 0.4, 0.5]),
            ([0.5, 64.0, 0.5], [f64::INFINITY, 0.1, 0.1]),
        ] {
            assert!(raycast_block_in(&shapes, origin, direction, 1.0, &mut boxes).is_none());
        }
    }

    #[test]
    fn straight_down_hits_the_floor_top_face() {
        let mut shapes = Shapes::default();
        shapes.floor(64, 8);
        let hit = raycast_block(&shapes, [0.5, 65.62, 0.5], [0.0, -1.0, 0.0], 4.5).unwrap();
        assert_eq!(hit_pos(&hit), (0, 63, 0));
        assert_eq!(hit.face, Direction::Up);
        assert_eq!(hit.hit, [0.5, 64.0, 0.5]);
        assert!(!hit.inside);
        assert_eq!(hit.cursor(), [0.5, 1.0, 0.5]);
    }

    #[test]
    fn horizontal_ray_hits_the_side_face() {
        let mut shapes = Shapes::default();
        shapes.solid(5, 64, 0);
        let hit = raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 4.5).unwrap();
        assert_eq!(hit_pos(&hit), (5, 64, 0));
        assert_eq!(hit.face, Direction::West);
        assert_eq!(hit.hit, [5.0, 64.5, 0.5]);
        assert_eq!(hit.cursor(), [0.0, 0.5, 0.5]);
    }

    #[test]
    fn negative_directions_hit_the_opposite_faces() {
        let mut shapes = Shapes::default();
        shapes.solid(0, 64, -5);
        let north = raycast_block(&shapes, [0.5, 64.5, 0.5], [0.0, 0.0, -1.0], 4.5).unwrap();
        assert_eq!(north.face, Direction::South);
        assert_eq!(hit_pos(&north), (0, 64, -5));
        shapes.solid(0, 70, 0);
        let up = raycast_block(&shapes, [0.5, 64.5, 0.5], [0.0, 1.0, 0.0], 8.0).unwrap();
        assert_eq!(up.face, Direction::Down);
        assert_eq!(hit_pos(&up), (0, 70, 0));
        assert_eq!(up.cursor(), [0.5, 0.0, 0.5]);
    }

    #[test]
    fn diagonal_ray_hits_the_first_face_it_crosses() {
        let mut shapes = Shapes::default();
        shapes.solid(4, 64, 0);
        let len = f64::sqrt(5.0);
        let hit =
            raycast_block(&shapes, [0.5, 66.0, 0.5], [2.0 / len, -1.0 / len, 0.0], 8.0).unwrap();
        assert_eq!(hit_pos(&hit), (4, 64, 0));
        assert_eq!(hit.face, Direction::West);
        assert_eq!(hit.hit[0], 4.0);
        assert!((hit.hit[1] - 64.25).abs() < 1e-9);
        assert_eq!(hit.hit[2], 0.5);
    }

    #[test]
    fn the_nearest_hit_wins_along_the_ray() {
        let mut shapes = Shapes::default();
        shapes.solid(2, 64, 0);
        shapes.solid(4, 64, 0);
        let hit = raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 8.0).unwrap();
        assert_eq!(hit_pos(&hit), (2, 64, 0));
    }

    #[test]
    fn a_half_slab_hits_at_half_height_and_is_missed_above_it() {
        let mut shapes = Shapes::default();
        shapes.set(
            0,
            64,
            0,
            BlockPhysics {
                kind: BlockKind::SlabBottom,
                ..BlockPhysics::SOLID
            },
        );
        let hit = raycast_block(&shapes, [0.5, 66.0, 0.5], [0.0, -1.0, 0.0], 8.0).unwrap();
        assert_eq!(hit_pos(&hit), (0, 64, 0));
        assert_eq!(hit.face, Direction::Up);
        assert_eq!(hit.hit, [0.5, 64.5, 0.5]);
        assert_eq!(hit.cursor(), [0.5, 0.5, 0.5]);
        let above = raycast_block(&shapes, [0.5, 64.75, 0.5], [1.0, 0.0, 0.0], 8.0);
        assert!(above.is_none());
    }

    struct OutlineOnly;

    impl CollisionWorld for OutlineOnly {
        fn block_physics(&self, _x: i32, _y: i32, _z: i32) -> BlockPhysics {
            BlockPhysics::AIR
        }

        fn block_boxes(&self, _x: i32, _y: i32, _z: i32, _out: &mut Vec<Aabb>) {}

        fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            if (x, y, z) == (2, 64, 0) {
                out.push(Aabb::new(2.0, 64.0, 0.0, 3.0, 64.125, 1.0));
            }
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    #[test]
    fn interaction_outlines_do_not_become_collision_hits() {
        let origin = [0.5, 64.05, 0.5];
        let direction = [1.0, 0.0, 0.0];
        assert!(raycast_block(&OutlineOnly, origin, direction, 4.5).is_none());
        let hit = raycast_pick_block(&OutlineOnly, origin, direction, 4.5).unwrap();
        assert_eq!(hit_pos(&hit), (2, 64, 0));
    }

    struct ResinDown;

    impl CollisionWorld for ResinDown {
        fn block_physics(&self, _x: i32, _y: i32, _z: i32) -> BlockPhysics {
            BlockPhysics::AIR
        }

        fn block_boxes(&self, _x: i32, _y: i32, _z: i32, _out: &mut Vec<Aabb>) {}

        fn pick_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            if (x, y, z) == (0, 4, 1) {
                let down = outline::find("resin_clump", |key| {
                    Some(if key == "down" { "true" } else { "false" })
                });
                if let Some(shape) = down {
                    outline::push(shape, [0.0; 3], [x, y, z], out);
                }
            }
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    #[test]
    fn resin_clump_has_a_thin_pick_outline_without_collision() {
        let direction = [0.0, 0.0, 1.0];
        // `resin_scan_e4062` hits at eye y=4.062 and `resin_scan_e4063` misses at 4.063.
        let hit = raycast_pick_block(&ResinDown, [0.5, 4.062, 0.5], direction, 4.5).unwrap();
        assert_eq!(hit_pos(&hit), (0, 4, 1));
        assert_eq!(hit.face, Direction::North);
        assert!(raycast_pick_block(&ResinDown, [0.5, 4.063, 0.5], direction, 4.5).is_none());
        assert!(raycast_block(&ResinDown, [0.5, 4.062, 0.5], direction, 4.5).is_none());
    }

    #[test]
    fn passable_blocks_are_skipped() {
        let mut shapes = Shapes::default();
        shapes.set(
            2,
            64,
            0,
            BlockPhysics {
                kind: BlockKind::Passable,
                ..BlockPhysics::AIR
            },
        );
        shapes.solid(3, 64, 0);
        let hit = raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 8.0).unwrap();
        assert_eq!(hit_pos(&hit), (3, 64, 0));
    }

    #[test]
    fn the_reach_limit_is_respected() {
        let mut shapes = Shapes::default();
        shapes.solid(5, 64, 0);
        assert!(raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 4.5).is_some());
        assert!(raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 4.4).is_none());
        shapes.solid(9, 64, 0);
        assert!(raycast_block(&shapes, [0.5, 64.5, 0.5], [1.0, 0.0, 0.0], 4.5).is_some());
    }

    #[test]
    fn empty_world_and_zero_direction_miss() {
        let shapes = Shapes::default();
        assert!(raycast_block(&shapes, [0.0, 0.0, 0.0], [0.0, -1.0, 0.0], 4.5).is_none());
        assert!(raycast_block(&shapes, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 4.5).is_none());
    }

    #[test]
    fn starting_inside_a_block_reports_inside() {
        let mut shapes = Shapes::default();
        shapes.solid(0, 64, 0);
        let hit = raycast_block(&shapes, [0.5, 64.5, 0.5], [0.0, -1.0, 0.0], 4.5).unwrap();
        assert_eq!(hit_pos(&hit), (0, 64, 0));
        assert!(hit.inside);
        assert_eq!(hit.hit, [0.5, 64.4955, 0.5]);
        assert_eq!(hit.face, Direction::Up);
    }
}
