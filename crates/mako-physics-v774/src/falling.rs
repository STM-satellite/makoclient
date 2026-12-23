//! Primed TNT and falling blocks between two server updates.
//!
//! The server sends a falling block's place only now and then, so the client lets it fall on its
//! own: gravity, the move against the blocks, then the drag. The numbers are the Minecraft Wiki's
//! ("Entity", motion table: 0.04 blocks/tick² and drag 0.98 for both) and were checked on the
//! real 1.21.11 client (`1.21.11-shots-tnt-falling`: `f02_falling`, `t03_fuse_runs` and
//! `t05_landing`; difftest `falling_1211`), as was what is left of the motion on the ground.

use crate::aabb::Aabb;
use crate::collision::{CollisionWorld, collide_with};

const GRAVITY: f64 = 0.04;
const DRAG: f64 = 0.98;
/// What a tick on the ground leaves of the sideways motion, on top of the drag: a TNT sliding on
/// concrete keeps 0.686 of its speed each tick (`t05_landing`), which is 0.98 times this.
const GROUND_DRAG: f64 = 0.7;
/// Both boxes are this wide and high (Minecraft Wiki, "TNT" and "Falling Block").
pub const SIZE: f32 = 0.98;

/// What the server last said about the block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FallingState {
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub no_gravity: bool,
}

impl FallingState {
    fn is_finite(&self) -> bool {
        self.position
            .iter()
            .chain(&self.velocity)
            .all(|v| v.is_finite())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Falling {
    pos: [f64; 3],
    prev: [f64; 3],
    velocity: [f64; 3],
    no_gravity: bool,
    seen: FallingState,
}

impl Falling {
    pub fn new(server: FallingState) -> Self {
        Self {
            pos: server.position,
            prev: server.position,
            velocity: server.velocity,
            no_gravity: server.no_gravity,
            seen: server,
        }
    }

    pub fn position(&self) -> [f64; 3] {
        self.pos
    }

    /// Takes in what the server says now; only changes since the last call act. The real client
    /// puts the block where the server says at once (`f02_falling`, tick 27).
    pub fn sync(&mut self, server: FallingState) {
        if !server.is_finite() {
            return;
        }
        let seen = std::mem::replace(&mut self.seen, server);
        if server.velocity != seen.velocity {
            self.velocity = server.velocity;
        }
        if server.position != seen.position {
            self.pos = server.position;
        }
        self.no_gravity = server.no_gravity;
    }

    /// One client tick.
    pub fn tick(&mut self, world: &impl CollisionWorld, scratch: &mut Vec<Aabb>) {
        self.prev = self.pos;
        if !self.no_gravity {
            self.velocity[1] -= GRAVITY;
        }
        // A speed no server means is not worth a search through that many blocks.
        let step = self.velocity.map(|v| v.clamp(-10.0, 10.0));
        if step == [0.0; 3] {
            return;
        }
        let [x, y, z] = self.pos;
        let bounds = Aabb::from_feet(x, y, z, SIZE, SIZE);
        let moved = collide_with(&bounds, step, world, scratch);
        let mut grounded = false;
        for axis in 0..3 {
            self.pos[axis] += moved[axis];
            if moved[axis] != step[axis] {
                grounded |= axis == 1 && step[1] < 0.0;
                self.velocity[axis] = 0.0;
            }
            self.velocity[axis] *= DRAG;
        }
        if grounded {
            self.velocity[0] *= GROUND_DRAG;
            self.velocity[2] *= GROUND_DRAG;
        }
    }

    /// Where the block is `t` (0 to 1) of the way from the last tick to the next.
    pub fn sample(&self, t: f32) -> [f64; 3] {
        let t = f64::from(t);
        [0, 1, 2].map(|i| self.prev[i] + (self.pos[i] - self.prev[i]) * t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collision::{BlockPhysics, push_block_boxes};

    /// Stone below y 4.
    struct Floor;

    impl CollisionWorld for Floor {
        fn is_loaded(&self, _x: i32, _z: i32) -> bool {
            true
        }

        fn block_physics(&self, _x: i32, y: i32, _z: i32) -> BlockPhysics {
            if y < 4 {
                BlockPhysics::SOLID
            } else {
                BlockPhysics::AIR
            }
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
        }
    }

    fn at(position: [f64; 3], velocity: [f64; 3]) -> FallingState {
        FallingState {
            position,
            velocity,
            no_gravity: false,
        }
    }

    #[test]
    fn sand_falls_as_far_as_recorded() {
        let mut sand = Falling::new(at([-2.0, 12.0, 9.0], [0.0; 3]));
        let mut scratch = Vec::new();
        for _ in 0..8 {
            sand.tick(&Floor, &mut scratch);
        }
        assert!((sand.position()[1] - 10.625224).abs() < 1e-5);
        sand.tick(&Floor, &mut scratch);
        assert!((sand.position()[1] - 10.292725).abs() < 1e-3);
    }

    #[test]
    fn it_lands_on_the_floor_and_slides_to_a_stop() {
        let mut tnt = Falling::new(at([0.0, 4.5, 0.0], [0.2, 0.0, 0.0]));
        let mut scratch = Vec::new();
        for _ in 0..60 {
            tnt.tick(&Floor, &mut scratch);
        }
        assert_eq!(tnt.position()[1], 4.0);
        let rest = tnt.position()[0];
        tnt.tick(&Floor, &mut scratch);
        assert!((tnt.position()[0] - rest).abs() < 1e-6);
    }

    #[test]
    fn no_gravity_hovers_and_the_server_moves_it_at_once() {
        let state = FallingState {
            no_gravity: true,
            ..at([1.0, 9.0, 1.0], [0.0; 3])
        };
        let mut block = Falling::new(state);
        block.tick(&Floor, &mut Vec::new());
        assert_eq!(block.sample(0.5), [1.0, 9.0, 1.0]);
        block.sync(FallingState {
            position: [2.0, 8.0, 1.0],
            ..state
        });
        block.tick(&Floor, &mut Vec::new());
        assert_eq!(block.sample(0.0), [2.0, 8.0, 1.0]);
    }

    #[test]
    fn nonsense_from_a_server_is_ignored_or_bounded() {
        let mut block = Falling::new(at([0.0, 9.0, 0.0], [0.0; 3]));
        block.sync(at([f64::NAN, 9.0, 0.0], [0.0; 3]));
        block.sync(at([0.0, 9.0, 0.0], [1e300, -1e300, 0.0]));
        block.tick(&Floor, &mut Vec::new());
        assert!(
            block
                .position()
                .iter()
                .all(|v| v.is_finite() && v.abs() < 20.0)
        );
    }
}
