//! Dropped items: item entities with vanilla-style physics (gravity 0.04,
//! drag 0.98, ground friction by block slipperiness, a 0.25 box resting on
//! solid blocks), a pickup delay, merging of equal stacks and despawn after
//! 6000 ticks, plus the packets that show them to clients.

use mako_protocol::packet::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    MoveEntityPos, RemoveEntities, SpawnEntity, TeleportEntity,
};
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::slot::Slot;
use mako_world_v774::inventory::same_kind;
use mako_world_v774::{BlockRegistry, BlockRenderClass, ItemRegistry, max_stack_size};

use super::registries::ITEM_KIND;
use super::save::{ItemPatch, SavedItemEntityV774, SavedItemV774};
use super::server::{MAX_QUANTIZED_DELTA, quantized};
use super::world::ServerWorld;

/// A dropped item is removed after this many ticks (five minutes).
pub const DESPAWN_AGE: u32 = 6000;
/// The pickup delay of an item that was thrown or dropped by a block.
pub const BLOCK_PICKUP_DELAY: u32 = 10;
pub const THROWN_PICKUP_DELAY: u32 = 40;

const GRAVITY: f64 = 0.04;
const DRAG: f64 = 0.98;
const BOUNCE: f64 = -0.5;
const SIZE: f64 = 0.25;
const EPSILON: f64 = 1.0e-7;
const MAX_STEP: f64 = 8.0;
const ITEM_DATA_INDEX: u8 = 8;
const ID_BASE: i32 = 0x1000_0000;
const UUID_PREFIX: u128 = 0x6d61_6b6f_6974_656d << 64;
const MAX_ITEMS: usize = 2048;
const VOID_DEPTH: f64 = 64.0;
const MERGE_EVERY: u64 = 2;
const MERGE_REACH: f64 = 0.75;
const MERGE_REACH_Y: f64 = SIZE;
const PLAYER_HALF_WIDTH: f64 = 0.3;
const PLAYER_HEIGHT: f64 = 1.8;
const PICKUP_REACH_XZ: f64 = 1.0;
const PICKUP_REACH_Y: f64 = 0.5;

/// A small xorshift generator: drops only need a little spread.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        Self((z ^ (z >> 31)) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number in `0..1`.
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A number in `-spread..spread`, most often near 0.
    pub fn triangle(&mut self, spread: f64) -> f64 {
        (self.unit() - self.unit()) * spread
    }

    /// A number in `-spread..spread`.
    pub fn spread(&mut self, spread: f64) -> f64 {
        (self.unit() * 2.0 - 1.0) * spread
    }
}

/// An item about to enter the world.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemDrop {
    pub stack: Slot,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub pickup_delay: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemEntity {
    pub id: i32,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub stack: Slot,
    pub age: u32,
    pub pickup_delay: u32,
    pub on_ground: bool,
    sent: [f64; 3],
}

fn is_solid(blocks: &BlockRegistry, state: u32) -> bool {
    matches!(
        blocks.render_class(state),
        BlockRenderClass::Opaque | BlockRenderClass::Translucent
    )
}

fn solid_at(world: &mut ServerWorld, blocks: &BlockRegistry, x: i32, y: i32, z: i32) -> bool {
    world
        .block(x, y, z)
        .is_some_and(|state| is_solid(blocks, state))
}

fn slipperiness(blocks: &BlockRegistry, state: u32) -> f64 {
    match blocks.short_name(state) {
        Some("ice" | "packed_ice") => 0.98,
        Some("blue_ice") => 0.989,
        Some("slime_block") => 0.8,
        _ => 0.6,
    }
}

/// How far the 0.25 box at `position` (bottom centre) may move along `axis`
/// by `delta` before a solid block stops it.
fn clip(
    world: &mut ServerWorld,
    blocks: &BlockRegistry,
    position: [f64; 3],
    axis: usize,
    delta: f64,
) -> f64 {
    let half = [SIZE / 2.0, 0.0, SIZE / 2.0];
    let low: [f64; 3] = std::array::from_fn(|i| position[i] - half[i]);
    let high: [f64; 3] = std::array::from_fn(|i| low[i] + SIZE);
    let cells = |from: f64, to: f64| -> (i32, i32) {
        (
            (from + EPSILON).floor() as i32,
            (to - EPSILON).floor() as i32,
        )
    };
    let other = match axis {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let (a0, a1) = cells(low[other[0]], high[other[0]]);
    let (b0, b1) = cells(low[other[1]], high[other[1]]);
    let (s0, s1) = (
        low[axis].min(low[axis] + delta).floor() as i32,
        high[axis].max(high[axis] + delta).floor() as i32,
    );
    let mut allowed = delta;
    for a in a0..=a1 {
        for b in b0..=b1 {
            for s in s0..=s1 {
                let mut cell = [0; 3];
                cell[axis] = s;
                cell[other[0]] = a;
                cell[other[1]] = b;
                if !solid_at(world, blocks, cell[0], cell[1], cell[2]) {
                    continue;
                }
                let near = f64::from(s);
                let far = near + 1.0;
                if delta > 0.0 && near >= high[axis] - EPSILON {
                    allowed = allowed.min(near - high[axis]);
                } else if delta < 0.0 && far <= low[axis] + EPSILON {
                    allowed = allowed.max(far - low[axis]);
                }
            }
        }
    }
    allowed
}

impl ItemEntity {
    fn new(id: i32, drop: ItemDrop) -> Self {
        Self {
            id,
            position: drop.position,
            velocity: drop.velocity,
            stack: drop.stack,
            age: 0,
            pickup_delay: drop.pickup_delay,
            on_ground: false,
            sent: drop.position,
        }
    }

    fn uuid(&self) -> u128 {
        UUID_PREFIX | self.id as u128
    }

    /// Lifts an item out of a block that was placed on top of it.
    fn unstick(&mut self, world: &mut ServerWorld, blocks: &BlockRegistry) {
        let cell = |p: &[f64; 3]| {
            [
                p[0].floor() as i32,
                (p[1] + SIZE / 2.0).floor() as i32,
                p[2].floor() as i32,
            ]
        };
        let [x, mut y, z] = cell(&self.position);
        if !solid_at(world, blocks, x, y, z) {
            return;
        }
        for _ in 0..MAX_STEP as i32 {
            y += 1;
            if !solid_at(world, blocks, x, y, z) {
                self.position[1] = f64::from(y);
                self.velocity[1] = 0.0;
                return;
            }
        }
    }

    fn step(&mut self, world: &mut ServerWorld, blocks: &BlockRegistry) {
        self.pickup_delay = self.pickup_delay.saturating_sub(1);
        self.age += 1;
        self.unstick(world, blocks);
        self.velocity[1] -= GRAVITY;
        let mut hit = [false; 3];
        for axis in [1, 0, 2] {
            let delta = self.velocity[axis].clamp(-MAX_STEP, MAX_STEP);
            if delta == 0.0 {
                continue;
            }
            let allowed = clip(world, blocks, self.position, axis, delta);
            hit[axis] = allowed != delta;
            self.position[axis] += allowed;
        }
        self.on_ground = hit[1] && self.velocity[1] < 0.0;
        for axis in [0, 2] {
            if hit[axis] {
                self.velocity[axis] = 0.0;
            }
        }
        if hit[1] && !self.on_ground {
            self.velocity[1] = 0.0;
        }
        let mut friction = DRAG;
        if self.on_ground {
            let below = world.block(
                self.position[0].floor() as i32,
                (self.position[1] - 0.001).floor() as i32,
                self.position[2].floor() as i32,
            );
            friction = below.map_or(0.6, |state| slipperiness(blocks, state)) * DRAG;
        }
        self.velocity[0] *= friction;
        self.velocity[2] *= friction;
        self.velocity[1] *= DRAG;
        if self.on_ground {
            self.velocity[1] *= BOUNCE;
        }
    }

    fn data_payload(&self) -> Option<Vec<u8>> {
        (SetEntityData {
            entity_id: self.id,
            entries: vec![EntityDataEntry {
                index: ITEM_DATA_INDEX,
                value: EntityDataValue::ItemStack(Box::new(self.stack.clone())),
            }],
        })
        .encode()
        .ok()
    }

    /// The packets that show this item to a client that has not seen it.
    fn spawn_payloads(&self) -> Vec<Vec<u8>> {
        let spawn = (SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid(),
            kind: ITEM_KIND,
            position: self.position,
            velocity: LpVec3(self.velocity),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        })
        .encode()
        .ok();
        spawn.into_iter().chain(self.data_payload()).collect()
    }

    fn move_payload(&mut self) -> Option<Vec<u8>> {
        let before = quantized(self.sent);
        let after = quantized(self.position);
        if before == after {
            return None;
        }
        self.sent = self.position;
        let overflow = after
            .iter()
            .zip(before)
            .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
        if overflow {
            return (TeleportEntity {
                entity_id: self.id,
                position: self.position,
                motion: self.velocity,
                yaw: 0.0,
                pitch: 0.0,
                relative: 0,
                on_ground: self.on_ground,
            })
            .encode()
            .ok();
        }
        (MoveEntityPos {
            entity_id: self.id,
            dx: (after[0] - before[0]) as i16,
            dy: (after[1] - before[1]) as i16,
            dz: (after[2] - before[2]) as i16,
            on_ground: self.on_ground,
        })
        .encode()
        .ok()
    }

    /// Whether a player at `player` (feet) is close enough to pick this up:
    /// the player's box grown by one block sideways and half a block up and
    /// down touches the item's box.
    fn within_reach(&self, player: [f64; 3]) -> bool {
        let reach = |centre: f64, half: f64, item: f64, item_half: f64| {
            (centre - item).abs() < half + item_half
        };
        reach(
            player[0],
            PLAYER_HALF_WIDTH + PICKUP_REACH_XZ,
            self.position[0],
            SIZE / 2.0,
        ) && reach(
            player[2],
            PLAYER_HALF_WIDTH + PICKUP_REACH_XZ,
            self.position[2],
            SIZE / 2.0,
        ) && reach(
            player[1] + PLAYER_HEIGHT / 2.0,
            PLAYER_HEIGHT / 2.0 + PICKUP_REACH_Y,
            self.position[1] + SIZE / 2.0,
            SIZE / 2.0,
        )
    }
}

fn remove_payload(ids: Vec<i32>) -> Option<Vec<u8>> {
    (RemoveEntities { entity_ids: ids }).encode().ok()
}

#[derive(Debug, Default)]
pub struct ItemEntities {
    list: Vec<ItemEntity>,
    next_id: i32,
    ticks: u64,
}

impl ItemEntities {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn restore(saved: &[SavedItemEntityV774], items: &ItemRegistry) -> Self {
        let mut entities = Self::new();
        for item in saved.iter().take(MAX_ITEMS) {
            let Some(index) = items.index(&item.stack.item) else {
                continue;
            };
            let Ok(count) = i32::try_from(item.stack.count) else {
                continue;
            };
            let id = entities.allocate();
            let mut entity = ItemEntity::new(
                id,
                ItemDrop {
                    stack: Slot {
                        count,
                        item_id: i32::from(index),
                        added: Vec::new(),
                        removed: Vec::new(),
                    },
                    position: item.position,
                    velocity: item.velocity,
                    pickup_delay: item.pickup_delay,
                },
            );
            entity.age = item.age;
            entities.list.push(entity);
        }
        entities
    }

    pub fn to_saved(&self, items: &ItemRegistry) -> Vec<SavedItemEntityV774> {
        self.list
            .iter()
            .filter_map(|entity| {
                let name = u16::try_from(entity.stack.item_id)
                    .ok()
                    .and_then(|id| items.name(id))?;
                Some(SavedItemEntityV774 {
                    position: entity.position,
                    velocity: entity.velocity,
                    age: entity.age,
                    pickup_delay: entity.pickup_delay,
                    stack: SavedItemV774 {
                        item: name.to_string(),
                        count: i64::from(entity.stack.count),
                        patch: ItemPatch::default(),
                    },
                })
            })
            .collect()
    }

    fn allocate(&mut self) -> i32 {
        self.next_id += 1;
        ID_BASE + self.next_id
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &ItemEntity> {
        self.list.iter()
    }

    pub fn get(&self, id: i32) -> Option<&ItemEntity> {
        self.list.iter().find(|entity| entity.id == id)
    }

    /// Adds a dropped item and returns the packets that show it. When the
    /// world is full of items, the oldest one goes first.
    pub fn spawn(&mut self, drop: ItemDrop) -> Vec<Vec<u8>> {
        if drop.stack.is_empty() {
            return Vec::new();
        }
        let mut payloads = Vec::new();
        if self.list.len() >= MAX_ITEMS
            && let Some(oldest) = (0..self.list.len()).max_by_key(|&i| self.list[i].age)
        {
            let gone = self.list.remove(oldest);
            payloads.extend(remove_payload(vec![gone.id]));
        }
        let id = self.allocate();
        let entity = ItemEntity::new(id, drop);
        payloads.extend(entity.spawn_payloads());
        self.list.push(entity);
        payloads
    }

    /// The packets that show every item to a player who just joined.
    pub fn announce(&self) -> Vec<Vec<u8>> {
        self.list
            .iter()
            .flat_map(ItemEntity::spawn_payloads)
            .collect()
    }

    /// Runs one tick for every item `active` accepts and returns the packets
    /// for all players: moves, merges and despawns.
    pub fn tick(
        &mut self,
        world: &mut ServerWorld,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
        active: &dyn Fn([f64; 3]) -> bool,
    ) -> Vec<Vec<u8>> {
        self.ticks += 1;
        let void = f64::from(world.dimension().min_y) - VOID_DEPTH;
        let mut payloads = Vec::new();
        let mut gone = Vec::new();
        for entity in &mut self.list {
            if !active(entity.position) {
                continue;
            }
            entity.step(world, blocks);
            if entity.age >= DESPAWN_AGE || entity.position[1] < void {
                gone.push(entity.id);
                continue;
            }
            payloads.extend(entity.move_payload());
        }
        if self.ticks.is_multiple_of(MERGE_EVERY) {
            payloads.extend(self.merge(items, &gone));
        }
        if !gone.is_empty() {
            self.list.retain(|entity| !gone.contains(&entity.id));
            payloads.extend(remove_payload(gone));
        }
        payloads
    }

    /// Merges equal stacks that lie close together into the larger one.
    fn merge(&mut self, items: &ItemRegistry, gone: &[i32]) -> Vec<Vec<u8>> {
        let mut payloads = Vec::new();
        let mut i = 0;
        while i < self.list.len() {
            let mut merged_self = false;
            let mut j = i + 1;
            while j < self.list.len() {
                let (a, b) = (&self.list[i], &self.list[j]);
                let close = (a.position[0] - b.position[0]).abs() < MERGE_REACH
                    && (a.position[2] - b.position[2]).abs() < MERGE_REACH
                    && (a.position[1] - b.position[1]).abs() < MERGE_REACH_Y;
                let fits = a.stack.count + b.stack.count <= max_stack_size(items, a.stack.item_id);
                if gone.contains(&a.id)
                    || gone.contains(&b.id)
                    || !close
                    || !fits
                    || !same_kind(&a.stack, &b.stack)
                {
                    j += 1;
                    continue;
                }
                let (keep, lose) = if a.stack.count >= b.stack.count {
                    (i, j)
                } else {
                    (j, i)
                };
                let lost = self.list.remove(lose);
                let kept = &mut self.list[if keep > lose { keep - 1 } else { keep }];
                kept.stack.count += lost.stack.count;
                kept.age = kept.age.min(lost.age);
                kept.pickup_delay = kept.pickup_delay.max(lost.pickup_delay);
                payloads.extend(kept.data_payload());
                payloads.extend(remove_payload(vec![lost.id]));
                if lose == i {
                    merged_self = true;
                    break;
                }
            }
            if !merged_self {
                i += 1;
            }
        }
        payloads
    }

    /// Ids of the items a player standing at `player` may pick up now.
    pub fn reachable(&self, player: [f64; 3]) -> Vec<i32> {
        self.list
            .iter()
            .filter(|entity| entity.pickup_delay == 0 && entity.within_reach(player))
            .map(|entity| entity.id)
            .collect()
    }

    /// Takes `amount` items off a stack on the ground. Returns the packets
    /// that show what is left: the new count, or the removal.
    pub fn take(&mut self, id: i32, amount: i32) -> Vec<Vec<u8>> {
        let Some(index) = self.list.iter().position(|entity| entity.id == id) else {
            return Vec::new();
        };
        let entity = &mut self.list[index];
        entity.stack.count -= amount;
        if entity.stack.is_empty() {
            self.list.remove(index);
            return remove_payload(vec![id]).into_iter().collect();
        }
        entity.data_payload().into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_protocol::packet::packet_id;
    use mako_world_v774::Dimension;

    use crate::v774::world::{FlatBlocks, ServerWorld};

    fn world() -> ServerWorld {
        ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default())
    }

    fn registries() -> (BlockRegistry, ItemRegistry) {
        (BlockRegistry::empty(), ItemRegistry::empty())
    }

    fn stack(item_id: i32, count: i32) -> Slot {
        Slot {
            count,
            item_id,
            ..Default::default()
        }
    }

    fn drop_at(position: [f64; 3], velocity: [f64; 3], delay: u32) -> ItemDrop {
        ItemDrop {
            stack: stack(5, 1),
            position,
            velocity,
            pickup_delay: delay,
        }
    }

    fn always(_: [f64; 3]) -> bool {
        true
    }

    #[test]
    fn the_rng_stays_in_range_and_differs_per_seed() {
        let mut a = Rng::new(1);
        let mut b = Rng::new(2);
        let first: Vec<f64> = (0..8).map(|_| a.unit()).collect();
        let second: Vec<f64> = (0..8).map(|_| b.unit()).collect();
        assert_ne!(first, second);
        assert!(first.iter().all(|v| (0.0..1.0).contains(v)));
        for _ in 0..100 {
            assert!(a.spread(0.25).abs() <= 0.25);
        }
    }

    #[test]
    fn an_item_falls_and_rests_on_the_ground() {
        let mut world = world();
        let (blocks, items) = registries();
        let ground = f64::from(world.surface_y());
        let mut entities = ItemEntities::new();
        entities.spawn(drop_at([0.5, ground + 3.0, 0.5], [0.0; 3], 0));
        let mut last = ground + 3.0;
        let mut fell = false;
        for _ in 0..60 {
            entities.tick(&mut world, &blocks, &items, &always);
            let y = entities.iter().next().unwrap().position[1];
            fell |= y < last;
            assert!(y >= ground - 1e-6, "the item sinks into the ground: {y}");
            last = y;
        }
        let entity = entities.iter().next().unwrap();
        assert!(fell);
        assert!(entity.on_ground);
        assert!((entity.position[1] - ground).abs() < 1e-6, "{entity:?}");
    }

    #[test]
    fn a_thrown_item_slides_and_slows_down_on_the_ground() {
        let mut world = world();
        let (blocks, items) = registries();
        let ground = f64::from(world.surface_y());
        let mut entities = ItemEntities::new();
        entities.spawn(drop_at([0.5, ground, 0.5], [0.3, 0.0, 0.0], 0));
        for _ in 0..80 {
            entities.tick(&mut world, &blocks, &items, &always);
        }
        let entity = entities.iter().next().unwrap();
        assert!(entity.position[0] > 1.0 && entity.position[0] < 3.0);
        assert!(entity.velocity[0].abs() < 1e-3, "friction stops it");
    }

    #[test]
    fn an_item_is_stopped_by_a_wall() {
        let mut world = world();
        let (blocks, items) = registries();
        let ground = world.surface_y();
        world.set_block(3, ground, 0, 1);
        let mut entities = ItemEntities::new();
        entities.spawn(drop_at([0.5, f64::from(ground), 0.5], [0.4, 0.0, 0.0], 0));
        for _ in 0..40 {
            entities.tick(&mut world, &blocks, &items, &always);
        }
        let entity = entities.iter().next().unwrap();
        assert!(
            entity.position[0] <= 3.0 - SIZE / 2.0 + 1e-6,
            "{:?}",
            entity.position
        );
    }

    #[test]
    fn an_item_under_a_placed_block_is_lifted_out() {
        let mut world = world();
        let (blocks, items) = registries();
        let ground = world.surface_y();
        world.set_block(0, ground, 0, 1);
        let mut entities = ItemEntities::new();
        entities.spawn(drop_at([0.5, f64::from(ground) + 0.2, 0.5], [0.0; 3], 0));
        entities.tick(&mut world, &blocks, &items, &always);
        assert!(entities.iter().next().unwrap().position[1] >= f64::from(ground) + 1.0 - 1e-6);
    }

    #[test]
    fn items_age_out_after_six_thousand_ticks_and_inactive_ones_wait() {
        let mut world = world();
        let (blocks, items) = registries();
        let ground = f64::from(world.surface_y());
        let mut entities = ItemEntities::new();
        entities.spawn(drop_at([0.5, ground, 0.5], [0.0; 3], 0));
        for _ in 0..100 {
            entities.tick(&mut world, &blocks, &items, &|_| false);
        }
        assert_eq!(entities.iter().next().unwrap().age, 0);
        let mut payloads = Vec::new();
        for _ in 0..DESPAWN_AGE {
            payloads = entities.tick(&mut world, &blocks, &items, &always);
        }
        assert_eq!(entities.len(), 0);
        assert!(
            payloads
                .iter()
                .any(|p| packet_id(p).unwrap() == RemoveEntities::ID)
        );
    }

    #[test]
    fn the_pickup_delay_counts_down_and_gates_reach() {
        let mut world = world();
        let (blocks, items) = registries();
        let ground = f64::from(world.surface_y());
        let mut entities = ItemEntities::new();
        entities.spawn(drop_at([0.5, ground, 0.5], [0.0; 3], 3));
        let player = [0.5, ground, 0.5];
        assert!(entities.reachable(player).is_empty());
        for _ in 0..3 {
            entities.tick(&mut world, &blocks, &items, &always);
        }
        assert_eq!(entities.reachable(player).len(), 1);
        assert_eq!(
            entities.reachable([1.5, ground, 0.5]).len(),
            1,
            "one block away"
        );
        assert!(entities.reachable([3.0, ground, 0.5]).is_empty());
        assert!(entities.reachable([0.5, ground + 3.0, 0.5]).is_empty());
    }

    #[test]
    fn equal_stacks_close_together_merge_into_the_larger_one() {
        let mut world = world();
        let (blocks, items) = registries();
        let ground = f64::from(world.surface_y());
        let mut entities = ItemEntities::new();
        let mut big = drop_at([0.5, ground, 0.5], [0.0; 3], 0);
        big.stack.count = 10;
        entities.spawn(big);
        entities.spawn(drop_at([0.9, ground, 0.5], [0.0; 3], 0));
        let mut other = drop_at([0.7, ground, 0.5], [0.0; 3], 0);
        other.stack.item_id = 6;
        entities.spawn(other);
        for _ in 0..4 {
            entities.tick(&mut world, &blocks, &items, &always);
        }
        let counts: Vec<(i32, i32)> = entities
            .iter()
            .map(|e| (e.stack.item_id, e.stack.count))
            .collect();
        assert_eq!(counts, vec![(5, 11), (6, 1)]);
    }

    #[test]
    fn taking_leaves_the_rest_on_the_ground() {
        let mut entities = ItemEntities::new();
        let mut drop = drop_at([0.5, 0.0, 0.5], [0.0; 3], 0);
        drop.stack.count = 5;
        entities.spawn(drop);
        let id = entities.iter().next().unwrap().id;
        let payloads = entities.take(id, 2);
        assert_eq!(payloads.len(), 1);
        assert_eq!(entities.get(id).unwrap().stack.count, 3);
        let payloads = entities.take(id, 3);
        assert_eq!(packet_id(&payloads[0]).unwrap(), RemoveEntities::ID);
        assert_eq!(entities.len(), 0);
        assert!(entities.take(id, 1).is_empty());
    }

    #[test]
    fn spawn_sends_the_entity_and_its_stack_and_a_full_world_drops_the_oldest() {
        let mut entities = ItemEntities::new();
        let payloads = entities.spawn(drop_at([0.5, 0.0, 0.5], [0.1, 0.2, 0.0], 10));
        assert_eq!(payloads.len(), 2);
        let spawn = SpawnEntity::decode(&payloads[0]).unwrap();
        assert_eq!(spawn.kind, ITEM_KIND);
        assert_eq!(spawn.position, [0.5, 0.0, 0.5]);
        let data = SetEntityData::decode(&payloads[1]).unwrap();
        assert_eq!(data.entity_id, spawn.entity_id);
        assert_eq!(data.entries[0].index, 8);
        assert_eq!(
            data.entries[0].value,
            EntityDataValue::ItemStack(Box::new(stack(5, 1)))
        );
        assert!(
            entities
                .spawn(ItemDrop {
                    stack: Slot::empty(),
                    ..drop_at([0.0; 3], [0.0; 3], 0)
                })
                .is_empty()
        );
        for _ in 0..MAX_ITEMS {
            entities.spawn(drop_at([0.5, 0.0, 0.5], [0.0; 3], 0));
        }
        assert_eq!(entities.len(), MAX_ITEMS);
        assert_eq!(entities.announce().len(), MAX_ITEMS * 2);
    }

    #[test]
    fn items_save_and_restore() {
        let items =
            ItemRegistry::from_items_report(br#"{"minecraft:dirt": {}, "minecraft:stone": {}}"#)
                .unwrap();
        let mut entities = ItemEntities::new();
        let mut drop = drop_at([1.5, -60.0, 2.5], [0.0, 0.1, 0.2], 7);
        drop.stack = stack(1, 12);
        entities.spawn(drop);
        let saved = entities.to_saved(&items);
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].stack.item, "minecraft:stone");
        assert_eq!(saved[0].stack.count, 12);
        let restored = ItemEntities::restore(&saved, &items);
        let entity = restored.iter().next().unwrap();
        assert_eq!(entity.stack, stack(1, 12));
        assert_eq!(entity.position, [1.5, -60.0, 2.5]);
        assert_eq!(entity.velocity, [0.0, 0.1, 0.2]);
        assert_eq!(entity.pickup_delay, 7);
        let mut unknown = saved.clone();
        unknown[0].stack.item = "minecraft:nothing".into();
        assert_eq!(ItemEntities::restore(&unknown, &items).len(), 0);
    }
}
