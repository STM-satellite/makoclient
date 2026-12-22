//! Block feedback in the 1.21.11 world: the destroy-stage crack on the block
//! being mined and the selection outline on the block under the crosshair,
//! the crack following the block's model and the outline the block's shape.

use glam::Vec3;
use mako_physics_v774::outline as outline_shapes;
use mako_render::crack::{Crack, FaceCrack};
use mako_render::outline::MAX_OUTLINE_BOXES;
use mako_render::v774::{ModelSetV774, V774Model};
use mako_world_v774::position::outline_offset;
use mako_world_v774::{BlockRegistry, BlockState};

const STAGES: u8 = 10;

type Box3 = [[f32; 3]; 2];

const CUBE: Box3 = [[0.0; 3], [1.0; 3]];

/// What a crack is drawn on: the block's own faces, or the unit cube when it
/// has no model.
#[derive(Debug, PartialEq)]
pub enum BlockCrack {
    Cube(Crack),
    Faces(FaceCrack),
}

/// The models the block at `at` is drawn with.
fn drawn_models(
    models: &ModelSetV774,
    state: BlockState,
    at: [i32; 3],
) -> impl Iterator<Item = &V774Model> {
    let placed = models.placed_models(state, at);
    let single = placed.is_none().then(|| models.model(state)).flatten();
    single.into_iter().chain(placed.into_iter().flatten())
}

/// The boxes to outline for a block state at `at`, in block units: the real client's outline
/// shape, the same one the crosshair hits. Air and liquids have none and a block the table does
/// not know is the full cube. A shape of more boxes than the renderer draws becomes the one box
/// around all of them.
pub fn shape_boxes(registry: &BlockRegistry, state: Option<BlockState>, at: [i32; 3]) -> Vec<Box3> {
    let Some(state) = state.filter(|&state| !registry.is_air(state)) else {
        return Vec::new();
    };
    let Some(shape) = outline_shapes::of_state(registry, state) else {
        return vec![CUBE];
    };
    let name = registry.short_name(state).unwrap_or_default();
    let shift = outline_offset(name, at[0], at[2]);
    let parts: Vec<Box3> = outline_shapes::boxes(shape)
        .iter()
        .map(|part| {
            let corner =
                |from: usize| std::array::from_fn(|axis| (part[from + axis] + shift[axis]) as f32);
            [corner(0), corner(3)]
        })
        .collect();
    if parts.len() > MAX_OUTLINE_BOXES {
        return vec![bounds(&parts)];
    }
    parts
}

/// The world-space outline boxes of the block under the crosshair.
pub fn outline(block: [i32; 3], shape: &[Box3]) -> Vec<(Vec3, Vec3)> {
    let origin = Vec3::new(block[0] as f32, block[1] as f32, block[2] as f32);
    shape
        .iter()
        .map(|[min, max]| {
            (
                origin + Vec3::from_array(*min),
                origin + Vec3::from_array(*max),
            )
        })
        .collect()
}

/// The box around a shape, used where one box is enough (the particle spawn
/// area). The unit cube for a shapeless block.
pub fn bounds(shape: &[Box3]) -> Box3 {
    let Some(first) = shape.first() else {
        return CUBE;
    };
    let mut union = *first;
    for part in &shape[1..] {
        for axis in 0..3 {
            union[0][axis] = union[0][axis].min(part[0][axis]);
            union[1][axis] = union[1][axis].max(part[1][axis]);
        }
    }
    union
}

/// The destroy-stage texture for a dig progress of 0 to 1: stage 0 to 9 in
/// steps of a tenth. `None` for a progress that is not a number.
pub fn crack_stage(progress: f32) -> Option<u8> {
    if progress.is_nan() {
        return None;
    }
    Some(((progress.clamp(0.0, 1.0) * f32::from(STAGES)) as u8).min(STAGES - 1))
}

pub fn crack(
    dig: Option<([i32; 3], f32)>,
    models: &ModelSetV774,
    registry: &BlockRegistry,
    state: Option<BlockState>,
) -> Option<BlockCrack> {
    let (block, progress) = dig?;
    let stage = crack_stage(progress)?;
    if shape_boxes(registry, state, block).is_empty() {
        return None;
    }
    let faces: Vec<_> = state.map_or_else(Vec::new, |state| {
        let shift = Vec3::from_array(models.offset(registry, state, block));
        drawn_models(models, state, block)
            .flat_map(|model| models.faces(model))
            .map(|face| face.map(|corner| (Vec3::from_array(corner) + shift).to_array()))
            .collect()
    });
    if faces.is_empty() {
        let min = Vec3::new(block[0] as f32, block[1] as f32, block[2] as f32);
        return Some(BlockCrack::Cube(Crack {
            block,
            min,
            max: min + Vec3::ONE,
            stage,
            model: None,
        }));
    }
    Some(BlockCrack::Faces(FaceCrack {
        block,
        stage,
        faces,
    }))
}

/// How many other diggers are remembered; the packet names any entity id it likes.
const MAX_BREAKERS: usize = 256;
/// Ticks a stage is kept without news of its digger.
const BREAKER_TICKS: f32 = 400.0;
/// How far from the camera a crack is drawn, to the block's centre.
const CRACK_DISTANCE: f32 = 32.0;

struct Breaker {
    entity_id: i32,
    block: [i32; 3],
    stage: u8,
    seen: f32,
}

type Cracked = ([i32; 3], u8, Option<BlockState>);

/// The cracked blocks in sight: the own dig and the stages the server reports for other
/// diggers, the highest stage where several dig one block.
#[derive(Default)]
pub struct Cracks {
    others: Vec<Breaker>,
    drawn: Vec<Cracked>,
    wanted: Vec<Cracked>,
    cubes: Vec<Crack>,
    faces: Vec<FaceCrack>,
}

impl Cracks {
    /// A Block Destruction packet: stage 0 to 9 shows, any other value takes it back.
    pub fn report(&mut self, entity_id: i32, block: [i32; 3], stage: i8, now: f32) {
        self.others.retain(|other| other.entity_id != entity_id);
        if let Ok(stage) = u8::try_from(stage)
            && stage < STAGES
            && self.others.len() < MAX_BREAKERS
        {
            self.others.push(Breaker {
                entity_id,
                block,
                stage,
                seen: now,
            });
        }
    }

    pub fn clear(&mut self) {
        self.others.clear();
    }

    /// The cracks to draw, or `None` when they are the ones last returned. `own` is the own
    /// dig and its progress.
    pub fn update(
        &mut self,
        own: Option<([i32; 3], f32)>,
        eye: Vec3,
        now: f32,
        state_at: impl Fn([i32; 3]) -> Option<BlockState>,
        models: &ModelSetV774,
        registry: &BlockRegistry,
    ) -> Option<(&[Crack], &[FaceCrack])> {
        self.others
            .retain(|other| now - other.seen <= BREAKER_TICKS);
        self.wanted.clear();
        let own = own.and_then(|(block, progress)| Some((block, crack_stage(progress)?)));
        let others = self.others.iter().map(|other| (other.block, other.stage));
        for (block, stage) in own.into_iter().chain(others) {
            let centre = Vec3::new(block[0] as f32, block[1] as f32, block[2] as f32) + 0.5;
            if centre.distance(eye) > CRACK_DISTANCE {
                continue;
            }
            match self.wanted.iter_mut().find(|wanted| wanted.0 == block) {
                Some(wanted) => wanted.1 = wanted.1.max(stage),
                None => self.wanted.push((block, stage, state_at(block))),
            }
        }
        if self.wanted == self.drawn {
            return None;
        }
        self.drawn.clone_from(&self.wanted);
        self.cubes.clear();
        self.faces.clear();
        for &(block, stage, state) in &self.drawn {
            // The middle of the stage's tenth, so rounding cannot land in a neighbour.
            let progress = (f32::from(stage) + 0.5) / f32::from(STAGES);
            match crack(Some((block, progress)), models, registry, state) {
                Some(BlockCrack::Cube(cube)) => self.cubes.push(cube),
                Some(BlockCrack::Faces(faces)) => self.faces.push(faces),
                None => {}
            }
        }
        Some((&self.cubes, &self.faces))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:stone_slab": {"states": [{"id": 2, "default": true}]},
        "minecraft:oak_stairs": {"states": [{"id": 3, "default": true}]},
        "minecraft:dandelion": {"states": [{"id": 4, "default": true}]},
        "minecraft:water": {"states": [{"id": 5, "default": true, "properties": {"level": "0"}}]},
        "minecraft:mystery": {"states": [{"id": 6, "default": true}]},
        "minecraft:lattice": {"states": [{"id": 7, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 8, "default": true}]}
    }"#;

    fn element(from: &str, to: &str, extra: &str) -> String {
        format!(
            r##"{{"from": {from}, "to": {to}, {extra} "faces": {{"up": {{"texture": "#t"}}, "north": {{"texture": "#t"}}}}}}"##
        )
    }

    fn model(elements: &[String]) -> String {
        format!(
            r##"{{"textures": {{"t": "minecraft:block/stone", "particle": "minecraft:block/stone"}}, "elements": [{}]}}"##,
            elements.join(",")
        )
    }

    fn assets() -> HashMap<String, Vec<u8>> {
        let mut files = HashMap::new();
        let mut put = |name: &str, model_json: String| {
            files.insert(
                format!("assets/minecraft/blockstates/{name}.json"),
                format!(r#"{{"variants": {{"": {{"model": "minecraft:block/{name}"}}}}}}"#)
                    .into_bytes(),
            );
            files.insert(
                format!("assets/minecraft/models/block/{name}.json"),
                model_json.into_bytes(),
            );
        };
        put("stone", model(&[element("[0, 0, 0]", "[16, 16, 16]", "")]));
        put(
            "stone_slab",
            model(&[element("[0, 0, 0]", "[16, 8, 16]", "")]),
        );
        put(
            "oak_stairs",
            model(&[
                element("[0, 0, 0]", "[16, 8, 16]", ""),
                element("[8, 8, 0]", "[16, 16, 16]", ""),
            ]),
        );
        put(
            "dandelion",
            model(&[
                element(
                    "[0.8, 0, 8]",
                    "[15.2, 16, 8]",
                    r#""rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45},"#,
                ),
                element(
                    "[8, 0, 0.8]",
                    "[8, 16, 15.2]",
                    r#""rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45},"#,
                ),
            ]),
        );
        put(
            "lattice",
            model(
                &(0..10)
                    .map(|i| element(&format!("[{i}, 0, 0]"), &format!("[{}, 1, 1]", i + 1), ""))
                    .collect::<Vec<_>>(),
            ),
        );
        put(
            "grass_block",
            model(&[
                element("[0, 0, 0]", "[16, 16, 16]", ""),
                element("[0, 0, 0]", "[16, 16, 16]", ""),
            ]),
        );
        files
    }

    struct Fixture {
        registry: BlockRegistry,
        models: ModelSetV774,
    }

    fn fixture() -> Fixture {
        let registry = BlockRegistry::from_blocks_report(REPORT).unwrap();
        let files = assets();
        let models = ModelSetV774::build(&registry, &mut |path| files.get(path).cloned());
        Fixture { registry, models }
    }

    fn shape(fx: &Fixture, state: BlockState) -> Vec<Box3> {
        shape_boxes(&fx.registry, Some(state), [0; 3])
    }

    #[test]
    fn stage_is_the_tenth_of_progress_capped_at_nine() {
        assert_eq!(crack_stage(0.0), Some(0));
        assert_eq!(crack_stage(0.099), Some(0));
        assert_eq!(crack_stage(0.1), Some(1));
        assert_eq!(crack_stage(0.55), Some(5));
        assert_eq!(crack_stage(0.999), Some(9));
        assert_eq!(crack_stage(1.0), Some(9));
        assert_eq!(crack_stage(7.0), Some(9));
        assert_eq!(crack_stage(-1.0), Some(0));
        assert_eq!(crack_stage(f32::NAN), None);
    }

    #[test]
    fn a_full_cube_and_a_block_without_a_model_outline_the_unit_cube() {
        let fx = fixture();
        assert_eq!(shape(&fx, 1), vec![CUBE]);
        assert_eq!(shape(&fx, 6), vec![CUBE]);
        let (min, max) = outline([-3, 64, 7], &shape(&fx, 1))[0];
        assert_eq!(min, Vec3::new(-3.0, 64.0, 7.0));
        assert_eq!(max, Vec3::new(-2.0, 65.0, 8.0));
    }

    #[test]
    fn a_slab_outlines_its_half() {
        let fx = fixture();
        assert_eq!(shape(&fx, 2), vec![[[0.0; 3], [1.0, 0.5, 1.0]]]);
        let (min, max) = outline([4, 70, 4], &shape(&fx, 2))[0];
        assert_eq!(min, Vec3::new(4.0, 70.0, 4.0));
        assert_eq!(max, Vec3::new(5.0, 70.5, 5.0));
    }

    #[test]
    fn a_flower_outlines_its_own_box_shifted_with_the_plant() {
        let fx = fixture();
        let [mut min, mut max] = shape(&fx, 4)[0];
        // At the origin the seed is zero, which shifts a flower a quarter block north-west.
        for axis in [0, 2] {
            min[axis] += 0.25;
            max[axis] += 0.25;
        }
        assert_eq!((min[0], max[0]), (0.3125, 0.6875));
        assert_eq!(max[1] - min[1], 0.625);
    }

    #[test]
    fn air_and_liquids_have_no_outline() {
        let fx = fixture();
        assert!(shape(&fx, 0).is_empty());
        assert!(shape(&fx, 5).is_empty());
        assert!(shape_boxes(&fx.registry, None, [0; 3]).is_empty());
    }

    #[test]
    fn bounds_go_around_all_boxes() {
        assert_eq!(bounds(&[]), CUBE);
        assert_eq!(
            bounds(&[
                [[0.0, 0.0, 0.0], [0.5, 0.5, 0.5]],
                [[0.5, 0.5, 0.5], [1.0, 1.0, 1.0]]
            ]),
            CUBE
        );
    }

    #[test]
    fn the_crack_follows_the_model_faces_or_falls_back_to_the_cube() {
        let fx = fixture();
        let dig = Some(([4, 70, -2], 0.42));
        assert_eq!(crack(None, &fx.models, &fx.registry, Some(1)), None);
        let Some(BlockCrack::Faces(faces)) = crack(dig, &fx.models, &fx.registry, Some(2)) else {
            panic!("a slab crack follows its faces");
        };
        assert_eq!(faces.block, [4, 70, -2]);
        assert_eq!(faces.stage, 4);
        assert_eq!(faces.faces.len(), 2);
        assert!(faces.faces.iter().flatten().all(|c| c[1] <= 0.5));
        let Some(BlockCrack::Cube(cube)) = crack(dig, &fx.models, &fx.registry, Some(6)) else {
            panic!("no model, so the cube");
        };
        assert_eq!(cube.min, Vec3::new(4.0, 70.0, -2.0));
        assert_eq!(cube.max, Vec3::new(5.0, 71.0, -1.0));
        assert_eq!(crack(dig, &fx.models, &fx.registry, Some(0)), None);
        assert_eq!(crack(dig, &fx.models, &fx.registry, Some(5)), None);
        assert_eq!(
            crack(Some(([0; 3], f32::NAN)), &fx.models, &fx.registry, Some(1)),
            None
        );
    }

    #[test]
    fn other_diggers_cracks_take_the_highest_stage_expire_and_stay_near() {
        let fx = fixture();
        let mut cracks = Cracks::default();
        let near = [1, 0, 0];
        let stages = |cracks: &mut Cracks, own, now| {
            cracks
                .update(own, Vec3::ZERO, now, |_| Some(2), &fx.models, &fx.registry)
                .map(|(cubes, faces)| {
                    assert!(cubes.is_empty());
                    faces.iter().map(|f| (f.block, f.stage)).collect::<Vec<_>>()
                })
        };
        assert_eq!(stages(&mut cracks, None, 0.0), None);
        cracks.report(1, near, 3, 0.0);
        cracks.report(2, near, 7, 0.0);
        cracks.report(3, [40, 0, 0], 5, 0.0);
        assert_eq!(stages(&mut cracks, None, 1.0), Some(vec![(near, 7)]));
        // Nothing new: the renderer keeps what it has.
        assert_eq!(stages(&mut cracks, None, 2.0), None);
        // A stage outside 0 to 9 takes that digger's crack back.
        cracks.report(2, near, -1, 3.0);
        assert_eq!(stages(&mut cracks, None, 3.0), Some(vec![(near, 3)]));
        let own = Some((near, 0.95));
        assert_eq!(stages(&mut cracks, own, 4.0), Some(vec![(near, 9)]));
        assert_eq!(stages(&mut cracks, None, 401.0), Some(Vec::new()));
        for entity in 0..1000 {
            cracks.report(entity, near, 1, 500.0);
        }
        assert_eq!(cracks.others.len(), MAX_BREAKERS);
    }
}
