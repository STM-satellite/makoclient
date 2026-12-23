use std::collections::HashMap;

use mako_physics::{
    Aabb, DroppedItem, EntityHit, HitBox, Projectile, ProjectileKind, ProjectileSample, entity_box,
};
use mako_world::{Entities, Entity, EntityKind, OBJECT_ARMOR_STAND, OBJECT_ITEM, World};

use crate::debug_screen::hitbox_size;
use crate::sim::TICK_SECONDS;

const MAX_CATCH_UP_TICKS: u32 = 10;
const MAX_IMPACTS: usize = 256;
const MAX_TRAILS: usize = 256;
const PLAYER_HALF_EYE: f64 = 0.81;
const OBJECT_ARROW: u8 = 60;
const OBJECT_BOBBER: u8 = 90;
const OBJECT_BOAT: u8 = 1;
const OBJECT_MINECART: u8 = 10;
const OBJECT_TNT: u8 = 50;
const OBJECT_CRYSTAL: u8 = 51;
const OBJECT_FALLING_BLOCK: u8 = 70;
const OBJECT_FIREWORK: u8 = 76;
const MOB_DRAGON: u8 = 63;

fn simulated_kind(entity: &Entity) -> Option<u8> {
    match entity.kind {
        EntityKind::Object { kind, .. } => ProjectileKind::of_object(kind).map(|_| kind),
        _ => None,
    }
}

fn blocks(entity: &Entity) -> [f64; 3] {
    let (x, y, z) = entity.pos.to_blocks();
    [x, y, z]
}

fn nearest_player(world: &World, own: Option<[f64; 3]>, from: [f64; 3]) -> Option<[f64; 3]> {
    let distance = |at: [f64; 3]| (0..3).map(|i| (at[i] - from[i]).powi(2)).sum::<f64>();
    let others = world
        .entities
        .iter()
        .filter(|(_, entity)| matches!(entity.kind, EntityKind::Player { .. }))
        .map(|(_, entity)| {
            let [x, y, z] = blocks(entity);
            [x, y + PLAYER_HALF_EYE, z]
        });
    own.into_iter()
        .chain(others)
        .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
}

fn hit_rule(entity: &Entity) -> Option<EntityHit> {
    match entity.kind {
        EntityKind::Player { .. } => Some(EntityHit::Remove),
        EntityKind::Mob { kind } if kind != MOB_DRAGON => Some(EntityHit::Bounce),
        EntityKind::Object { kind, .. } => match kind {
            OBJECT_BOAT | OBJECT_MINECART | OBJECT_CRYSTAL => Some(EntityHit::Remove),
            OBJECT_TNT | OBJECT_FALLING_BLOCK | OBJECT_ARMOR_STAND => Some(EntityHit::Bounce),
            _ => None,
        },
        _ => None,
    }
}

pub fn own_hit_box(id: Option<i32>, pos: [f64; 3], invulnerable: bool) -> HitBox {
    HitBox {
        id: id.unwrap_or(i32::MIN),
        bb: entity_box(pos[0], pos[1], pos[2], 0.6, 1.8),
        hit: if invulnerable {
            EntityHit::Pass
        } else {
            EntityHit::Bounce
        },
    }
}

fn hit_boxes(entities: &Entities, own: Option<HitBox>, out: &mut Vec<HitBox>) {
    out.clear();
    out.extend(own);
    for (id, entity) in entities.iter() {
        let Some(hit) = hit_rule(entity) else {
            continue;
        };
        let [x, y, z] = blocks(entity);
        let (width, height) = hitbox_size(entity);
        out.push(HitBox {
            id: *id,
            bb: entity_box(x, y, z, width, height),
            hit,
        });
    }
}

pub fn shaken_pitch(sample: &ProjectileSample) -> f32 {
    sample.pitch - (sample.shake * 3.0).sin() * sample.shake
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Seen {
    velocity: u8,
    moves: u8,
    looks: u8,
    teleports: u8,
}

impl Seen {
    fn of(entity: &Entity) -> Self {
        Self {
            velocity: entity.velocity_updates,
            moves: entity.moves,
            looks: entity.looks,
            teleports: entity.teleports,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Tracked {
    object: u8,
    projectile: Projectile,
    seen: Seen,
}

impl Tracked {
    fn new(id: i32, entity: &Entity) -> Option<Self> {
        let EntityKind::Object { kind, data } = entity.kind else {
            return None;
        };
        let velocity = (data != 0 || entity.velocity_updates != 0).then_some(entity.velocity);
        let mut projectile = Projectile::spawn(
            kind,
            blocks(entity),
            entity.yaw_degrees(),
            entity.pitch_degrees(),
            velocity,
        )?;
        let owner = match kind {
            OBJECT_ARROW => (data > 0).then_some(data),
            OBJECT_BOBBER => Some(data),
            _ => None,
        };
        if kind == OBJECT_BOBBER && entity.velocity_updates != 0 {
            projectile.set_velocity(entity.velocity);
        }
        projectile.set_owner(owner);
        projectile.seed_random(i64::from(id));
        Some(Self {
            object: kind,
            projectile,
            seen: Seen::of(entity),
        })
    }

    fn sync(&mut self, entity: &Entity) {
        let now = Seen::of(entity);
        if now.velocity != self.seen.velocity {
            self.projectile.set_velocity(entity.velocity);
        }
        let angles = (entity.yaw_degrees(), entity.pitch_degrees());
        if now.teleports != self.seen.teleports {
            self.projectile.teleport(blocks(entity), angles.0, angles.1);
        } else if now.moves != self.seen.moves || now.looks != self.seen.looks {
            let look = (now.looks != self.seen.looks).then_some(angles);
            self.projectile.set_position(blocks(entity), look);
        }
        self.seen = now;
    }
}

fn is_dropped_item(entity: &Entity) -> bool {
    matches!(
        entity.kind,
        EntityKind::Object {
            kind: OBJECT_ITEM,
            ..
        } | EntityKind::XpOrb { .. }
    )
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TrackedDrop {
    item: DroppedItem,
    seen: Seen,
}

impl TrackedDrop {
    fn new(entity: &Entity) -> Self {
        let data = match entity.kind {
            EntityKind::Object { data, .. } => data,
            _ => 0,
        };
        let velocity = (data != 0 || entity.velocity_updates != 0).then_some(entity.velocity);
        let item = if matches!(entity.kind, EntityKind::XpOrb { .. }) {
            DroppedItem::spawn_orb(blocks(entity))
        } else {
            DroppedItem::spawn(blocks(entity), velocity)
        };
        Self {
            item,
            seen: Seen::of(entity),
        }
    }

    fn sync(&mut self, entity: &Entity) {
        let now = Seen::of(entity);
        if now.velocity != self.seen.velocity {
            self.item.set_velocity(entity.velocity);
        }
        if now.teleports != self.seen.teleports {
            self.item.teleport(blocks(entity));
        } else if now.moves != self.seen.moves {
            self.item.set_position(blocks(entity));
        }
        self.seen = now;
    }
}

#[derive(Debug, Default)]
pub struct Projectiles {
    accumulator: f64,
    by_id: HashMap<i32, Tracked>,
    drops: HashMap<i32, TrackedDrop>,
    scratch: Vec<Aabb>,
    boxes: Vec<HitBox>,
    impacts: Vec<(u8, [f64; 3])>,
    trails: Vec<([f64; 3], [f64; 3])>,
}

impl Projectiles {
    pub fn clear(&mut self) {
        self.by_id.clear();
        self.drops.clear();
        self.impacts.clear();
        self.trails.clear();
        self.accumulator = 0.0;
    }

    pub fn drain_impacts(&mut self) -> std::vec::Drain<'_, (u8, [f64; 3])> {
        self.impacts.drain(..)
    }

    pub fn drain_trails(&mut self) -> std::vec::Drain<'_, ([f64; 3], [f64; 3])> {
        self.trails.drain(..)
    }

    pub fn sync(&mut self, entities: &Entities) {
        self.by_id.retain(|id, t| {
            entities
                .get(*id)
                .and_then(simulated_kind)
                .is_some_and(|kind| kind == t.object)
        });
        for (id, entity) in entities.iter() {
            if simulated_kind(entity).is_none() {
                continue;
            }
            if let Some(tracked) = self.by_id.get_mut(id) {
                tracked.sync(entity);
            } else if let Some(tracked) = Tracked::new(*id, entity) {
                self.by_id.insert(*id, tracked);
            }
        }
        self.drops
            .retain(|id, _| entities.get(*id).is_some_and(is_dropped_item));
        for (id, entity) in entities.iter() {
            if !is_dropped_item(entity) {
                continue;
            }
            if let Some(tracked) = self.drops.get_mut(id) {
                tracked.sync(entity);
            } else {
                self.drops.insert(*id, TrackedDrop::new(entity));
            }
        }
    }

    pub fn position(&self, id: i32) -> Option<[f64; 3]> {
        self.by_id.get(&id).map(|t| t.projectile.position())
    }

    /// Where the client-side simulation has the dropped item `id` right now (after its last tick).
    pub fn dropped_position(&self, id: i32) -> Option<[f64; 3]> {
        self.drops.get(&id).map(|tracked| tracked.item.position())
    }

    pub fn hidden(&self, id: i32) -> bool {
        self.by_id
            .get(&id)
            .is_some_and(|tracked| tracked.projectile.is_removed())
    }

    pub fn advance(
        &mut self,
        dt: f32,
        world: &World,
        own: Option<[f64; 3]>,
        own_box: Option<HitBox>,
    ) {
        self.accumulator += f64::from(dt.max(0.0));
        let mut ticks = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            ticks += 1;
            if ticks > MAX_CATCH_UP_TICKS {
                self.accumulator = 0.0;
                break;
            }
            hit_boxes(&world.entities, own_box, &mut self.boxes);
            for tracked in self.by_id.values_mut() {
                tracked
                    .projectile
                    .tick(world, &self.boxes, &mut self.scratch);
                if let Some(at) = tracked.projectile.take_impact()
                    && self.impacts.len() < MAX_IMPACTS
                {
                    self.impacts.push((tracked.object, at));
                }
                if tracked.object == OBJECT_FIREWORK && self.trails.len() < MAX_TRAILS {
                    self.trails
                        .push((tracked.projectile.position(), tracked.projectile.motion()));
                }
            }
            for tracked in self.drops.values_mut() {
                let pull = tracked
                    .item
                    .is_orb()
                    .then(|| nearest_player(world, own, tracked.item.position()))
                    .flatten();
                tracked.item.tick_pulled(world, &mut self.scratch, pull);
            }
        }
    }

    pub fn sample(&self, id: i32) -> Option<ProjectileSample> {
        let t = (self.accumulator / TICK_SECONDS).clamp(0.0, 1.0) as f32;
        if let Some(tracked) = self.drops.get(&id) {
            return Some(ProjectileSample {
                position: tracked.item.sample(t),
                yaw: 0.0,
                pitch: 0.0,
                shake: 0.0,
            });
        }
        self.by_id
            .get(&id)
            .map(|tracked| tracked.projectile.sample(t))
    }

    #[cfg(test)]
    fn get(&self, id: i32) -> Option<&Projectile> {
        self.by_id.get(&id).map(|t| &t.projectile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::FixedPos;

    const OBJECT_ARROW: u8 = 60;
    const OBJECT_SNOWBALL: u8 = 61;
    const OBJECT_EGG: u8 = 62;
    const OBJECT_POTION: u8 = 73;
    const OBJECT_BOBBER: u8 = 90;

    fn object(kind: u8, data: i32, pos: [f64; 3], velocity: [i16; 3]) -> Entity {
        let fixed = FixedPos {
            x: (pos[0] * 32.0) as i32,
            y: (pos[1] * 32.0) as i32,
            z: (pos[2] * 32.0) as i32,
        };
        let mut entity = Entity::new(EntityKind::Object { kind, data }, fixed, 0, 0);
        entity.velocity = velocity;
        entity
    }

    #[test]
    fn only_projectile_objects_are_simulated() {
        let kind = |k, data| simulated_kind(&object(k, data, [0.0; 3], [0; 3]));
        assert_eq!(kind(OBJECT_ARROW, 5), Some(OBJECT_ARROW));
        assert_eq!(kind(OBJECT_BOBBER, 7), Some(OBJECT_BOBBER));
        assert_eq!(kind(OBJECT_POTION, 16_421), Some(OBJECT_POTION));
        assert_eq!(kind(2, 0), None);
        assert_eq!(kind(63, 0), Some(63));
        assert_eq!(kind(64, 1), Some(64));
        assert_eq!(kind(66, 1), Some(66));
        assert_eq!(kind(50, 1), Some(50));
        assert_eq!(kind(70, 1), Some(70));
        assert_eq!(kind(OBJECT_FIREWORK, 0), Some(OBJECT_FIREWORK));
        assert_eq!(kind(71, 0), None);
        let zombie = Entity::new(
            EntityKind::Mob { kind: 54 },
            FixedPos { x: 0, y: 0, z: 0 },
            0,
            0,
        );
        assert_eq!(simulated_kind(&zombie), None);
    }

    #[test]
    fn velocity_and_position_updates_reach_the_simulation() {
        let world = World::default();
        let mut entities = Entities::default();
        entities.spawn(1, object(OBJECT_SNOWBALL, 0, [0.5, 80.0, 0.5], [0; 3]));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        entities.set_velocity(1, [8000, 0, 0]);
        projectiles.sync(&entities);
        projectiles.advance(TICK_SECONDS as f32, &world, None, None);
        assert_eq!(projectiles.get(1).unwrap().position()[0], 1.5);
        assert!((projectiles.sample(1).unwrap().position[0] - 0.5).abs() < 1e-3);
        entities.move_relative(1, [0, 0, 0], false);
        projectiles.sync(&entities);
        assert_eq!(projectiles.get(1).unwrap().position()[0], 0.5);
        entities.teleport(
            1,
            FixedPos {
                x: 96,
                y: 2560,
                z: 16,
            },
            0,
            0,
            false,
        );
        projectiles.sync(&entities);
        assert_eq!(projectiles.get(1).unwrap().position()[0], 3.0);
    }

    #[test]
    fn a_rocket_flies_on_between_server_updates_and_leaves_a_trail_each_tick() {
        let world = World::default();
        let mut entities = Entities::default();
        entities.spawn(1, object(OBJECT_FIREWORK, 0, [0.5, 80.0, 0.5], [0; 3]));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        projectiles.advance(TICK_SECONDS as f32 * 2.5, &world, None, None);
        let trail: Vec<_> = projectiles.drain_trails().collect();
        assert_eq!(trail.len(), 2);
        assert!((trail[0].0[1] - 80.09).abs() < 1e-9);
        assert!((trail[1].0[1] - 80.22).abs() < 1e-9);
        assert!((trail[1].1[1] - 0.13).abs() < 1e-9);
        assert_eq!(projectiles.drain_trails().count(), 0);
        entities.move_relative(1, [0, 64, 0], false);
        projectiles.sync(&entities);
        assert!((projectiles.get(1).unwrap().position()[1] - 82.0).abs() < 1e-9);
    }

    #[test]
    fn a_bobber_keeps_a_velocity_that_arrives_with_its_spawn() {
        let world = World::default();
        let spawn = |entities: &mut Entities| {
            entities.spawn(1, object(OBJECT_BOBBER, 7, [0.5, 80.0, 0.5], [0; 3]));
        };
        let mut batched = Entities::default();
        spawn(&mut batched);
        batched.set_velocity(1, [0, 2400, 12_000]);
        let mut together = Projectiles::default();
        together.sync(&batched);
        let mut single = Entities::default();
        spawn(&mut single);
        let mut apart = Projectiles::default();
        apart.sync(&single);
        single.set_velocity(1, [0, 2400, 12_000]);
        apart.sync(&single);
        for _ in 0..4 {
            together.advance(TICK_SECONDS as f32, &world, None, None);
            apart.advance(TICK_SECONDS as f32, &world, None, None);
        }
        let flown = together.get(1).unwrap().position();
        assert_eq!(flown, apart.get(1).unwrap().position());
        assert!(flown[2] > 4.0, "{flown:?}");
    }

    #[test]
    fn a_bobber_ignores_the_spawn_packet_velocity() {
        let world = World::default();
        let mut entities = Entities::default();
        entities.spawn(
            1,
            object(OBJECT_BOBBER, 7, [0.5, 80.0, 0.5], [0, 0, 12_000]),
        );
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        projectiles.advance(TICK_SECONDS as f32, &world, None, None);
        assert_eq!(projectiles.get(1).unwrap().position()[2], 0.5);
    }

    #[test]
    fn fireballs_fly_between_server_updates() {
        let world = World::default();
        let mut entities = Entities::default();
        entities.spawn(1, object(63, 5, [0.5, 80.0, 0.5], [8000, 0, 0]));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        for _ in 0..20 {
            projectiles.advance(TICK_SECONDS as f32, &world, None, None);
        }
        let flown = projectiles.get(1).unwrap().position()[0] - 0.5;
        assert!(flown > 10.0, "{flown}");
        entities.move_relative(1, [0, 0, 0], false);
        projectiles.sync(&entities);
        assert_eq!(projectiles.get(1).unwrap().position()[0], 0.5);
    }

    #[test]
    fn thrown_objects_report_block_impacts_without_changing_their_flight() {
        let mut world = World::default();
        world.insert_column(
            mako_world::ColumnPos { x: 0, z: 0 },
            mako_world::Column::empty(),
        );
        world.set_block(3, 80, 0, mako_world::BlockState::new(1, 0));
        assert_eq!(world.block(3, 80, 0).id(), 1);
        let mut entities = Entities::default();
        entities.spawn(1, object(OBJECT_EGG, 0, [0.5, 80.2, 0.5], [0; 3]));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        entities.set_velocity(1, [8000, 0, 0]);
        projectiles.sync(&entities);
        projectiles.advance(TICK_SECONDS as f32, &world, None, None);
        assert!(projectiles.drain_impacts().next().is_none());
        projectiles.advance(TICK_SECONDS as f32, &world, None, None);
        projectiles.advance(TICK_SECONDS as f32, &world, None, None);
        let impacts: Vec<_> = projectiles.drain_impacts().collect();
        assert_eq!(impacts.first().map(|(kind, _)| *kind), Some(OBJECT_EGG));
        assert!(projectiles.get(1).unwrap().position()[0] > 3.0);
    }

    #[test]
    fn dropped_items_fly_between_server_updates() {
        let world = World::default();
        let mut entities = Entities::default();
        entities.spawn(1, object(2, 1, [0.5, 80.0, 0.5], [800, 1600, 0]));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        let start = projectiles.sample(1).unwrap().position;
        let mut peak = start[1];
        for _ in 0..10 {
            projectiles.advance(TICK_SECONDS as f32, &world, None, None);
            peak = peak.max(projectiles.sample(1).unwrap().position[1]);
        }
        let later = projectiles.sample(1).unwrap().position;
        assert!(later[0] > start[0] + 0.5);
        assert!(peak > start[1] + 0.3);
        assert!(later[1] < peak);
    }

    #[test]
    fn xp_orbs_fly_toward_a_nearby_player() {
        let world = World::default();
        let mut entities = Entities::default();
        let fixed = FixedPos {
            x: 16,
            y: 2560,
            z: 16,
        };
        entities.spawn(1, Entity::new(EntityKind::XpOrb { count: 3 }, fixed, 0, 0));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        let start = projectiles.sample(1).unwrap().position;
        for _ in 0..5 {
            projectiles.advance(TICK_SECONDS as f32, &world, Some([4.5, 80.8, 0.5]), None);
        }
        assert!(projectiles.sample(1).unwrap().position[0] > start[0] + 0.1);
    }

    #[test]
    fn dropped_items_take_server_velocity_and_positions() {
        let world = World::default();
        let mut entities = Entities::default();
        entities.spawn(1, object(2, 1, [0.5, 80.0, 0.5], [0; 3]));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        entities.set_velocity(1, [8000, 0, 0]);
        projectiles.sync(&entities);
        projectiles.advance(TICK_SECONDS as f32, &world, None, None);
        assert_eq!(projectiles.drops[&1].item.position()[0], 1.5);
        entities.teleport(
            1,
            FixedPos {
                x: 96,
                y: 2560,
                z: 16,
            },
            0,
            0,
            false,
        );
        projectiles.sync(&entities);
        assert_eq!(projectiles.drops[&1].item.position()[0], 3.0);
        entities.remove(1);
        projectiles.sync(&entities);
        assert!(projectiles.sample(1).is_none());
    }

    #[test]
    fn destroyed_or_replaced_entities_are_dropped() {
        let mut entities = Entities::default();
        entities.spawn(1, object(OBJECT_SNOWBALL, 0, [0.0; 3], [0; 3]));
        entities.spawn(2, object(OBJECT_ARROW, 1, [0.0; 3], [0; 3]));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&entities);
        assert_eq!(projectiles.by_id.len(), 2);
        entities.remove(1);
        entities.spawn(2, object(OBJECT_EGG, 0, [0.0; 3], [0; 3]));
        projectiles.sync(&entities);
        assert!(projectiles.sample(1).is_none());
        assert_eq!(projectiles.by_id[&2].object, OBJECT_EGG);
    }

    #[test]
    fn an_arrow_vanishes_when_it_hits_another_player() {
        let mut world = World::default();
        world
            .entities
            .spawn(1, object(OBJECT_ARROW, 0, [0.5, 80.0, 0.5], [0; 3]));
        let target = FixedPos {
            x: 16,
            y: 79 * 32 + 16,
            z: 5 * 32 + 16,
        };
        world
            .entities
            .spawn(2, Entity::new(EntityKind::Player { uuid: 7 }, target, 0, 0));
        let mut projectiles = Projectiles::default();
        projectiles.sync(&world.entities);
        world.entities.set_velocity(1, [0, 0, 8000]);
        projectiles.sync(&world.entities);
        assert!(!projectiles.hidden(1));
        for _ in 0..6 {
            projectiles.advance(TICK_SECONDS as f32, &world, None, None);
        }
        assert!(projectiles.hidden(1));
    }

    #[test]
    fn a_skeleton_arrow_is_drawn_where_it_flies() {
        use crate::mobs::{Mobs, Species};
        use crate::survival::{Mode, Rng, Survival};

        let mut world = World::default();
        world.insert_column(
            mako_world::ColumnPos { x: 0, z: 0 },
            mako_world::Column::empty(),
        );
        for x in 0..16 {
            for z in 0..16 {
                world.set_block(x, 63, z, mako_world::BlockState::new(1, 0));
            }
        }
        let mut player = mako_physics::Player::new(8.5, 64.0, 8.5, 0.0, 0.0);
        let mut survival = Survival::new(Mode::Survival, [8.5, 64.0, 8.5], Some(18_000));
        let mut mobs = Mobs::seeded(Rng::new(42));
        mobs.set_spawning(false);
        mobs.add(Species::Skeleton, [1.5, 64.0, 8.5]);
        let mut projectiles = Projectiles::default();
        let mut changed = Vec::new();
        let mut followed = None;
        let mut flown = 0;
        let mut closest = f64::MAX;
        for _ in 0..100 {
            let own = own_hit_box(None, [player.x, player.y, player.z], false);
            projectiles.advance(TICK_SECONDS as f32, &world, None, Some(own));
            mobs.tick(&mut world, &mut player, &mut survival, &mut changed);
            projectiles.sync(&world.entities);
            followed = followed.or_else(|| {
                world
                    .entities
                    .iter()
                    .find(|(_, entity)| simulated_kind(entity) == Some(OBJECT_ARROW))
                    .map(|(id, _)| *id)
            });
            let Some(id) = followed else {
                continue;
            };
            let Some(flying) = mobs.arrow_at(id) else {
                break;
            };
            let drawn = projectiles.position(id).unwrap();
            for axis in 0..3 {
                assert!(
                    (drawn[axis] - flying[axis]).abs() < 1e-9,
                    "tick {flown}: drawn {drawn:?}, flying {flying:?}"
                );
            }
            closest = closest.min((drawn[0] - 8.5).hypot(drawn[2] - 8.5));
            flown += 1;
        }
        assert!(flown >= 3, "{flown}");
        assert!(closest < 2.5, "{closest}");
        assert!(survival.vitals().health() < 20.0);
    }

    #[test]
    fn a_shaking_arrow_wobbles_its_pitch() {
        let sample = |shake| ProjectileSample {
            position: [0.0; 3],
            yaw: 0.0,
            pitch: 10.0,
            shake,
        };
        assert_eq!(shaken_pitch(&sample(0.0)), 10.0);
        assert!((shaken_pitch(&sample(6.5)) - 10.0).abs() > 1.0);
    }
}
