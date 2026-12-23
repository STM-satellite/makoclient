use mako_physics_v774::mount;
use mako_physics_v774::{Boat, CollisionWorld, Glide, Mount, Posture, Rear};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_world_v774::Entity;

pub(crate) const WALK_STEPS: u32 = 3;
const IDLE_DRAG: f64 = 0.98;
const MIN_MOTION: f64 = 0.003;

#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub id: i32,
    pub seen: bool,
    position: [f64; 3],
    velocity: [f64; 3],
    glide: Glide,
    moves: u32,
    places: u32,
    motions: u32,
    boat: Option<Boat>,
    yaw: f32,
    /// A camel's sitting down or standing up, seen from the server's posture changes.
    posture: Posture,
    last_pose: Option<i64>,
    /// A horse the server stood up before the rider sat down.
    rear: Rear,
    last_standing: bool,
}

impl Waiting {
    pub fn new(entity: &Entity, boat: bool) -> Self {
        let kept_motion = !boat || entity.motions == 0;
        Self {
            id: entity.id,
            seen: true,
            position: entity.position,
            velocity: if kept_motion {
                entity.velocity
            } else {
                [0.0; 3]
            },
            glide: if entity.places > 0 {
                Glide::new(entity.position, WALK_STEPS).turning(entity.yaw)
            } else {
                Glide::NONE
            },
            moves: entity.moves,
            places: entity.places,
            motions: entity.motions,
            boat: boat.then(|| Boat::new(entity.position, entity.yaw)),
            yaw: entity.yaw,
            posture: Posture::settled(false),
            last_pose: None,
            rear: Rear::default(),
            last_standing: false,
        }
    }

    /// `aboard` once the local player is on it: a move that came after that is not walked to.
    /// `moves` stops counting when anybody sits down, so it holds the ones that came before.
    pub fn observe(&mut self, entity: &Entity, aboard: bool) {
        self.seen = true;
        let standing = horse_standing(entity);
        if standing != self.last_standing {
            self.last_standing = standing;
            self.rear.set(standing);
        }
        let pose = camel_pose(entity);
        if pose != self.last_pose {
            self.last_pose = pose;
            let sitting = pose.is_some_and(|at| at < 0);
            if self.posture.sitting != sitting {
                self.posture = Posture { sitting, age: 0 };
            }
        }
        if entity.moves != self.moves || (entity.places != self.places && !aboard) {
            self.moves = entity.moves;
            self.places = entity.places;
            self.glide = Glide::new(entity.position, WALK_STEPS).turning(entity.yaw);
        }
        if entity.motions != self.motions {
            self.motions = entity.motions;
            self.velocity = entity.velocity;
        }
        if let Some(boat) = &mut self.boat
            && !self.glide.active()
        {
            boat.yaw = entity.yaw;
        }
    }

    pub fn tick(&mut self, world: &impl CollisionWorld) {
        self.posture.age = self.posture.age.saturating_add(1);
        self.rear.tick();
        if let Some(boat) = &mut self.boat {
            boat.position = self.position;
            boat.settle(world);
        }
        if self.boat.is_none() {
            for part in &mut self.velocity {
                if part.abs() < MIN_MOTION {
                    *part = 0.0;
                }
            }
        }
        if self.glide.active() {
            let mut yaw = self.boat.as_ref().map_or(self.yaw, |boat| boat.yaw);
            self.glide.step(&mut self.position, &mut yaw);
            self.yaw = yaw;
            if let Some(boat) = &mut self.boat {
                boat.yaw = yaw;
            }
        } else if self.boat.is_none() {
            self.velocity = self.velocity.map(|part| part * IDLE_DRAG);
        }
        if self.boat.is_some() {
            self.velocity = [0.0; 3];
        }
    }

    pub fn posture(&self) -> Posture {
        self.posture
    }

    pub fn rear(&self) -> Rear {
        self.rear
    }

    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    pub fn places(&self) -> u32 {
        self.places
    }

    pub fn glide(&self) -> Glide {
        self.glide
    }

    pub fn position(&self) -> [f64; 3] {
        self.position
    }

    pub fn velocity(&self) -> [f64; 3] {
        self.velocity
    }

    pub fn status(&self) -> Option<mako_physics_v774::BoatStatus> {
        self.boat.as_ref().and_then(|boat| boat.status)
    }

    pub fn boat(&self) -> Boat {
        let mut boat = self
            .boat
            .clone()
            .unwrap_or_else(|| Boat::new(self.position, 0.0));
        boat.position = self.position;
        boat.velocity = self.velocity;
        boat.glide = self.glide;
        boat
    }

    pub fn carry_into(&self, mount: &mut Mount) {
        mount.position = self.position;
        mount.yaw = self.yaw;
        mount.velocity = self.velocity;
        mount.glide = self.glide;
        mount.rear = self.rear;
    }
}

/// Entity data index of a camel's last change of posture: negative while it sits.
const CAMEL_LAST_POSE: u8 = 19;

pub(crate) fn camel_pose(entity: &Entity) -> Option<i64> {
    match entity.metadata.get(&CAMEL_LAST_POSE) {
        Some(EntityDataValue::Long(at)) => Some(*at),
        _ => None,
    }
}

/// Entity data index of a horse's flags.
const HORSE_FLAGS: u8 = 17;

/// Whether a horse's flags say it stands on its hind legs. Other mobs keep a number there.
pub(crate) fn horse_standing(entity: &Entity) -> bool {
    matches!(entity.metadata.get(&HORSE_FLAGS),
        Some(EntityDataValue::Byte(flags)) if *flags as u8 & mount::HORSE_STANDING != 0)
}
