use mako_world::SectionPos;
use mako_world_v774::{AIR, BlockRegistry, BlockState, Column, Section, World};

use crate::mesher::{
    FACE_SLOTS, PALETTE_SIZE, PASS_OPAQUE, SectionMesh, TerrainSettings, pack_lists, vertex_bounds,
};
use crate::occlusion::Connectivity;
use crate::vertex::{FACE_CROSS, MODEL_BIAS, ModelVertexFields, PackedVertex};

use super::biome_tint::{
    BIOME_REGISTRY_NAME as BIOME_REGISTRY, BiomeTints, BiomeVisual, Source, pack_rgb,
};
use super::models::{Fluid, ModelSetV774, TintKind};

const SECTION_SIZE: usize = 16;
const PAD: usize = SECTION_SIZE + 2;
const PAD_LAYER: usize = PAD * PAD;
const PAD_VOLUME: usize = PAD * PAD * PAD;
const MODEL_UNITS: u32 = 128;

const WHITE_TINT: u32 = 0xFF_FFFF;
const GRASS_TINT: u32 = 0x7C_BD6B;
const FOLIAGE_TINT: u32 = 0x48_B518;
const DRY_FOLIAGE_TINT: u32 = 0x7B_5334;
const WATER_TINT: u32 = 0x3F_76E4;
const BIRCH_TINT: u32 = 0x80_A755;
const SPRUCE_TINT: u32 = 0x61_9961;
const LILY_PAD_TINT: u32 = 0x20_8030;

/// The flat colour for tinted faces of this kind when no biome colours are installed (and the
/// colour particles of the block use), as `0xRRGGBB`.
pub fn tint_rgb(kind: TintKind) -> u32 {
    match kind {
        TintKind::None => WHITE_TINT,
        TintKind::Grass => GRASS_TINT,
        TintKind::Foliage => FOLIAGE_TINT,
        TintKind::DryFoliage => DRY_FOLIAGE_TINT,
        TintKind::Water => WATER_TINT,
        TintKind::Birch => BIRCH_TINT,
        TintKind::Spruce => SPRUCE_TINT,
        TintKind::LilyPad => LILY_PAD_TINT,
    }
}

/// Default Biome Blend option (5x5).
pub const DEFAULT_BIOME_BLEND: u8 = 2;
const MAX_BLEND: usize = 7;
const SAMPLE_SIDE: usize = SECTION_SIZE + 2 * MAX_BLEND;
const LAYERS: usize = SECTION_SIZE / 4;
const SOURCES: usize = 4;
const NO_BIOME: u32 = u32::MAX;

/// Per section: the palette of tint colours the section's vertices index, and the biome colour
/// grids it fills on first use. Everything is allocated once and reused for every section.
struct Tinter {
    palette: [u32; PALETTE_SIZE],
    len: usize,
    blend: usize,
    origin: [i32; 3],
    ids: Box<[[u32; SAMPLE_SIDE * SAMPLE_SIDE]; LAYERS]>,
    ids_ready: [bool; LAYERS],
    grid: Box<[[[u32; SECTION_SIZE * SECTION_SIZE]; LAYERS]; SOURCES]>,
    grid_ready: [[bool; LAYERS]; SOURCES],
    raw: Box<[[u8; 3]; SAMPLE_SIDE * SAMPLE_SIDE]>,
    visuals: Vec<(u32, &'static BiomeVisual)>,
}

fn boxed<T: Clone, const N: usize>(value: T) -> Box<[T; N]> {
    vec![value; N]
        .into_boxed_slice()
        .try_into()
        .unwrap_or_else(|_| unreachable!())
}

impl Tinter {
    fn new() -> Self {
        Self {
            palette: [WHITE_TINT; PALETTE_SIZE],
            len: 1,
            blend: usize::from(DEFAULT_BIOME_BLEND),
            origin: [0; 3],
            ids: boxed([0; SAMPLE_SIDE * SAMPLE_SIDE]),
            ids_ready: [false; LAYERS],
            grid: boxed([[0; SECTION_SIZE * SECTION_SIZE]; LAYERS]),
            grid_ready: [[false; LAYERS]; SOURCES],
            raw: boxed([0; 3]),
            visuals: Vec::new(),
        }
    }

    fn begin(&mut self, pos: SectionPos) {
        self.len = 1;
        self.origin = [pos.x * 16, pos.y * 16, pos.z * 16];
        self.ids_ready = [false; LAYERS];
        self.grid_ready = [[false; LAYERS]; SOURCES];
        self.visuals.clear();
    }

    fn intern(&mut self, rgb: u32) -> u8 {
        if let Some(i) = self.palette[..self.len].iter().position(|&c| c == rgb) {
            return i as u8;
        }
        if self.len < PALETTE_SIZE {
            self.palette[self.len] = rgb;
            self.len += 1;
            return (self.len - 1) as u8;
        }
        let distance = |c: u32| {
            (0..3)
                .map(|s| {
                    let d = ((c >> (s * 8)) & 0xFF) as i32 - ((rgb >> (s * 8)) & 0xFF) as i32;
                    d * d
                })
                .sum::<i32>()
        };
        // Slot 0 is the plain white of untinted faces: a tinted face that does not fit takes the
        // nearest real colour, never the white that would draw a grey leaf.
        let from = usize::from(rgb != WHITE_TINT && self.len > 1);
        (from..self.len)
            .min_by_key(|&i| distance(self.palette[i]))
            .unwrap_or(0) as u8
    }

    /// The palette index of the tint of `kind` for the block at section-local `x`, `y`, `z`.
    fn tint(
        &mut self,
        kind: TintKind,
        world: &World,
        tints: Option<&'static BiomeTints>,
        [x, y, z]: [usize; 3],
    ) -> u8 {
        let source = match kind {
            TintKind::None => return 0,
            TintKind::Birch => return self.intern(BIRCH_TINT),
            TintKind::Spruce => return self.intern(SPRUCE_TINT),
            TintKind::LilyPad => return self.intern(LILY_PAD_TINT),
            TintKind::Grass => Source::Grass,
            TintKind::Foliage => Source::Foliage,
            TintKind::DryFoliage => Source::DryFoliage,
            TintKind::Water => Source::Water,
        };
        let Some(tints) = tints else {
            return self.intern(tint_rgb(kind));
        };
        let (index, layer) = (source as usize, y >> 2);
        if !self.grid_ready[index][layer] {
            self.fill_grid(world, tints, source, layer);
        }
        let rgb = self.grid[index][layer][z * SECTION_SIZE + x];
        self.intern(rgb)
    }

    fn visual(
        &mut self,
        world: &World,
        tints: &'static BiomeTints,
        id: u32,
    ) -> &'static BiomeVisual {
        if let Some((_, visual)) = self.visuals.iter().find(|(known, _)| *known == id) {
            return visual;
        }
        let visual = world
            .registries
            .name(BIOME_REGISTRY, id as i32)
            .map_or(tints.visual("minecraft:plains"), |name| tints.visual(name));
        self.visuals.push((id, visual));
        visual
    }

    fn fill_ids(&mut self, world: &World, layer: usize) {
        let blend = self.blend;
        let side = SECTION_SIZE + 2 * blend;
        let by = self.origin[1] + layer as i32 * 4;
        let mut first = None;
        for sz in 0..side {
            for sx in 0..side {
                let wx = self.origin[0] + sx as i32 - blend as i32;
                let wz = self.origin[2] + sz as i32 - blend as i32;
                let id = world.biome(wx, by, wz).unwrap_or(NO_BIOME);
                if first.is_none() && id != NO_BIOME {
                    first = Some(id);
                }
                self.ids[layer][sz * SAMPLE_SIDE + sx] = id;
            }
        }
        // Columns that are not loaded count as the biome in the middle of the section.
        let centre = world
            .biome(self.origin[0] + 8, by, self.origin[2] + 8)
            .or(first)
            .unwrap_or(0);
        for sz in 0..side {
            for sx in 0..side {
                let cell = &mut self.ids[layer][sz * SAMPLE_SIDE + sx];
                if *cell == NO_BIOME {
                    *cell = centre;
                }
            }
        }
        self.ids_ready[layer] = true;
    }

    fn fill_grid(
        &mut self,
        world: &World,
        tints: &'static BiomeTints,
        source: Source,
        layer: usize,
    ) {
        if !self.ids_ready[layer] {
            self.fill_ids(world, layer);
        }
        let blend = self.blend;
        let side = SECTION_SIZE + 2 * blend;
        for sz in 0..side {
            for sx in 0..side {
                let id = self.ids[layer][sz * SAMPLE_SIDE + sx];
                let visual = self.visual(world, tints, id);
                let wx = self.origin[0] + sx as i32 - blend as i32;
                let wz = self.origin[2] + sz as i32 - blend as i32;
                self.raw[sz * SAMPLE_SIDE + sx] = tints.colour(visual, source, wx, wz);
            }
        }
        let count = ((2 * blend + 1) * (2 * blend + 1)) as u32;
        for z in 0..SECTION_SIZE {
            for x in 0..SECTION_SIZE {
                let mut sum = [0u32; 3];
                for dz in 0..=2 * blend {
                    let row = (z + dz) * SAMPLE_SIDE + x;
                    for colour in &self.raw[row..row + 2 * blend + 1] {
                        for (total, channel) in sum.iter_mut().zip(colour) {
                            *total += u32::from(*channel);
                        }
                    }
                }
                self.grid[source as usize][layer][z * SECTION_SIZE + x] =
                    pack_rgb(sum.map(|total| (total / count) as u8));
            }
        }
        self.grid_ready[source as usize][layer] = true;
    }
}

const FACE_OFFSETS: [isize; 6] = [
    PAD_LAYER as isize,
    -(PAD_LAYER as isize),
    -(PAD as isize),
    PAD as isize,
    1,
    -1,
];

const FACE_TANGENTS: [[isize; 2]; 6] = [
    [1, PAD as isize],
    [1, PAD as isize],
    [1, PAD_LAYER as isize],
    [1, PAD_LAYER as isize],
    [PAD_LAYER as isize, PAD as isize],
    [PAD_LAYER as isize, PAD as isize],
];

const FACE_AXES: [[usize; 2]; 6] = [[0, 2], [0, 2], [0, 1], [0, 1], [1, 2], [1, 2]];

const FACE_CORNERS: [[[u32; 3]; 4]; 6] = [
    [[0, 1, 1], [1, 1, 1], [1, 1, 0], [0, 1, 0]],
    [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]],
    [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]],
    [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
    [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]],
    [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]],
];

const FACE_CORNER_SLOTS: [[[usize; 2]; 4]; 6] = face_corner_slots();

const fn face_corner_slots() -> [[[usize; 2]; 4]; 6] {
    let mut out = [[[0usize; 2]; 4]; 6];
    let mut face = 0;
    while face < 6 {
        let (t1, t2) = match face {
            0 | 1 => (0, 2),
            2 | 3 => (0, 1),
            _ => (1, 2),
        };
        let mut c = 0;
        while c < 4 {
            let corner = FACE_CORNERS[face][c];
            out[face][c] = [
                if corner[t1] == 1 { 2 } else { 0 },
                if corner[t2] == 1 { 2 } else { 0 },
            ];
            c += 1;
        }
        face += 1;
    }
    out
}

/// The side cell, as `[first, second]` tangent slot, that stands in for a hidden diagonal: west
/// of a down face, east of up, up of north, west of south, up of west, down of east.
const DROPPED_DIAGONAL: [[usize; 2]; 6] = [[2, 1], [0, 1], [1, 2], [0, 1], [0, 1], [2, 1]];

/// The four corner values of a cell side, blended to the position of a model vertex.
fn blend(lights: &[VertexLight; 4], face: usize, corner: &[u16; 3]) -> VertexLight {
    let [t1, t2] = FACE_AXES[face];
    // Most vertices sit on a corner of the cell and take that corner's value.
    let end = |axis: usize| match u32::from(corner[axis]).wrapping_sub(MODEL_BIAS) {
        0 => Some(0),
        MODEL_UNITS => Some(2),
        _ => None,
    };
    if let (Some(a), Some(b)) = (end(t1), end(t2))
        && let Some(at) = FACE_CORNER_SLOTS[face]
            .iter()
            .position(|slot| *slot == [a, b])
    {
        return lights[at];
    }
    let unit = |axis: usize| (f32::from(corner[axis]) - MODEL_BIAS as f32) / MODEL_UNITS as f32;
    let (u, v) = (unit(t1).clamp(0.0, 1.0), unit(t2).clamp(0.0, 1.0));
    let (mut sky, mut block, mut ao) = (0.0f32, 0.0f32, 0.0f32);
    for (light, [a, b]) in lights.iter().zip(FACE_CORNER_SLOTS[face]) {
        let weight = if a == 2 { u } else { 1.0 - u } * if b == 2 { v } else { 1.0 - v };
        sky += weight * light.sky as f32;
        block += weight * light.block as f32;
        ao += weight * light.ao as f32;
    }
    VertexLight {
        sky: sky.round() as u32,
        block: block.round() as u32,
        ao: ao.round() as u32,
    }
}

/// The occluding share of a corner in the tenths a model vertex carries. It has three bits, so
/// the fourth occluder's 0.8 travels as 7 (the shader reads it back).
fn packed_occlusion(tenths: u32) -> u32 {
    tenths.min(7)
}

/// Whether every corner of a quad lies on the side `face` of its cell.
fn on_cell_side(corners: &[[u16; 3]; 4], face: usize) -> bool {
    let (axis, side) = match face {
        0 => (1, MODEL_UNITS),
        1 => (1, 0),
        2 => (2, 0),
        3 => (2, MODEL_UNITS),
        4 => (0, MODEL_UNITS),
        _ => (0, 0),
    };
    corners
        .iter()
        .all(|c| u32::from(c[axis]) == MODEL_BIAS + side)
}

const fn pad_index(x: usize, y: usize, z: usize) -> usize {
    (y + 1) * PAD_LAYER + (z + 1) * PAD + (x + 1)
}

#[derive(Debug, Clone, Copy)]
struct VertexLight {
    sky: u32,
    block: u32,
    ao: u32,
}

impl VertexLight {
    const fn flat(sky: u8, block: u8) -> Self {
        Self {
            sky: sky as u32 * 16,
            block: block as u32 * 16,
            ao: 0,
        }
    }
}

struct Cells<'a> {
    padded: &'a [BlockState; PAD_VOLUME],
    sky: &'a [u8; PAD_VOLUME],
    block: &'a [u8; PAD_VOLUME],
    registry: &'a BlockRegistry,
    models: &'a ModelSetV774,
    world: &'a World,
    /// The world position of the padded grid's first cell.
    origin: [i32; 3],
    fancy: bool,
}

impl Cells<'_> {
    fn is_solid(&self, state: BlockState) -> bool {
        self.models
            .model(state)
            .is_some_and(|m| m.occludes || (!self.fancy && m.is_leaves))
    }

    fn cell(&self, i: usize) -> (u8, u8, bool) {
        let state = self.padded[i];
        let model = self.models.model(state);
        let solid = model.is_some_and(|m| m.occludes || (!self.fancy && m.is_leaves));
        let mut sky = self.sky[i];
        let mut block = self.block[i];
        if self.models.emissive(state) {
            (sky, block) = (15, 15);
        } else if !solid && !self.registry.is_air(state) && sky == 0 && block == 0 {
            for offset in FACE_OFFSETS {
                let ni = i.wrapping_add_signed(offset);
                if let (Some(&ns), Some(&nb)) = (self.sky.get(ni), self.block.get(ni)) {
                    sky = sky.max(ns);
                    block = block.max(nb);
                }
            }
        }
        let shades = solid || model.is_some_and(|m| m.shades);
        (sky, block, shades)
    }

    /// Whether the cell one step along `face` from the padded cell `i` stops the light of a
    /// corner: an opaque full block or leaves. The step may leave the padded grid.
    fn blocks_corner(&self, i: usize, face: usize) -> bool {
        const STEPS: [[i32; 3]; 6] = [
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, -1],
            [0, 0, 1],
            [1, 0, 0],
            [-1, 0, 0],
        ];
        let at = [i % PAD, i / PAD_LAYER, i / PAD % PAD];
        let [x, y, z] = std::array::from_fn(|axis| at[axis] as i32 + STEPS[face][axis]);
        let inside = |v: i32| (0..PAD as i32).contains(&v);
        let state = if inside(x) && inside(y) && inside(z) {
            self.padded[y as usize * PAD_LAYER + z as usize * PAD + x as usize]
        } else {
            let [ox, oy, oz] = self.origin;
            self.world.block(ox + x, oy + y, oz + z).unwrap_or(AIR)
        };
        self.models
            .model(state)
            .is_some_and(|m| m.occludes || m.is_leaves)
    }

    fn flat_light(&self, i: usize) -> VertexLight {
        let (sky, block, _) = self.cell(i);
        VertexLight::flat(sky, block)
    }

    fn face_lights(&self, n: usize, face: usize, smooth: u8) -> [VertexLight; 4] {
        if smooth == 0 {
            return [self.flat_light(n); 4];
        }
        let [t1, t2] = FACE_TANGENTS[face];
        let mut sky = [[0u8; 3]; 3];
        let mut block = [[0u8; 3]; 3];
        let mut solid = [[false; 3]; 3];
        let mut any_solid = false;
        for a in 0..3 {
            for b in 0..3 {
                let i = n.wrapping_add_signed((a as isize - 1) * t1 + (b as isize - 1) * t2);
                (sky[a][b], block[a][b], solid[a][b]) = self.cell(i);
                any_solid |= solid[a][b];
            }
        }
        let center_sky = sky[1][1];
        let center_block = block[1][1];
        if !any_solid
            && sky.iter().flatten().all(|&s| s == center_sky)
            && block.iter().flatten().all(|&b| b == center_block)
        {
            return [VertexLight::flat(center_sky, center_block); 4];
        }
        let side_blocks = |a: usize, b: usize| {
            let i = n.wrapping_add_signed((a as isize - 1) * t1 + (b as isize - 1) * t2);
            self.blocks_corner(i, face)
        };
        let [fixed_a, fixed_b] = DROPPED_DIAGONAL[face];
        FACE_CORNER_SLOTS[face].map(|[a, b]| {
            let solid1 = solid[a][1];
            let solid2 = solid[1][b];
            // A diagonal hidden behind both sides is not sampled.
            // The cells beyond the sides are looked at only when the answer could differ.
            let differs = (sky[a][b], block[a][b], solid[a][b])
                != (
                    sky[fixed_a][fixed_b],
                    block[fixed_a][fixed_b],
                    solid[fixed_a][fixed_b],
                );
            let (da, db) = if differs && side_blocks(a, 1) && side_blocks(1, b) {
                (fixed_a, fixed_b)
            } else {
                (a, b)
            };
            let (corner_sky, corner_block, corner_solid) =
                (sky[da][db], block[da][db], solid[da][db]);
            let mut s_sum = u32::from(center_sky);
            let mut b_sum = u32::from(center_block);
            for (cs, cb) in [
                (sky[a][1], block[a][1]),
                (sky[1][b], block[1][b]),
                (corner_sky, corner_block),
            ] {
                let (cs, cb) = if cs == 0 && cb == 0 {
                    (center_sky, center_block)
                } else {
                    (cs, cb)
                };
                s_sum += u32::from(cs);
                b_sum += u32::from(cb);
            }
            let ao = if smooth >= 2 {
                2 * (u32::from(solid[1][1])
                    + u32::from(solid1)
                    + u32::from(solid2)
                    + u32::from(corner_solid))
            } else {
                0
            };
            VertexLight {
                sky: s_sum * 4,
                block: b_sum * 4,
                ao,
            }
        })
    }
}

/// The light on a block that is drawn on its own (a falling block). It blends the light of the
/// cells around it like the chunk mesh, but no block around it shades its corners: sand on a
/// floor and under a ceiling had none (`1.21.11-shots-tnt-falling/f00_states` and
/// `f03_light_cell_and_hidden`, oracle run 51201288844).
pub struct LoneBlockLight {
    /// Always air: the block sees none of its neighbours.
    padded: Box<[BlockState; PAD_VOLUME]>,
    sky: Box<[u8; PAD_VOLUME]>,
    block: Box<[u8; PAD_VOLUME]>,
}

/// What [`LoneBlockLight`] found: the light on each side of a block, twice: from the block's own
/// cell, and from the cell in front of it.
#[derive(Debug, Clone, Copy)]
pub struct SideLights([[VertexLight; 4]; 12]);

/// The light at one corner of a lone block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CornerLight {
    /// Light levels, 0 to 15.
    pub sky: f32,
    pub block: f32,
}

impl Default for LoneBlockLight {
    fn default() -> Self {
        Self {
            padded: boxed(AIR),
            sky: boxed(15),
            block: boxed(0),
        }
    }
}

impl LoneBlockLight {
    /// The pad coordinate the block's cell is copied to, and how far around it cells are read.
    const MIDDLE: i32 = 8;
    const REACH: i32 = 2;

    /// Reads the cells around `at` for a block of `state`. `smooth` is the terrain's setting.
    pub fn look(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        models: &ModelSetV774,
        state: BlockState,
        at: [i32; 3],
        smooth: u8,
    ) -> SideLights {
        let origin = at.map(|v| v.wrapping_sub(Self::MIDDLE));
        let near = Self::MIDDLE - Self::REACH..=Self::MIDDLE + Self::REACH;
        for y in near.clone() {
            for z in near.clone() {
                for x in near.clone() {
                    let [wx, wy, wz] = [
                        origin[0].wrapping_add(x),
                        origin[1].wrapping_add(y),
                        origin[2].wrapping_add(z),
                    ];
                    let i = y as usize * PAD_LAYER + z as usize * PAD + x as usize;
                    self.sky[i] = world.sky_light(wx, wy, wz).unwrap_or(15);
                    self.block[i] = world.block_light(wx, wy, wz).unwrap_or(0);
                }
            }
        }
        let cells = Cells {
            padded: &self.padded,
            sky: &self.sky,
            block: &self.block,
            registry,
            models,
            world,
            origin,
            fancy: true,
        };
        let own = Self::MIDDLE as usize * (PAD_LAYER + PAD + 1);
        let shaded = models.model(state).is_some_and(|m| m.ambient_occlusion);
        let smooth = if shaded && !models.emits(state) {
            smooth
        } else {
            0
        };
        if models.emissive(state) {
            return SideLights([[VertexLight::flat(15, 15); 4]; 12]);
        }
        SideLights(std::array::from_fn(|slot| {
            let (face, flush) = (slot / 2, slot % 2 == 1);
            let cell = if flush {
                own.wrapping_add_signed(FACE_OFFSETS[face])
            } else {
                own
            };
            cells.face_lights(cell, face, smooth)
        }))
    }
}

impl SideLights {
    /// The light at `corner` (0 to 1 over the cell) of a quad that faces `face` (up, down, north,
    /// south, east, west). `flush`: the quad lies on the side of the cell.
    pub fn at(&self, corner: [f32; 3], face: usize, flush: bool) -> CornerLight {
        let face = face.min(5);
        let units = corner
            .map(|v| (v.clamp(0.0, 1.0) * MODEL_UNITS as f32).round() as u16 + MODEL_BIAS as u16);
        let light = blend(&self.0[face * 2 + usize::from(flush)], face, &units);
        CornerLight {
            sky: light.sky as f32 / 16.0,
            block: light.block as f32 / 16.0,
        }
    }
}

pub struct MesherV774 {
    padded: Box<[BlockState; PAD_VOLUME]>,
    sky: Box<[u8; PAD_VOLUME]>,
    block: Box<[u8; PAD_VOLUME]>,
    lists: [[Vec<PackedVertex>; FACE_SLOTS]; 3],
    flood_stack: Vec<u16>,
    settings: TerrainSettings,
    tinter: Tinter,
}

impl Default for MesherV774 {
    fn default() -> Self {
        Self::new()
    }
}

impl MesherV774 {
    pub fn new() -> Self {
        Self::with_settings(TerrainSettings::default())
    }

    pub fn with_settings(settings: TerrainSettings) -> Self {
        Self {
            padded: vec![AIR; PAD_VOLUME]
                .into_boxed_slice()
                .try_into()
                .unwrap_or_else(|_| unreachable!()),
            sky: vec![15; PAD_VOLUME]
                .into_boxed_slice()
                .try_into()
                .unwrap_or_else(|_| unreachable!()),
            block: vec![0; PAD_VOLUME]
                .into_boxed_slice()
                .try_into()
                .unwrap_or_else(|_| unreachable!()),
            lists: std::array::from_fn(|_| std::array::from_fn(|_| Vec::new())),
            flood_stack: Vec::with_capacity(256),
            settings,
            tinter: Tinter::new(),
        }
    }

    pub fn set_settings(&mut self, settings: TerrainSettings) {
        self.settings = settings;
    }

    /// The Biome Blend option: the square of columns around a block whose colours are averaged
    /// reaches this many columns to each side (0 to 7).
    pub fn set_biome_blend(&mut self, radius: u8) {
        self.tinter.blend = usize::from(radius).min(MAX_BLEND);
    }

    pub fn mesh_section(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        models: &ModelSetV774,
        pos: SectionPos,
    ) -> SectionMesh {
        let Ok(section_idx) = usize::try_from(pos.y - world.dimension.min_section_y()) else {
            return SectionMesh::default();
        };
        if section_idx >= world.dimension.sections() {
            return SectionMesh::default();
        }
        let Some(center_col) = world.column(pos.x, pos.z) else {
            return SectionMesh::default();
        };
        let Some(center_sec) = center_col.sections.get(section_idx) else {
            return SectionMesh::default();
        };
        if matches!(center_sec, Section::Uniform(s) if registry.is_air(*s)) {
            return SectionMesh::default();
        }

        self.load_padded(world, pos, center_col, section_idx);
        for list in self.lists.iter_mut().flatten() {
            list.clear();
        }

        let connectivity = self.connectivity(models);
        self.tinter.begin(pos);
        let biome_tints = super::biome_tint::installed();
        let cells = Cells {
            padded: &self.padded,
            sky: &self.sky,
            block: &self.block,
            registry,
            models,
            world,
            origin: [pos.x * 16 - 1, pos.y * 16 - 1, pos.z * 16 - 1],
            fancy: self.settings.fancy,
        };
        let fancy = self.settings.fancy;
        let smooth = self.settings.smooth_lighting;

        // Corner lights of the block being meshed: per face, of its own cell and of the cell in
        // front. `known` marks the entries filled for that block.
        let mut lit = [[VertexLight::flat(0, 0); 4]; 12];

        for y in 0..SECTION_SIZE {
            for z in 0..SECTION_SIZE {
                let row = pad_index(0, y, z);
                for x in 0..SECTION_SIZE {
                    let i = row + x;
                    let state = cells.padded[i];
                    if registry.is_air(state) {
                        continue;
                    }
                    // A waterlogged block the mesh draws nothing for (a conduit) still has
                    // its water.
                    let modelled = models.model(state);
                    let Some(primary) = modelled.or_else(|| models.water_model(state)) else {
                        continue;
                    };
                    // A block with no face to show needs no model picked for it.
                    if primary.enclosed
                        && FACE_OFFSETS.iter().all(|&offset| {
                            models
                                .model(cells.padded[i.wrapping_add_signed(offset)])
                                .is_some_and(|neighbour| neighbour.occludes)
                        })
                    {
                        continue;
                    }
                    let at = [
                        pos.x * 16 + x as i32,
                        pos.y * 16 + y as i32,
                        pos.z * 16 + z as i32,
                    ];
                    // A chest whose lid swings as an entity is meshed without it.
                    let primary = if world.is_lidless(at) {
                        models.lidless_model(state).unwrap_or(primary)
                    } else {
                        primary
                    };
                    let origin = [x as u32, y as u32, z as u32];
                    let base = origin.map(|o| o * MODEL_UNITS);
                    let shift = models
                        .offset(registry, state, at)
                        .map(|blocks| (blocks * MODEL_UNITS as f32).round() as i32);
                    let mut known = 0u16;
                    let mut own = None;
                    // Whether the block is a light source, and whether it renders at full
                    // brightness; looked up for the first face that is drawn.
                    let mut source = None;

                    // A waterlogged block or a water plant is drawn with the water that fills its cell.
                    let placed = models.placed_models(state, at);
                    let single = placed.is_none().then_some(primary);
                    let water = modelled
                        .and(models.water_model(state))
                        .map(|model| (model, true));
                    let block = single.into_iter().chain(placed.into_iter().flatten());
                    for (model, water_overlay) in block.map(|model| (model, false)).chain(water) {
                        let pass = if !fancy && model.is_leaves {
                            PASS_OPAQUE
                        } else {
                            usize::from(model.pass)
                        };
                        let mut block_tint: Option<u8> = None;

                        if model.is_liquid {
                            if let Some(fluid) = models.fluid(state) {
                                let tint = if model.tint_kind == TintKind::None {
                                    0
                                } else {
                                    self.tinter
                                        .tint(model.tint_kind, world, biome_tints, [x, y, z])
                                };
                                emit_fluid(&cells, &mut self.lists[pass], i, fluid, base, tint);
                            }
                            continue;
                        }

                        for quad in models.quads(model) {
                            let cull = usize::from(quad.cull);
                            let neighbour =
                                (cull < 6).then(|| i.wrapping_add_signed(FACE_OFFSETS[cull]));
                            if let Some(n) = neighbour {
                                let n_state = cells.padded[n];
                                if water_overlay && models.holds_water(n_state) {
                                    continue;
                                }
                                if let Some(n_model) = models.model(n_state) {
                                    if n_model.occludes || (!fancy && n_model.is_leaves) {
                                        continue;
                                    }
                                    if model.is_liquid
                                        && n_model.is_liquid
                                        && same_block(registry, state, n_state)
                                    {
                                        continue;
                                    }
                                    if model.is_translucent && !model.is_liquid && n_state == state
                                    {
                                        continue;
                                    }
                                }
                            }

                            // A quad on the side of its cell is lit from the cell in front,
                            // every other one from its own.
                            let face =
                                usize::from(if cull < 6 { quad.cull } else { quad.normal }).min(5);
                            let flush = cull < 6 || on_cell_side(&quad.corners, face);
                            let cell = if flush {
                                i.wrapping_add_signed(FACE_OFFSETS[face])
                            } else {
                                i
                            };
                            let (emits, emissive) = *source.get_or_insert_with(|| {
                                (models.emits(state), models.emissive(state))
                            });
                            // Light sources are lit flat.
                            let smooth_lights = (model.ambient_occlusion && smooth > 0 && !emits)
                                .then(|| {
                                    let slot = face * 2 + usize::from(flush);
                                    if known & (1 << slot) == 0 {
                                        lit[slot] = cells.face_lights(cell, face, smooth);
                                        known |= 1 << slot;
                                    }
                                    slot
                                });
                            let flat = match smooth_lights {
                                Some(_) => VertexLight::flat(0, 0),
                                None if flush && !emissive => cells.flat_light(cell),
                                None => *own.get_or_insert_with(|| cells.flat_light(i)),
                            };
                            let tint = if quad.tint_index >= 0 {
                                *block_tint.get_or_insert_with(|| {
                                    self.tinter
                                        .tint(model.tint_kind, world, biome_tints, [x, y, z])
                                })
                            } else {
                                0
                            };
                            let slot = if quad.cull < 6 && quad.normal == quad.cull {
                                usize::from(quad.cull)
                            } else {
                                FACE_CROSS as usize
                            };
                            let list = &mut self.lists[pass][slot];
                            for (corner, uv) in quad.corners.iter().zip(&quad.uvs) {
                                let light = smooth_lights
                                    .map_or(flat, |slot| blend(&lit[slot], face, corner));
                                let place = |axis: usize| {
                                    let corner = base[axis] + u32::from(corner[axis]);
                                    if water_overlay {
                                        corner
                                    } else {
                                        corner.saturating_add_signed(shift[axis])
                                    }
                                };
                                list.push(PackedVertex::pack_model(ModelVertexFields {
                                    x: place(0),
                                    y: place(1),
                                    z: place(2),
                                    u: u32::from(uv[0]),
                                    v: u32::from(uv[1]),
                                    tile: u32::from(quad.tile),
                                    tint: u32::from(tint),
                                    shade: u32::from(quad.shade),
                                    sky: light.sky,
                                    block: light.block,
                                    ao: packed_occlusion(light.ao),
                                }));
                            }
                        }
                    }
                }
            }
        }

        self.finish(connectivity)
    }

    fn load_padded(
        &mut self,
        world: &World,
        pos: SectionPos,
        center_col: &Column,
        section_idx: usize,
    ) {
        let center_sec = &center_col.sections[section_idx];
        let (center_sky, center_layer) = world.sky_source(center_col, section_idx + 1);
        let center_block = &center_col.block_light[section_idx + 1];

        for y in 0..SECTION_SIZE {
            for z in 0..SECTION_SIZE {
                let dst = pad_index(0, y, z);
                for x in 0..SECTION_SIZE {
                    self.padded[dst + x] = center_sec.get(x, y, z);
                    self.sky[dst + x] = center_sky.get(x, center_layer.unwrap_or(y), z);
                    self.block[dst + x] = center_block.get(x, y, z);
                }
            }
        }

        let mut cols: [Option<&Column>; 9] = [None; 9];
        for dz in -1..=1i32 {
            for dx in -1..=1i32 {
                cols[((dz + 1) * 3 + dx + 1) as usize] = world.column(pos.x + dx, pos.z + dz);
            }
        }

        let side = |a: usize| match a {
            0 => (0usize, SECTION_SIZE - 1),
            a if a > SECTION_SIZE => (2, 0),
            a => (1, a - 1),
        };
        // The sky light of the three light sections the padded grid reaches, per column.
        let skies = cols.map(|col| {
            col.map(|col| {
                std::array::from_fn::<_, 3, _>(|i| world.sky_source(col, section_idx + i))
            })
        });

        let base_y = pos.y * SECTION_SIZE as i32;
        let min_y = world.dimension.min_y;
        let height = world.dimension.height;

        for py in 0..PAD {
            let wy = base_y + py as i32 - 1;
            let block_sec = wy
                .checked_sub(min_y)
                .and_then(|off| u32::try_from(off).ok())
                .filter(|&off| off < height)
                .map(|off| ((off / 16) as usize, (off & 15) as usize));
            let light_sec = world.dimension.light_section_index(wy);

            for pz in 0..PAD {
                let border_row = py == 0 || py == PAD - 1 || pz == 0 || pz == PAD - 1;
                let step = if border_row { 1 } else { PAD - 1 };
                let (cz, lz) = side(pz);

                for px in (0..PAD).step_by(step) {
                    let (cx, lx) = side(px);
                    let idx = py * PAD_LAYER + pz * PAD + px;
                    match cols[cz * 3 + cx] {
                        Some(col) => {
                            self.padded[idx] = match block_sec {
                                Some((sec_i, ly)) => {
                                    col.sections.get(sec_i).map_or(AIR, |s| s.get(lx, ly, lz))
                                }
                                None => AIR,
                            };
                            match light_sec {
                                Some((li, ly)) => {
                                    self.sky[idx] = skies[cz * 3 + cx]
                                        .and_then(|skies| {
                                            skies.get(li.checked_sub(section_idx)?).copied()
                                        })
                                        .map_or(15, |(l, layer)| {
                                            l.get(lx, layer.unwrap_or(ly), lz)
                                        });
                                    self.block[idx] =
                                        col.block_light.get(li).map_or(0, |l| l.get(lx, ly, lz));
                                }
                                None => {
                                    self.sky[idx] = 15;
                                    self.block[idx] = 0;
                                }
                            }
                        }
                        None => {
                            self.padded[idx] = AIR;
                            self.sky[idx] = 15;
                            self.block[idx] = 0;
                        }
                    }
                }
            }
        }
    }

    fn connectivity(&mut self, models: &ModelSetV774) -> Connectivity {
        let fancy = self.settings.fancy;
        let mut rows = [0u16; 256];
        let mut open_cells = 0u32;
        for y in 0..SECTION_SIZE {
            for z in 0..SECTION_SIZE {
                let base = pad_index(0, y, z);
                let mut row = 0u16;
                for (x, &state) in self.padded[base..base + SECTION_SIZE].iter().enumerate() {
                    let occludes = models
                        .model(state)
                        .is_some_and(|m| m.occludes || (!fancy && m.is_leaves));
                    if !occludes {
                        row |= 1 << x;
                    }
                }
                rows[y * SECTION_SIZE + z] = row;
                open_cells += row.count_ones();
            }
        }
        match open_cells {
            0 => Connectivity::CLOSED,
            4096 => Connectivity::OPEN,
            _ => Connectivity::from_open_rows(&rows, &mut self.flood_stack),
        }
    }

    fn finish(&self, connectivity: Connectivity) -> SectionMesh {
        let Some((vertices, counts, face_counts)) = pack_lists(&self.lists) else {
            return SectionMesh {
                connectivity,
                ..SectionMesh::default()
            };
        };
        let tints = self.tinter.palette;
        SectionMesh {
            bounds: vertex_bounds(&vertices),
            vertices,
            counts,
            face_counts,
            connectivity,
            tints,
            blocks: Vec::new(),
        }
    }
}

/// Weight of a cell in a fluid corner's height: nearly full cells pull the corner up hard.
fn add_corner_height(height: f32, sum: &mut f32, weight: &mut f32) {
    if height >= 0.8 {
        *sum += height * 10.0;
        *weight += 10.0;
    } else if height >= 0.0 {
        *sum += height;
        *weight += 1.0;
    }
}

const FLUID_FULL: f32 = 1.0;
const FLUID_SOURCE: f32 = 8.0 / 9.0;

/// Fluid surfaces: corner heights from the cell and its neighbours, the flowing texture turned
/// with the flow on sloped tops and on the sides, the still texture on flat tops and the bottom.
fn emit_fluid(
    cells: &Cells,
    lists: &mut [Vec<PackedVertex>; FACE_SLOTS],
    i: usize,
    fluid: Fluid,
    base: [u32; 3],
    tint: u8,
) {
    let at = |dx: isize, dy: isize, dz: isize| {
        i.wrapping_add_signed(dx + dz * PAD as isize + dy * PAD_LAYER as isize)
    };
    let same = |n: usize| {
        cells
            .models
            .fluid(cells.padded[n])
            .filter(|f| f.lava == fluid.lava)
    };
    let solid = |n: usize| cells.is_solid(cells.padded[n]);
    // -1 for a solid cell, which takes no part in the average.
    let height = |dx: isize, dz: isize| -> f32 {
        let n = at(dx, 0, dz);
        match same(n) {
            Some(_) if same(at(dx, 1, dz)).is_some() => FLUID_FULL,
            Some(f) => f.own_height(),
            None if solid(n) => -1.0,
            None => 0.0,
        }
    };
    let above_same = same(at(0, 1, 0)).is_some();
    let own = if above_same {
        FLUID_FULL
    } else {
        fluid.own_height()
    };
    let corner = |sx: isize, sz: isize| -> f32 {
        if above_same {
            return FLUID_FULL;
        }
        let side_x = height(sx, 0);
        let side_z = height(0, sz);
        if side_x >= FLUID_FULL || side_z >= FLUID_FULL {
            return FLUID_FULL;
        }
        let (mut sum, mut weight) = (0.0, 0.0);
        if side_x > 0.0 || side_z > 0.0 {
            let diagonal = height(sx, sz);
            if diagonal >= FLUID_FULL {
                return FLUID_FULL;
            }
            add_corner_height(diagonal, &mut sum, &mut weight);
        }
        add_corner_height(own, &mut sum, &mut weight);
        add_corner_height(side_x, &mut sum, &mut weight);
        add_corner_height(side_z, &mut sum, &mut weight);
        if weight == 0.0 { own } else { sum / weight }
    };
    let tops = [
        [corner(-1, -1), corner(-1, 1)],
        [corner(1, -1), corner(1, 1)],
    ];

    let mut flow = [0.0f32; 2];
    for (dx, dz) in [(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
        let n = at(dx, 0, dz);
        let diff = match same(n) {
            Some(f) => fluid.own_height() - f.own_height(),
            None if !solid(n) => match same(at(dx, -1, dz)) {
                Some(f) => fluid.own_height() - (f.own_height() - FLUID_SOURCE),
                None => continue,
            },
            None => continue,
        };
        flow[0] += dx as f32 * diff;
        flow[1] += dz as f32 * diff;
    }

    let [still, flowing] = cells.models.fluid_tiles(fluid.lava);
    let own_light = cells.flat_light(i);
    let above_light = cells.flat_light(at(0, 1, 0));
    let light = VertexLight {
        sky: own_light.sky.max(above_light.sky),
        block: own_light.block.max(above_light.block),
        ao: 0,
    };
    let unit = |h: f32| (h * MODEL_UNITS as f32).round() as u32;
    let push = |list: &mut Vec<PackedVertex>,
                [x, y, z]: [u32; 3],
                [u, v]: [f32; 2],
                tile: u16,
                shade: u32,
                light: VertexLight| {
        list.push(PackedVertex::pack_model(ModelVertexFields {
            x: base[0] + MODEL_BIAS + x,
            y: base[1] + MODEL_BIAS + y,
            z: base[2] + MODEL_BIAS + z,
            u: u32::from(crate::block_models::quantise_uv(u)),
            v: u32::from(crate::block_models::quantise_uv(v)),
            tile: u32::from(tile),
            tint: u32::from(tint),
            shade,
            sky: light.sky,
            block: light.block,
            ao: light.ao,
        }));
    };

    let top_visible =
        !above_same && !(solid(at(0, 1, 0)) && tops.iter().flatten().all(|&h| h >= FLUID_FULL));
    if top_visible {
        let moving = flow[0] != 0.0 || flow[1] != 0.0;
        let (tile, (sin, cos)) = if moving {
            (
                flowing,
                (flow[1].atan2(flow[0]) - std::f32::consts::FRAC_PI_2).sin_cos(),
            )
        } else {
            (still, (0.0, 1.0))
        };
        let scale = if moving { 4.0 } else { 8.0 };
        let corners = FACE_CORNERS[0];
        let mut quad = [([0u32; 3], [0.0f32; 2]); 4];
        for (slot, c) in quad.iter_mut().zip(corners) {
            let ox = if c[0] == 0 { -1.0 } else { 1.0 };
            let oz = if c[2] == 0 { -1.0 } else { 1.0 };
            let h = tops[c[0] as usize][c[2] as usize];
            *slot = (
                [c[0] * MODEL_UNITS, unit(h), c[2] * MODEL_UNITS],
                [
                    8.0 + scale * (ox * cos + oz * sin),
                    8.0 + scale * (oz * cos - ox * sin),
                ],
            );
        }
        let list = &mut lists[FACE_CROSS as usize];
        for (pos, uv) in quad {
            push(list, pos, uv, tile, 0, light);
        }
        // Seen from inside the fluid too.
        for (pos, uv) in quad.into_iter().rev() {
            push(list, pos, uv, tile, 0, light);
        }
    }

    let below = at(0, -1, 0);
    if same(below).is_none() && !solid(below) {
        let below_light = cells.flat_light(below);
        let list = &mut lists[1];
        for c in FACE_CORNERS[1] {
            push(
                list,
                [c[0] * MODEL_UNITS, 0, c[2] * MODEL_UNITS],
                [c[0] as f32 * 16.0, c[2] as f32 * 16.0],
                still,
                1,
                below_light,
            );
        }
    }

    for face in 2..6 {
        let n = i.wrapping_add_signed(FACE_OFFSETS[face]);
        if same(n).is_some() || solid(n) {
            continue;
        }
        let along = if face < 4 { 0 } else { 2 };
        let list = &mut lists[face];
        for c in FACE_CORNERS[face] {
            let h = if c[1] == 1 {
                tops[c[0] as usize][c[2] as usize]
            } else {
                0.0
            };
            push(
                list,
                [c[0] * MODEL_UNITS, unit(h), c[2] * MODEL_UNITS],
                [
                    c[along] as f32 * 8.0,
                    if c[1] == 1 { (1.0 - h) * 8.0 } else { 8.0 },
                ],
                flowing,
                face as u32,
                light,
            );
        }
    }
}

fn same_block(registry: &BlockRegistry, a: BlockState, b: BlockState) -> bool {
    match (registry.block(a), registry.block(b)) {
        (Some(ba), Some(bb)) => ba.short_name == bb.short_name,
        _ => a == b,
    }
}

pub fn mesh_column(
    mesher: &mut MesherV774,
    world: &World,
    registry: &BlockRegistry,
    models: &ModelSetV774,
    chunk_x: i32,
    chunk_z: i32,
) -> Vec<(SectionPos, SectionMesh)> {
    let min_sec = world.dimension.min_section_y();
    (0..world.dimension.sections())
        .filter_map(|idx| {
            let pos = SectionPos {
                x: chunk_x,
                y: min_sec + idx as i32,
                z: chunk_z,
            };
            let mesh = mesher.mesh_section(world, registry, models, pos);
            (!mesh.vertices.is_empty()).then_some((pos, mesh))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mako_protocol::Packet;
    use mako_protocol::codec::{write_i16, write_i32, write_i64, write_u8, write_var_int};
    use mako_protocol::v774::chunk::{ChunkData, LIGHT_ARRAY_BYTES};
    use mako_world_v774::Dimension;

    use crate::mesher::{PASS_CUTOUT, PASS_TRANSLUCENT};
    use crate::visibility::layout_position;

    use super::*;

    const SAMPLE_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:oak_leaves": {"states": [{"id": 2, "default": true}]},
        "minecraft:water": {"states": [{"id": 3, "default": true, "properties": {"level": "0"}}]}
    }"#;

    const CUBE_ALL: &str = r##"{
        "textures": {"particle": "#all"},
        "elements": [{
            "from": [0, 0, 0], "to": [16, 16, 16],
            "faces": {
                "down": {"texture": "#all", "cullface": "down"},
                "up": {"texture": "#all", "cullface": "up"},
                "north": {"texture": "#all", "cullface": "north"},
                "south": {"texture": "#all", "cullface": "south"},
                "west": {"texture": "#all", "cullface": "west"},
                "east": {"texture": "#all", "cullface": "east"}
            }
        }]
    }"##;

    fn sample_assets() -> HashMap<String, Vec<u8>> {
        let mut files = HashMap::new();
        let mut put = |k: &str, v: &str| {
            files.insert(k.to_string(), v.as_bytes().to_vec());
        };
        put("assets/minecraft/models/block/cube_all.json", CUBE_ALL);
        put(
            "assets/minecraft/blockstates/stone.json",
            r#"{"variants": {"": {"model": "minecraft:block/stone"}}}"#,
        );
        put(
            "assets/minecraft/models/block/stone.json",
            r#"{"parent": "minecraft:block/cube_all", "textures": {"all": "minecraft:block/stone"}}"#,
        );
        put(
            "assets/minecraft/blockstates/oak_leaves.json",
            r#"{"variants": {"": {"model": "minecraft:block/oak_leaves"}}}"#,
        );
        put(
            "assets/minecraft/models/block/oak_leaves.json",
            r##"{"parent": "minecraft:block/cube_all", "textures": {"all": "minecraft:block/oak_leaves"}}"##,
        );
        files
    }

    #[test]
    fn a_block_placed_where_the_server_sent_no_light_is_lit_by_the_sky() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        let packet = include_bytes!("../../../mako-world-v774/tests/data/chunk_sky_overworld.bin");
        world
            .load_chunk(&ChunkData::decode(packet).unwrap())
            .unwrap();
        assert!(world.set_block(4002, 200, 2, 1));
        let mesh = MesherV774::with_settings(TerrainSettings::default()).mesh_section(
            &world,
            &reg,
            &models,
            SectionPos {
                x: 250,
                y: 12,
                z: 0,
            },
        );
        let open_sky = VertexLight::flat(15, 0).sky;
        assert!(!mesh.vertices.is_empty());
        assert!(
            mesh.vertices
                .iter()
                .all(|v| v.unpack_model().sky == open_sky)
        );
    }

    fn empty_chunk(x: i32, z: i32, sky_fill: u8, block_fill: u8) -> ChunkData {
        let mut bytes = vec![0x2c];
        write_i32(&mut bytes, x);
        write_i32(&mut bytes, z);
        write_var_int(&mut bytes, 0);
        let mut data = Vec::new();
        for _ in 0..Dimension::OVERWORLD.sections() {
            write_i16(&mut data, 0);
            write_u8(&mut data, 0);
            write_var_int(&mut data, 0);
            write_u8(&mut data, 0);
            write_var_int(&mut data, 0);
        }
        write_var_int(&mut bytes, data.len() as i32);
        bytes.extend_from_slice(&data);
        write_var_int(&mut bytes, 0);

        let mask = 1i64 << 1;
        write_var_int(&mut bytes, 1);
        write_i64(&mut bytes, mask);
        write_var_int(&mut bytes, 1);
        write_i64(&mut bytes, mask);
        write_var_int(&mut bytes, 0);
        write_var_int(&mut bytes, 0);

        write_var_int(&mut bytes, 1);
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend(std::iter::repeat_n(
            (sky_fill << 4) | sky_fill,
            LIGHT_ARRAY_BYTES,
        ));

        write_var_int(&mut bytes, 1);
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend(std::iter::repeat_n(
            (block_fill << 4) | block_fill,
            LIGHT_ARRAY_BYTES,
        ));

        ChunkData::decode(&bytes).unwrap()
    }

    fn gradient_tints() -> &'static BiomeTints {
        let map: Vec<[u8; 3]> = (0..256 * 256)
            .map(|i| [(i % 256) as u8, (i / 256) as u8, 7])
            .collect();
        Box::leak(Box::new(BiomeTints::from_parts(
            [map.clone(), map.clone(), map],
            HashMap::new(),
        )))
    }

    #[test]
    fn a_full_palette_never_maps_a_tint_to_white() {
        let mut tinter = Tinter::new();
        for i in 0..PALETTE_SIZE as u32 - 1 {
            // Every colour is far from the pale one asked for below.
            tinter.intern(0x10_0000 + i);
        }
        assert_eq!(tinter.len, PALETTE_SIZE);
        let near_white = tinter.intern(0xF0_F0_F0);
        assert_ne!(near_white, 0);
        assert_eq!(tinter.intern(WHITE_TINT), 0);
    }

    #[test]
    fn grass_takes_the_biome_colour_and_fixed_tints_ignore_it() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 15, 0)).unwrap();
        let mut tinter = Tinter::new();
        tinter.begin(SectionPos { x: 0, y: -4, z: 0 });
        let tints = Some(gradient_tints());
        let grass = tinter.tint(TintKind::Grass, &world, tints, [3, 1, 4]);
        // Plains (no registry names here): the map at 0.8, 0.4: x = 50 (the float 0.8 is a hair above), y = 173.
        assert_eq!(tinter.palette[usize::from(grass)], 0x32_AD07);
        let birch = tinter.tint(TintKind::Birch, &world, tints, [3, 1, 4]);
        assert_eq!(tinter.palette[usize::from(birch)], BIRCH_TINT);
        assert_eq!(tinter.tint(TintKind::None, &world, tints, [0, 0, 0]), 0);
        // The same colour is one palette entry, and without colour maps the flat colour is used.
        assert_eq!(
            tinter.tint(TintKind::Grass, &world, tints, [9, 2, 9]),
            grass
        );
        let flat = tinter.tint(TintKind::Water, &world, None, [0, 0, 0]);
        assert_eq!(tinter.palette[usize::from(flat)], WATER_TINT);
    }

    #[test]
    fn a_blend_of_zero_reads_one_column_and_seven_stays_inside_the_scratch() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 15, 0)).unwrap();
        for blend in [0, 7] {
            let mut tinter = Tinter::new();
            tinter.blend = blend;
            tinter.begin(SectionPos { x: 0, y: -4, z: 0 });
            let grass = tinter.tint(TintKind::Grass, &world, Some(gradient_tints()), [0, 0, 0]);
            assert_eq!(tinter.palette[usize::from(grass)], 0x32_AD07);
        }
    }

    #[test]
    fn meshes_v774_blocks_culls_across_chunks_and_separates_passes() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 12, 5)).unwrap();
        world.load_chunk(&empty_chunk(1, 0, 15, 0)).unwrap();

        assert!(world.set_block(14, -64, 4, 1));
        assert!(world.set_block(15, -64, 4, 1));
        assert!(world.set_block(16, -64, 4, 1));
        assert!(world.set_block(2, -62, 2, 2));
        assert!(world.set_block(5, -62, 5, 3));

        let mut mesher = MesherV774::with_settings(TerrainSettings {
            smooth_lighting: 0,
            fancy: true,
            ..TerrainSettings::default()
        });
        let bottom = SectionPos { x: 0, y: -4, z: 0 };
        let mesh = mesher.mesh_section(&world, &reg, &models, bottom);
        assert_eq!(mesh.blocks.capacity(), 0);

        assert_eq!(mesh.counts[PASS_OPAQUE], 9 * 4);
        assert_eq!(mesh.counts[PASS_CUTOUT], 6 * 4);
        // A lone water source: the top from both sides, the bottom and four sides.
        assert_eq!(mesh.counts[PASS_TRANSLUCENT], 7 * 4);
        assert!(mesh.vertices.iter().all(|v| v.is_model()));
        assert!(mesh.connectivity.connects(0, 1));

        let counts = mesh.face_counts[PASS_OPAQUE];
        let slot = (0..FACE_SLOTS)
            .find(|&slot| counts[layout_position(PASS_OPAQUE, slot)] > 0)
            .unwrap();
        let start: u32 = counts[..layout_position(PASS_OPAQUE, slot)].iter().sum();
        let first = mesh.opaque()[start as usize].unpack_model();
        assert_eq!(first.sky, 12 * 16);
        assert_eq!(first.block, 5 * 16);

        let columns = mesh_column(&mut mesher, &world, &reg, &models, 0, 0);
        assert_eq!(columns.len(), 1);
        assert_eq!(columns[0].0, bottom);
    }

    const FLUID_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:water": {"states": [
            {"id": 2, "default": true, "properties": {"level": "0"}},
            {"id": 3, "properties": {"level": "3"}},
            {"id": 4, "properties": {"level": "8"}}
        ]}
    }"#;

    fn fluid_vertices(blocks: &[([i32; 3], u32)]) -> (ModelSetV774, Vec<ModelVertexFields>) {
        let reg = BlockRegistry::from_blocks_report(FLUID_REPORT).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 15, 0)).unwrap();
        for &([x, y, z], state) in blocks {
            assert!(world.set_block(x, y, z, state));
        }
        let mut mesher = MesherV774::with_settings(TerrainSettings {
            smooth_lighting: 0,
            fancy: true,
            ..TerrainSettings::default()
        });
        let mesh = mesher.mesh_section(&world, &reg, &models, SectionPos { x: 0, y: -4, z: 0 });
        let start = (mesh.counts[PASS_OPAQUE] + mesh.counts[PASS_CUTOUT]) as usize;
        let end = start + mesh.counts[PASS_TRANSLUCENT] as usize;
        let vertices = mesh.vertices[start..end]
            .iter()
            .map(|v| v.unpack_model())
            .collect();
        (models, vertices)
    }

    fn edge(cell: u32) -> u32 {
        cell * MODEL_UNITS + MODEL_BIAS
    }

    #[test]
    fn flowing_water_slopes_down_from_the_source_with_the_flow_tile() {
        let (models, vertices) = fluid_vertices(&[
            ([5, -63, 5], 1),
            ([6, -63, 5], 1),
            ([5, -62, 5], 2),
            ([6, -62, 5], 3),
        ]);
        let [_, flowing] = models.fluid_tiles(false);
        let tops: Vec<_> = vertices.iter().filter(|v| v.shade == 0).collect();
        assert!(tops.iter().all(|v| v.tile == u32::from(flowing)));
        let height = |x: u32| {
            tops.iter()
                .filter(|v| v.x == x)
                .map(|v| v.y - edge(2))
                .max()
                .unwrap()
        };
        let (source_side, flowing_side) = (height(edge(5)), height(edge(7)));
        assert!(flowing_side < source_side, "{flowing_side} {source_side}");
        assert!(source_side <= MODEL_UNITS * 8 / 9 + 1);
        let sides: Vec<_> = vertices.iter().filter(|v| v.shade >= 2).collect();
        assert!(!sides.is_empty());
        assert!(sides.iter().all(|v| v.tile == u32::from(flowing)));
    }

    #[test]
    fn falling_water_under_more_water_fills_its_cell() {
        let (_, vertices) = fluid_vertices(&[([5, -62, 5], 4), ([5, -61, 5], 2)]);
        let column: Vec<_> = vertices
            .iter()
            .filter(|v| v.shade >= 2 && v.y <= edge(3) && v.y >= edge(2))
            .collect();
        assert!(column.iter().any(|v| v.y == edge(3)));
        assert!(
            !vertices
                .iter()
                .any(|v| v.shade == 0 && v.y > edge(2) && v.y < edge(3))
        );
    }

    #[test]
    fn smooth_lighting_and_fast_leaves_work_on_v774_sections() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 10, 2)).unwrap();

        assert!(world.set_block(4, -63, 4, 2));
        assert!(world.set_block(5, -63, 4, 2));

        let mut mesher = MesherV774::with_settings(TerrainSettings {
            smooth_lighting: 2,
            fancy: false,
            ..TerrainSettings::default()
        });
        let mesh = mesher.mesh_section(&world, &reg, &models, SectionPos { x: 0, y: -4, z: 0 });
        assert_eq!(mesh.counts[PASS_OPAQUE], 10 * 4);
        assert_eq!(mesh.counts[PASS_CUTOUT], 0);
    }

    /// Occlusion, in tenths, at the four corners of the top of the floor block at local
    /// (5, 1, 5), keyed by which end of x and z each corner is on.
    fn floor_corners(floor: u32, walls: &[[i32; 3]]) -> HashMap<(bool, bool), u32> {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:glowstone": {"states": [{"id": 2, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let mut assets = sample_assets();
        assets.insert(
            "assets/minecraft/blockstates/glowstone.json".to_string(),
            br#"{"variants": {"": {"model": "minecraft:block/stone"}}}"#.to_vec(),
        );
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 15, 0)).unwrap();
        assert!(world.set_block(5, -63, 5, floor));
        for &[x, y, z] in walls {
            assert!(world.set_block(x, y, z, 1));
        }
        let mut mesher = MesherV774::with_settings(TerrainSettings {
            smooth_lighting: 2,
            fancy: true,
            ..TerrainSettings::default()
        });
        let mesh = mesher.mesh_section(&world, &reg, &models, SectionPos { x: 0, y: -4, z: 0 });
        mesh.vertices
            .iter()
            .map(|v| v.unpack_model())
            .filter(|v| v.shade == 0 && v.y == edge(2))
            .filter(|v| [edge(5), edge(6)].contains(&v.x) && [edge(5), edge(6)].contains(&v.z))
            .map(|v| ((v.x == edge(6), v.z == edge(6)), v.ao))
            .collect()
    }

    #[test]
    fn floor_corners_darken_beside_walls_in_fifths() {
        let corners = floor_corners(1, &[[4, -62, 5]]);
        assert_eq!(corners[&(false, false)], 2);
        assert_eq!(corners[&(false, true)], 2);
        assert_eq!(corners[&(true, false)], 0);
        assert_eq!(
            floor_corners(1, &[[4, -62, 5], [4, -62, 4]])[&(false, false)],
            4
        );
    }

    #[test]
    fn a_diagonal_is_dropped_only_behind_walls_that_go_on_upwards() {
        // Two low walls: the open diagonal is still sampled.
        let low = [[4, -62, 5], [5, -62, 4]];
        assert_eq!(floor_corners(1, &low)[&(false, false)], 4);
        // Walls two high hide it, and the east cell of the face stands in: open here.
        let tall = [[4, -62, 5], [5, -62, 4], [4, -61, 5], [5, -61, 4]];
        assert_eq!(floor_corners(1, &tall)[&(false, false)], 4);
        // With the east wall as one of the two, the stand-in is that wall.
        let east = [[6, -62, 5], [5, -62, 4], [6, -61, 5], [5, -61, 4]];
        assert_eq!(floor_corners(1, &east)[&(true, false)], 6);
    }

    #[test]
    fn a_lone_block_blends_the_light_but_has_no_corner_shading() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let assets = sample_assets();
        let models = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&empty_chunk(0, 0, 12, 0)).unwrap();
        for at in [[4, -62, 5], [4, -62, 4]] {
            assert!(world.set_block(at[0], at[1], at[2], 1));
        }
        let mut light = LoneBlockLight::default();
        let walled = light.look(&world, &reg, &models, 1, [5, -63, 5], 2);
        for x in [0.0, 0.5, 1.0] {
            let lit = walled.at([x, 1.0, 1.0], 0, true);
            assert_eq!((lit.sky, lit.block), (12.0, 0.0), "{x}");
        }
        // The section above the lit one is brighter: the light rises toward it.
        let edge = light.look(&world, &reg, &models, 1, [5, -49, 5], 2);
        let [low, middle, high] = [0.0, 0.5, 1.0].map(|y| edge.at([1.0, y, 0.5], 4, true).sky);
        assert!(low < middle && middle < high, "{low} {middle} {high}");
        let flat = light.look(&world, &reg, &models, 1, [5, -49, 5], 0);
        assert_eq!(flat.at([1.0, 1.0, 0.5], 4, true).sky, 12.0);
    }

    #[test]
    fn a_block_that_gives_light_has_no_corner_shading() {
        let corners = floor_corners(2, &[[4, -62, 5], [4, -62, 4]]);
        assert!(corners.values().all(|&ao| ao == 0), "{corners:?}");
    }

    /// Timing only: `cargo test -p mako-render --release mesh_speed -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing"]
    fn mesh_speed() {
        let report = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:dirt": {"states": [{"id": 2, "default": true}]},
            "minecraft:grass_block": {"states": [{"id": 3, "default": true}]},
            "minecraft:short_grass": {"states": [{"id": 4, "default": true}]},
            "minecraft:poppy": {"states": [{"id": 5, "default": true}]}
        }"#;
        let reg = BlockRegistry::from_blocks_report(report).unwrap();
        let mut files = sample_assets();
        for name in ["stone", "dirt", "grass_block"] {
            let model = format!(r#"{{"model": "minecraft:block/{name}""#);
            files.insert(
                format!("assets/minecraft/blockstates/{name}.json"),
                format!(
                    r#"{{"variants": {{"": [{model}}}, {model}, "y": 90}}, {model}, "y": 180}}, {model}, "y": 270}}]}}}}"#
                )
                .into_bytes(),
            );
            files.insert(
                format!("assets/minecraft/models/block/{name}.json"),
                format!(
                    r#"{{"parent": "minecraft:block/cube_all", "textures": {{"all": "minecraft:block/{name}"}}}}"#
                )
                .into_bytes(),
            );
        }
        let cross = r##"{"ambientocclusion": false, "textures": {"particle": "#cross"}, "elements": [
            {"from": [1, 0, 8], "to": [15, 16, 8], "faces": {"north": {"texture": "#cross"}, "south": {"texture": "#cross"}}},
            {"from": [8, 0, 1], "to": [8, 16, 15], "faces": {"west": {"texture": "#cross"}, "east": {"texture": "#cross"}}}]}"##;
        files.insert(
            "assets/minecraft/models/block/cross.json".into(),
            cross.into(),
        );
        for name in ["short_grass", "poppy"] {
            files.insert(
                format!("assets/minecraft/blockstates/{name}.json"),
                format!(r#"{{"variants": {{"": {{"model": "minecraft:block/{name}"}}}}}}"#)
                    .into_bytes(),
            );
            files.insert(
                format!("assets/minecraft/models/block/{name}.json"),
                format!(
                    r#"{{"parent": "minecraft:block/cross", "textures": {{"cross": "minecraft:block/{name}"}}}}"#
                )
                .into_bytes(),
            );
        }
        let models = ModelSetV774::build(&reg, &mut |p| files.get(p).cloned());
        let mut world = World::new(Dimension::OVERWORLD);
        for cx in -1..=1 {
            for cz in -1..=1 {
                world.load_chunk(&empty_chunk(cx, cz, 15, 0)).unwrap();
            }
        }
        // Solid stone under a grass plain with flowers: sections -4 and -3.
        for x in -16..32 {
            for z in -16..32 {
                for y in -64..-48 {
                    assert!(world.set_block(x, y, z, 1));
                }
                for y in -48..-44 {
                    assert!(world.set_block(x, y, z, 2));
                }
                assert!(world.set_block(x, -44, z, 3));
                let plant = match (x * 7 + z * 13).rem_euclid(9) {
                    0 | 1 => 4,
                    2 => 5,
                    _ => 0,
                };
                assert!(world.set_block(x, -43, z, plant));
            }
        }
        let mut mesher = MesherV774::with_settings(TerrainSettings::default());
        for (label, section) in [("stone", -4), ("grass plain", -3)] {
            let pos = SectionPos {
                x: 0,
                y: section,
                z: 0,
            };
            let rounds: Vec<f64> = (0..7)
                .map(|_| {
                    let start = std::time::Instant::now();
                    for _ in 0..3000 {
                        std::hint::black_box(mesher.mesh_section(&world, &reg, &models, pos));
                    }
                    start.elapsed().as_secs_f64() * 1e6 / 3000.0
                })
                .collect();
            let mut sorted = rounds.clone();
            sorted.sort_by(f64::total_cmp);
            println!(
                "mesh {label}: median {:.2} us, rounds {rounds:.2?}",
                sorted[3]
            );
        }
    }
}
