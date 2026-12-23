//! Primed TNT, falling blocks and the TNT of a lit TNT cart. They move on the client between
//! server updates ([`mako_physics_v774::Falling`]) and are drawn from the model of their block.
//!
//! What they look like was measured on the real 1.21.11 client
//! (`1.21.11-shots-tnt-falling`, oracle runs 51072270521 and 51201288844).

use glam::{Mat4, Vec3};
use mako_physics_v774::{Aabb, CollisionWorld, Falling, FallingState};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_render::Lighting;
use mako_render::v774::{LoneBlockLight, ModelSetV774, SideLights, primed};
use mako_world_v774::{BlockRegistry, BlockState, Entity, TICK_SECONDS, World};
use rustc_hash::FxHashMap;

const TNT: &str = "minecraft:tnt";
const FALLING_BLOCK: &str = "minecraft:falling_block";
const TNT_CART: &str = "minecraft:tnt_minecart";
/// Entity data indices, as the recorded server packets use them: 5 no gravity, 8 a TNT's fuse,
/// 9 its block.
const NO_GRAVITY_INDEX: u8 = 5;
const FUSE_INDEX: u8 = 8;
const BLOCK_INDEX: u8 = 9;
/// The entity event that lights a TNT cart (recorded when an activator rail lit one).
const CART_LIT: i8 = 10;
/// A falling block takes its light from the cell this far over its feet: one at 4.01 took it
/// from its own cell and one at 4.03 from the cell above, so its box is 0.98 high.
const LIGHT_HEIGHT: f64 = 0.98;
/// TNT is lit where its eyes are (`mako_world_v774::sizes`).
pub const TNT_EYE: f32 = 0.15;
const MAX_CATCH_UP_TICKS: u32 = 10;
/// Face shading of the terrain, by face: up, down, north, south, east, west.
const FACE_SHADE: [f32; 6] = [1.0, 0.5, 0.8, 0.8, 0.6, 0.6];

/// The registries the light on a falling block needs.
#[derive(Clone, Copy)]
pub struct BlockLooks<'a> {
    pub registry: &'a BlockRegistry,
    pub models: &'a ModelSetV774,
    /// The terrain's smooth lighting setting.
    pub smooth: u8,
}

/// What to draw for one of the entities here.
#[derive(Debug, Clone, Copy)]
pub enum Look {
    /// A TNT with this many ticks left, showing a block state (`None`: TNT).
    Primed { left: f32, block: Option<i32> },
    /// A falling block of this state, lit by [`FallingBlocks::light`].
    Block { state: i32 },
    /// A falling block that covers a block like itself.
    Hidden,
}

struct Block {
    uuid: u128,
    motion: Falling,
    /// Ticks left at the last tick and at this one, for TNT.
    fuse: Option<[i32; 2]>,
    /// Its state and the cell its light comes from, for a falling block.
    lit_from: Option<(BlockState, [i32; 3])>,
    /// The light there, found when it is first in view in a tick.
    light: Option<SideLights>,
    /// The cell it was first seen in, which shifts the blocks that don't stand in the middle
    /// of their cell (dripstone).
    start: [i32; 3],
    shift: [f32; 3],
    hidden: bool,
}

#[derive(Default)]
pub struct FallingBlocks {
    blocks: FxHashMap<i32, Block>,
    /// Lit TNT carts: their UUID and the ticks left at the last tick and at this one.
    carts: FxHashMap<i32, (u128, [i32; 2])>,
    accumulator: f64,
    scratch: Vec<Aabb>,
    around: LoneBlockLight,
}

fn fuse_of(entity: &Entity) -> i32 {
    match entity.metadata.get(&FUSE_INDEX) {
        Some(EntityDataValue::Int(fuse)) => *fuse,
        _ => primed::DEFAULT_FUSE,
    }
}

fn server_state(entity: &Entity) -> FallingState {
    FallingState {
        position: entity.position,
        velocity: entity.velocity,
        no_gravity: matches!(
            entity.metadata.get(&NO_GRAVITY_INDEX),
            Some(EntityDataValue::Boolean(true))
        ),
    }
}

/// The block state a primed TNT shows, when the server names one.
fn primed_block(entity: &Entity) -> Option<i32> {
    match entity.metadata.get(&BLOCK_INDEX) {
        Some(EntityDataValue::BlockState(state)) if *state > 0 => Some(*state),
        _ => None,
    }
}

/// The block an entity of type `kind` is drawn with: `Some(None)` is the TNT model, `None` no
/// entity of this module.
pub fn block_of(kind: &str, entity: &Entity) -> Option<Option<i32>> {
    match kind {
        TNT => Some(primed_block(entity)),
        FALLING_BLOCK => Some(Some(entity.data)),
        _ => None,
    }
}

fn between(fuse: [i32; 2], partial: f32) -> f32 {
    let [from, to] = fuse.map(|v| v as f32);
    from + (to - from) * partial
}

impl Block {
    fn settle(&mut self, entity: &Entity, world: &World, looks: BlockLooks<'_>) {
        if self.fuse.is_some() {
            return;
        }
        let Ok(state) = u32::try_from(entity.data) else {
            return;
        };
        self.shift = looks.models.offset(looks.registry, state, self.start);
        let [x, y, z] = self.motion.position();
        let cell = |y: f64| [x.floor() as i32, y.floor() as i32, z.floor() as i32];
        let [cx, cy, cz] = cell(y);
        self.hidden = world.block(cx, cy, cz) == Some(state);
        self.lit_from = Some((state, cell(y + LIGHT_HEIGHT)));
        self.light = None;
    }
}

impl FallingBlocks {
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.carts.clear();
        self.accumulator = 0.0;
    }

    /// Whether no TNT and no falling block is there.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// An entity event: a TNT cart is lit.
    pub fn event(&mut self, world: &World, id: i32, status: i8) {
        if status == CART_LIT
            && let Some(entity) = world.entities.get(id)
            && world.entity_name(id) == Some(TNT_CART)
        {
            self.carts
                .insert(id, (entity.uuid, [primed::DEFAULT_FUSE; 2]));
        }
    }

    fn track(&mut self, world: &World, looks: BlockLooks<'_>) {
        let same = |id: &i32, uuid: u128| world.entities.get(*id).is_some_and(|e| e.uuid == uuid);
        self.blocks.retain(|id, block| same(id, block.uuid));
        self.carts.retain(|id, (uuid, _)| same(id, *uuid));
        for entity in world.entities.iter() {
            if self.blocks.contains_key(&entity.id) {
                continue;
            }
            let fuse = match world.entity_name(entity.id) {
                Some(TNT) => Some([fuse_of(entity); 2]),
                Some(FALLING_BLOCK) => None,
                _ => continue,
            };
            let mut block = Block {
                uuid: entity.uuid,
                motion: Falling::new(server_state(entity)),
                fuse,
                lit_from: None,
                light: None,
                start: entity.position.map(|v| v.floor() as i32),
                shift: [0.0; 3],
                hidden: false,
            };
            block.settle(entity, world, looks);
            self.blocks.insert(entity.id, block);
        }
    }

    /// Runs the whole ticks in `dt` (seconds).
    pub fn advance(
        &mut self,
        dt: f32,
        world: &World,
        blocks: &impl CollisionWorld,
        looks: BlockLooks<'_>,
    ) {
        self.track(world, looks);
        self.accumulator += f64::from(dt.max(0.0));
        let mut ticks = 0;
        while self.accumulator >= TICK_SECONDS {
            self.accumulator -= TICK_SECONDS;
            ticks += 1;
            if ticks > MAX_CATCH_UP_TICKS {
                self.accumulator = 0.0;
                break;
            }
            for (_, fuse) in self.carts.values_mut() {
                *fuse = [fuse[1], fuse[1].saturating_sub(1)];
            }
            for (id, block) in &mut self.blocks {
                let Some(entity) = world.entities.get(*id) else {
                    continue;
                };
                block.motion.sync(server_state(entity));
                block.motion.tick(blocks, &mut self.scratch);
                if let Some(fuse) = &mut block.fuse {
                    *fuse = [fuse[1], fuse_of(entity)];
                }
                block.settle(entity, world, looks);
            }
        }
    }

    fn partial(&self) -> f32 {
        (self.accumulator / TICK_SECONDS).clamp(0.0, 1.0) as f32
    }

    /// Where an entity here is this frame and what it shows.
    pub fn sample(&self, entity: &Entity) -> Option<([f64; 3], Look)> {
        let block = self.blocks.get(&entity.id)?;
        let partial = self.partial();
        let look = match block.fuse {
            Some(fuse) => Look::Primed {
                left: between(fuse, partial),
                block: primed_block(entity),
            },
            None if !block.hidden => Look::Block { state: entity.data },
            _ => Look::Hidden,
        };
        Some((block.motion.sample(partial), look))
    }

    /// Finds the light on the falling blocks whose place `in_view` accepts, once a tick each.
    pub fn light_in_view(
        &mut self,
        world: &World,
        looks: BlockLooks<'_>,
        in_view: impl Fn([f64; 3]) -> bool,
    ) {
        let partial = self.partial();
        for block in self.blocks.values_mut() {
            if let Some((state, cell)) = block.lit_from
                && block.light.is_none()
                && !block.hidden
                && in_view(block.motion.sample(partial))
            {
                block.light = Some(self.around.look(
                    world,
                    looks.registry,
                    looks.models,
                    state,
                    cell,
                    looks.smooth,
                ));
            }
        }
    }

    /// The light on a falling block's sides, and how far it sits from the middle.
    pub fn light(&self, id: i32) -> Option<(&SideLights, [f32; 3])> {
        let block = self.blocks.get(&id)?;
        Some((block.light.as_ref()?, block.shift))
    }

    /// The ticks left on a lit TNT cart.
    pub fn cart_fuse(&self, id: i32) -> Option<f32> {
        let (_, fuse) = self.carts.get(&id)?;
        Some(between(*fuse, self.partial()))
    }
}

/// The model matrix of a primed TNT with its feet at `position`: it swells around its middle.
pub fn primed_matrix(position: Vec3, left: f32) -> Mat4 {
    Mat4::from_translation(position + Vec3::Y * 0.5)
        * Mat4::from_scale(Vec3::splat(primed::swell(left)))
        * Mat4::from_translation(Vec3::splat(-0.5))
}

/// The light colour at fractional light levels: the lightmap is read between its texels.
fn light_between(lighting: &Lighting, sky: f32, block: f32) -> [f32; 3] {
    let level = |v: f32| {
        let v = v.clamp(0.0, 15.0);
        (v.floor() as u8, v.ceil() as u8, v.fract())
    };
    let (s0, s1, s) = level(sky);
    let (b0, b1, b) = level(block);
    let mix = |a: [f32; 3], c: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (c[i] - a[i]) * t);
    mix(
        mix(lighting.light(s0, b0), lighting.light(s1, b0), s),
        mix(lighting.light(s0, b1), lighting.light(s1, b1), s),
        b,
    )
}

/// The colours of a quad's corners, given in the unit cell, lit like the terrain.
pub fn corner_colors(
    corners: [[f32; 3]; 4],
    normal: Vec3,
    sides: &SideLights,
    lighting: &Lighting,
) -> [[f32; 3]; 4] {
    let size = normal.abs();
    let (axis, face) = if size.y >= size.x && size.y >= size.z {
        (1, if normal.y > 0.0 { 0 } else { 1 })
    } else if size.z >= size.x {
        (2, if normal.z < 0.0 { 2 } else { 3 })
    } else {
        (0, if normal.x > 0.0 { 4 } else { 5 })
    };
    let side = if matches!(face, 0 | 3 | 4) { 1.0 } else { 0.0 };
    let flush = corners.iter().all(|c| (c[axis] - side).abs() < 1e-3);
    // Slanted quads (the cross of a dripstone) are not shaded.
    let shade = if size.max_element() > 0.99 {
        FACE_SHADE[face]
    } else {
        1.0
    };
    corners.map(|corner| {
        let light = sides.at(corner, face, flush);
        light_between(lighting, light.sky, light.block).map(|c| c * shade)
    })
}

#[cfg(test)]
mod tests {
    use mako_physics_v774::WorldCollider;
    use mako_protocol::v774::chunk::{ChunkData, LightData};
    use mako_protocol::v774::configuration::{Registry, RegistryEntry};
    use mako_protocol::v774::entities::LpVec3;
    use mako_protocol::v774::entities::clientbound::{RemoveEntities, SpawnEntity};
    use mako_world_v774::{Dimension, RegistryLookups};

    use super::*;

    #[test]
    fn a_primed_tnt_has_the_recorded_matrix() {
        // `t00_fuses_last`: a fuse of 1 at (-5.5, 4.5, 8.5), the camera at (0.5, 5.62, 0.5).
        let position = Vec3::new(-6.0, -1.12, 8.0);
        let m = primed_matrix(position, 1.0).to_cols_array();
        for (at, recorded) in [(0, 1.19683), (12, -6.59842), (13, -1.21842), (14, 7.40158)] {
            assert!((m[at] - recorded).abs() < 1e-4, "{at}: {}", m[at]);
        }
    }

    #[test]
    fn fractional_light_levels_lie_between_whole_ones() {
        let lighting = Lighting::FULL;
        let [dark, half, bright] = [4.0, 4.5, 5.0].map(|sky| light_between(&lighting, sky, 0.0)[0]);
        assert!((half - (dark + bright) / 2.0).abs() < 1e-6);
    }

    fn spawn(id: i32, kind: i32, y: f64, data: i32) -> SpawnEntity {
        SpawnEntity {
            entity_id: id,
            uuid: id as u128,
            kind,
            position: [2.5, y, 2.5],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data,
        }
    }

    #[test]
    fn a_falling_block_hides_in_its_like_and_a_cart_counts_down_from_its_event() {
        let report = br#"{"minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:sand": {"states": [{"id": 2, "default": true}]}}"#;
        let registry = BlockRegistry::from_blocks_report(report).unwrap();
        let models = ModelSetV774::default();
        let looks = BlockLooks {
            registry: &registry,
            models: &models,
            smooth: 2,
        };
        let mut world = World::new(Dimension::OVERWORLD);
        let empty = ChunkData {
            x: 0,
            z: 0,
            heightmaps: Vec::new(),
            // Six bytes for each section: no blocks, one block state and one biome.
            data: vec![0; 6 * world.dimension.sections()],
            block_entities: Vec::new(),
            light: LightData::default(),
        };
        world.load_chunk(&empty).unwrap();
        assert!(world.set_block(2, 3, 2, 1) && world.set_block(2, 4, 2, 1));
        let entries = [FALLING_BLOCK, TNT, TNT_CART]
            .map(|id| RegistryEntry {
                id: id.into(),
                data: None,
            })
            .into();
        let types = Registry {
            id: "minecraft:entity_type".into(),
            entries,
        };
        world.registries = RegistryLookups::from_registries(&[types], &[]).unwrap();
        // Stone in the stone, sand in the stone, a state no block has, TNT and a cart.
        for (id, kind, data) in [(1, 0, 1), (2, 0, 2), (3, 0, -7), (4, 1, 0), (5, 2, 0)] {
            world.entities.spawn(&spawn(id, kind, 4.0, data));
        }
        let mut falling = FallingBlocks::default();
        let tick = |falling: &mut FallingBlocks, world: &World| {
            let blocks = WorldCollider::new(world, &registry);
            falling.advance(TICK_SECONDS as f32, world, &blocks, looks);
        };
        let look = |falling: &FallingBlocks, world: &World, id| {
            falling
                .sample(world.entities.get(id).unwrap())
                .map(|(_, look)| look)
        };
        falling.event(&world, 5, 3);
        assert_eq!(falling.cart_fuse(5), None, "another event lights nothing");
        falling.event(&world, 5, CART_LIT);
        falling.event(&world, 4, CART_LIT);
        tick(&mut falling, &world);
        assert!(matches!(look(&falling, &world, 1), Some(Look::Hidden)));
        assert!(matches!(
            look(&falling, &world, 2),
            Some(Look::Block { state: 2 })
        ));
        falling.light_in_view(&world, looks, |_| false);
        assert!(falling.light(2).is_none(), "out of view");
        falling.light_in_view(&world, looks, |at| at[1] < 10.0);
        assert!(falling.light(2).is_some() && falling.light(3).is_none());
        assert!(falling.light(1).is_none(), "hidden");
        assert!(matches!(
            look(&falling, &world, 4),
            Some(Look::Primed { block: None, .. })
        ));
        for _ in 0..3 {
            tick(&mut falling, &world);
        }
        let left = falling.cart_fuse(5).unwrap();
        assert!((76.0..78.0).contains(&left), "{left}");
        assert_eq!(falling.cart_fuse(4), None, "only carts are lit by an event");
        world.entities.remove(&RemoveEntities {
            entity_ids: vec![1, 5],
        });
        tick(&mut falling, &world);
        assert!(falling.light(1).is_none() && falling.cart_fuse(5).is_none());
    }
}
