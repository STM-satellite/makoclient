use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use mako_protocol::codec::{write_i16, write_i64, write_u8, write_var_int};
use mako_protocol::v774::chunk::{ChunkData, LIGHT_ARRAY_BYTES, LightData, SECTION_BLOCKS};
use mako_world_v774::{AIR, BlockRegistry, BlockRenderClass, BlockState, Dimension, Section};

const DIRECT_BITS: u8 = 15;
const MAX_INDIRECT_PALETTE: usize = 256;
const HEIGHTMAP_WORLD_SURFACE: i32 = 1;
const HEIGHTMAP_MOTION_BLOCKING: i32 = 4;
const COLUMN_CELLS: usize = 256;
const FALLBACK_BEDROCK: BlockState = 85;
const FALLBACK_DIRT: BlockState = 10;
const FALLBACK_GRASS: BlockState = 9;
const FALLBACK_STONE: BlockState = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlatBlocks {
    pub bedrock: BlockState,
    pub dirt: BlockState,
    pub grass: BlockState,
    pub stone: BlockState,
}

impl Default for FlatBlocks {
    fn default() -> Self {
        Self {
            bedrock: FALLBACK_BEDROCK,
            dirt: FALLBACK_DIRT,
            grass: FALLBACK_GRASS,
            stone: FALLBACK_STONE,
        }
    }
}

impl FlatBlocks {
    pub fn from_registry(registry: &BlockRegistry) -> Self {
        let fallback = Self::default();
        let pick =
            |name: &str, fallback: BlockState| registry.default_state(name).unwrap_or(fallback);
        Self {
            bedrock: pick("minecraft:bedrock", fallback.bedrock),
            dirt: pick("minecraft:dirt", fallback.dirt),
            grass: pick("minecraft:grass_block", fallback.grass),
            stone: pick("minecraft:stone", fallback.stone),
        }
    }

    pub fn classic_layers(self) -> Vec<(BlockState, u32)> {
        vec![(self.bedrock, 1), (self.dirt, 2), (self.grass, 1)]
    }
}

pub struct FlatWorld {
    dimension: Dimension,
    layers: Vec<(BlockState, u32)>,
    chunks: HashMap<(i32, i32), Vec<Section>>,
    opacity: Option<LightOpacity>,
    lit: LitChunks,
}

impl FlatWorld {
    pub fn new(dimension: Dimension, layers: Vec<(BlockState, u32)>) -> Self {
        Self {
            dimension,
            layers,
            chunks: HashMap::new(),
            opacity: None,
            lit: LitChunks::default(),
        }
    }

    pub fn classic(blocks: FlatBlocks) -> Self {
        Self::new(Dimension::OVERWORLD, blocks.classic_layers())
    }

    pub fn dimension(&self) -> Dimension {
        self.dimension
    }

    pub fn surface_y(&self) -> i32 {
        let height: u32 = self.layers.iter().map(|&(_, n)| n).sum();
        self.dimension.min_y + height as i32
    }

    pub fn loaded_chunks(&self) -> usize {
        self.chunks.len()
    }

    fn generate(&self) -> Vec<Section> {
        let mut sections = Vec::with_capacity(self.dimension.sections());
        for section in 0..self.dimension.sections() {
            let base = self.dimension.min_y + (section as i32) * 16;
            let mut states = Box::new([AIR; SECTION_BLOCKS]);
            for local_y in 0..16usize {
                let state = self.layer_state(base + local_y as i32);
                let start = local_y << 8;
                states[start..start + 256].fill(state);
            }
            sections.push(Section::from_states(&states));
        }
        sections
    }

    fn layer_state(&self, y: i32) -> BlockState {
        let mut bottom = self.dimension.min_y;
        for &(state, count) in &self.layers {
            let top = bottom + count as i32;
            if y >= bottom && y < top {
                return state;
            }
            bottom = top;
        }
        AIR
    }

    fn column_mut(&mut self, cx: i32, cz: i32) -> &mut Vec<Section> {
        if !self.chunks.contains_key(&(cx, cz)) {
            let sections = self.generate();
            self.chunks.insert((cx, cz), sections);
        }
        self.chunks.entry((cx, cz)).or_default()
    }

    fn section_index(&self, y: i32) -> Option<usize> {
        let offset = u32::try_from(y.checked_sub(self.dimension.min_y)?).ok()?;
        (offset < self.dimension.height).then_some((offset / 16) as usize)
    }

    pub fn block(&mut self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        let index = self.section_index(y)?;
        let local_y = (y - self.dimension.min_y) as usize & 15;
        let column = self.column_mut(x >> 4, z >> 4);
        Some(
            column
                .get(index)?
                .get((x & 15) as usize, local_y, (z & 15) as usize),
        )
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> bool {
        let Some(index) = self.section_index(y) else {
            return false;
        };
        let local_y = (y - self.dimension.min_y) as usize & 15;
        self.lit.forget((x >> 4, z >> 4));
        let column = self.column_mut(x >> 4, z >> 4);
        match column.get_mut(index) {
            Some(section) => {
                section.set((x & 15) as usize, local_y, (z & 15) as usize, state);
                true
            }
            None => false,
        }
    }

    pub fn chunk_packet(&mut self, cx: i32, cz: i32) -> ChunkData {
        let dimension = self.dimension;
        let sections = self.column_mut(cx, cz).clone();
        let table = self.opacity.as_ref();
        encode_chunk(dimension, cx, cz, &sections, &|state| {
            opacity_of(table, &[], state)
        })
    }

    pub fn set_light_opacity(&mut self, opacity: LightOpacity) {
        self.opacity = Some(opacity);
    }

    /// Sky light in a cell, 0 to 15; above the world it is 15.
    pub fn sky_light(&mut self, x: i32, y: i32, z: i32) -> u8 {
        let Some(height) = self
            .section_index(y)
            .map(|_| (y - self.dimension.min_y) as usize)
        else {
            return if y < self.dimension.min_y { 0 } else { 15 };
        };
        self.column_mut(x >> 4, z >> 4);
        let table = self.opacity.as_ref();
        let sections = &self.chunks[&(x >> 4, z >> 4)];
        self.lit.level(x, height, z, sections, &|state| {
            opacity_of(table, &[], state)
        })
    }

    pub fn chunk_positions(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.chunks.keys().copied()
    }

    pub fn chunk_diff(&self, cx: i32, cz: i32) -> Option<Vec<(u8, Section)>> {
        let column = self.chunks.get(&(cx, cz))?;
        let pristine = self.generate();
        let mut sections = Vec::new();
        for (y, (actual, generated)) in column.iter().zip(pristine.iter()).enumerate() {
            if actual != generated {
                sections.push((y as u8, actual.clone()));
            }
        }
        Some(sections)
    }

    pub fn apply_chunk(&mut self, cx: i32, cz: i32, sections: &[(u8, Section)]) -> bool {
        if sections
            .iter()
            .any(|&(y, _)| usize::from(y) >= self.dimension.sections())
        {
            return false;
        }
        self.lit.forget((cx, cz));
        let column = self.column_mut(cx, cz);
        for &(y, ref section) in sections {
            column[usize::from(y)] = section.clone();
        }
        true
    }
}

fn bits_for(max_value: usize) -> u8 {
    (usize::BITS - max_value.leading_zeros()).max(1) as u8
}

fn pack_longs(bits: u8, values: impl Iterator<Item = u64>, entries: usize) -> Vec<i64> {
    let per_long = 64 / usize::from(bits);
    let mut values = values;
    (0..entries.div_ceil(per_long))
        .map(|_| {
            let mut long = 0u64;
            for slot in 0..per_long {
                let Some(value) = values.next() else { break };
                long |= value << (slot * usize::from(bits));
            }
            long as i64
        })
        .collect()
}

fn write_packed(out: &mut Vec<u8>, bits: u8, values: impl Iterator<Item = u64>, entries: usize) {
    for long in pack_longs(bits, values, entries) {
        write_i64(out, long);
    }
}
fn section_states(section: &Section) -> Box<[BlockState; SECTION_BLOCKS]> {
    let mut states = Box::new([AIR; SECTION_BLOCKS]);
    for y in 0..16 {
        for z in 0..16 {
            for x in 0..16 {
                states[(y << 8) | (z << 4) | x] = section.get(x, y, z);
            }
        }
    }
    states
}

fn write_block_container(out: &mut Vec<u8>, section: &Section) -> i16 {
    if let Section::Uniform(state) = section {
        write_u8(out, 0);
        write_var_int(out, *state as i32);
        return if *state == AIR {
            0
        } else {
            SECTION_BLOCKS as i16
        };
    }
    let states = section_states(section);
    let non_air = states.iter().filter(|&&s| s != AIR).count() as i16;
    let mut palette: Vec<BlockState> = Vec::new();
    let mut lookup: HashMap<BlockState, u64> = HashMap::new();
    let mut overflow = false;
    for &state in states.iter() {
        if let Entry::Vacant(slot) = lookup.entry(state) {
            if palette.len() == MAX_INDIRECT_PALETTE {
                overflow = true;
                break;
            }
            slot.insert(palette.len() as u64);
            palette.push(state);
        }
    }
    if overflow {
        write_u8(out, DIRECT_BITS);
        write_packed(
            out,
            DIRECT_BITS,
            states.iter().map(|&s| u64::from(s)),
            SECTION_BLOCKS,
        );
    } else {
        let bits = bits_for(palette.len() - 1).max(4);
        write_u8(out, bits);
        write_var_int(out, palette.len() as i32);
        for &state in &palette {
            write_var_int(out, state as i32);
        }
        write_packed(out, bits, states.iter().map(|s| lookup[s]), SECTION_BLOCKS);
    }
    non_air
}

fn column_tops(dimension: Dimension, sections: &[Section]) -> [i32; COLUMN_CELLS] {
    let mut tops = [i32::MIN; COLUMN_CELLS];
    for (index, section) in sections.iter().enumerate().rev() {
        let base = dimension.min_y + (index as i32) * 16;
        if matches!(section, Section::Uniform(AIR)) {
            continue;
        }
        for z in 0..16 {
            for x in 0..16 {
                let cell = (z << 4) | x;
                if tops[cell] != i32::MIN {
                    continue;
                }
                for y in (0..16).rev() {
                    if section.get(x, y, z) != AIR {
                        tops[cell] = base + y as i32;
                        break;
                    }
                }
            }
        }
    }
    tops
}

fn heightmap(dimension: Dimension, tops: &[i32; COLUMN_CELLS]) -> Vec<i64> {
    pack_longs(
        bits_for(dimension.height as usize),
        tops.iter().map(|&top| {
            if top == i32::MIN {
                0
            } else {
                (top + 1 - dimension.min_y) as u64
            }
        }),
        COLUMN_CELLS,
    )
}
/// How much sky light a block state takes away, from 0 (air) to 15 (solid).
pub type LightOpacity = Arc<[u8]>;

/// Opacity per block state: air and cutout blocks (plants, glass, torches)
/// let sky light through, leaves, liquids and translucent blocks take one
/// level per block as the Minecraft Wiki describes, everything else stops it.
pub fn light_opacity(registry: &BlockRegistry) -> LightOpacity {
    (0..registry.state_count() as BlockState)
        .map(|state| match registry.render_class(state) {
            BlockRenderClass::Air => 0,
            BlockRenderClass::Cutout => {
                if registry
                    .short_name(state)
                    .is_some_and(|name| name.ends_with("_leaves"))
                {
                    1
                } else {
                    0
                }
            }
            BlockRenderClass::Liquid | BlockRenderClass::Translucent => 1,
            BlockRenderClass::Opaque => 15,
        })
        .collect()
}

pub(super) fn opacity_of(
    table: Option<&LightOpacity>,
    extra: &[BlockState],
    state: BlockState,
) -> u8 {
    match table.and_then(|table| table.get(state as usize)) {
        Some(&opacity) => opacity,
        None if state == AIR => 0,
        None if extra.contains(&state) => 1,
        None => 15,
    }
}

/// Sky light of chunks already asked about, so that a block change is all that costs another run.
#[derive(Debug, Default)]
pub(super) struct LitChunks(HashMap<(i32, i32), Vec<Vec<u8>>>);

const LIT_CHUNKS: usize = 256;

impl LitChunks {
    pub(super) fn forget(&mut self, chunk: (i32, i32)) {
        self.0.remove(&chunk);
    }

    /// The level `height` blocks above the bottom of the world.
    pub(super) fn level(
        &mut self,
        x: i32,
        height: usize,
        z: i32,
        sections: &[Section],
        opacity: &dyn Fn(BlockState) -> u8,
    ) -> u8 {
        let key = (x >> 4, z >> 4);
        if self.0.len() >= LIT_CHUNKS && !self.0.contains_key(&key) {
            self.0.clear();
        }
        let lit = self
            .0
            .entry(key)
            .or_insert_with(|| sky_arrays(sections, opacity));
        let cell = (height & 15) << 8 | ((z & 15) << 4 | (x & 15)) as usize;
        lit.get(height >> 4)
            .and_then(|section| section.get(cell / 2))
            .map_or(15, |&pair| pair >> (cell % 2 * 4) & 15)
    }
}

/// Sky light: straight down each column, then sideways and up into what that left darker, within
/// the chunk (a neighbouring chunk's light does not come over the border).
fn sky_arrays(sections: &[Section], opacity: &dyn Fn(BlockState) -> u8) -> Vec<Vec<u8>> {
    let height = sections.len() * 16;
    let mut levels = vec![0u8; height * 256];
    let mut shaded_below = 0;
    for z in 0..16usize {
        for x in 0..16usize {
            let mut level = 15u8;
            'column: for (index, section) in sections.iter().enumerate().rev() {
                let all_air = matches!(section, Section::Uniform(AIR));
                for y in (0..16usize).rev() {
                    if !all_air {
                        level = level.saturating_sub(opacity(section.get(x, y, z)));
                        if level < 15 {
                            shaded_below = shaded_below.max(index * 16 + y + 1);
                        }
                    }
                    if level == 0 {
                        break 'column;
                    }
                    levels[((index * 16 + y) << 8) | (z << 4) | x] = level;
                }
            }
        }
    }
    spread(sections, opacity, &mut levels, shaded_below);
    levels
        .as_chunks::<SECTION_BLOCKS>()
        .0
        .iter()
        .map(|cells| {
            let pairs = cells.as_chunks::<2>().0;
            pairs.iter().map(|[low, high]| low | high << 4).collect()
        })
        .collect()
}

/// Lets light flow from each cell below `top` into darker neighbours, one level lost per block.
fn spread(sections: &[Section], opacity: &dyn Fn(BlockState) -> u8, levels: &mut [u8], top: usize) {
    let mut queue: Vec<usize> = (0..(top * 256).min(levels.len()))
        .filter(|&cell| levels[cell] > 1)
        .collect();
    while let Some(cell) = queue.pop() {
        let level = levels[cell];
        let (x, z, y) = (cell & 15, (cell >> 4) & 15, cell >> 8);
        let next = [
            (x > 0).then(|| cell - 1),
            (x < 15).then(|| cell + 1),
            (z > 0).then(|| cell - 16),
            (z < 15).then(|| cell + 16),
            (y > 0).then(|| cell - 256),
            (cell + 256 < levels.len()).then(|| cell + 256),
        ];
        for next in next.into_iter().flatten() {
            if levels[next] + 1 >= level {
                continue;
            }
            let state = sections[next >> 12].get(next & 15, (next >> 8) & 15, (next >> 4) & 15);
            let reaches = level.saturating_sub(opacity(state).max(1));
            if reaches > levels[next] {
                levels[next] = reaches;
                queue.push(next);
            }
        }
    }
}

fn light_data(dimension: Dimension, mut sky: Vec<Vec<u8>>) -> LightData {
    let light_sections = dimension.light_sections();
    let all_bits = if light_sections >= 64 {
        -1
    } else {
        ((1u64 << light_sections) - 1) as i64
    };
    let sky_mask = all_bits & !1;
    sky.push(vec![0xff; LIGHT_ARRAY_BYTES]);
    LightData {
        sky_mask: vec![sky_mask],
        block_mask: vec![0],
        empty_sky_mask: vec![1],
        empty_block_mask: vec![all_bits],
        sky,
        block: Vec::new(),
    }
}

#[allow(clippy::large_enum_variant)] // one world per server, boxing buys nothing
pub enum ServerWorld {
    Flat(FlatWorld),
    Generated(super::terrain::TerrainWorld),
}

impl ServerWorld {
    pub fn flat(dimension: Dimension, blocks: FlatBlocks) -> Self {
        Self::Flat(FlatWorld::new(dimension, blocks.classic_layers()))
    }

    pub fn generated(
        dimension: Dimension,
        blocks: super::terrain::TerrainBlocks,
        seed: i64,
    ) -> Self {
        Self::Generated(super::terrain::TerrainWorld::new(dimension, blocks, seed))
    }

    /// A generated world of the current generator.
    pub fn generated_current(dimension: Dimension, registry: &BlockRegistry, seed: i64) -> Self {
        Self::Generated(super::terrain::TerrainWorld::current(
            dimension, registry, seed,
        ))
    }

    pub fn is_flat(&self) -> bool {
        matches!(self, Self::Flat(_))
    }

    /// Fresh sky light for one chunk column, sent after a block change.
    pub fn light_update(
        &mut self,
        cx: i32,
        cz: i32,
    ) -> mako_protocol::v774::play::clientbound::UpdateLight {
        let chunk = self.chunk_packet(cx, cz);
        mako_protocol::v774::play::clientbound::UpdateLight {
            chunk_x: cx,
            chunk_z: cz,
            light: chunk.light,
        }
    }

    pub fn set_light_opacity(&mut self, opacity: LightOpacity) {
        match self {
            Self::Flat(world) => world.set_light_opacity(opacity),
            Self::Generated(world) => world.set_light_opacity(opacity),
        }
    }

    pub fn dimension(&self) -> Dimension {
        match self {
            Self::Flat(world) => world.dimension(),
            Self::Generated(world) => world.dimension(),
        }
    }

    /// Whether what falls on this column is rain: deserts and savannas stay dry and cold
    /// biomes get snow.
    pub fn rains_at(&self, x: i32, z: i32) -> bool {
        let Self::Generated(world) = self else {
            return true;
        };
        super::registries::BIOME_NAMES
            .get(usize::from(world.biome_at(x, z)))
            .is_none_or(|name| {
                !["desert", "savanna", "badlands", "snowy", "frozen"]
                    .iter()
                    .any(|dry| name.contains(dry))
            })
    }

    pub fn surface_y(&self) -> i32 {
        match self {
            Self::Flat(world) => world.surface_y(),
            Self::Generated(world) => world.surface_y(),
        }
    }

    /// Where players appear: feet position in the middle of the spawn block.
    pub fn spawn_point(&self) -> [f64; 3] {
        let (x, y, z) = match self {
            Self::Flat(world) => (0, world.surface_y(), 0),
            Self::Generated(world) => world.spawn_block(),
        };
        [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5]
    }

    pub fn loaded_chunks(&self) -> usize {
        match self {
            Self::Flat(world) => world.loaded_chunks(),
            Self::Generated(world) => world.loaded_chunks(),
        }
    }

    pub fn block(&mut self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        match self {
            Self::Flat(world) => world.block(x, y, z),
            Self::Generated(world) => world.block(x, y, z),
        }
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> bool {
        match self {
            Self::Flat(world) => world.set_block(x, y, z, state),
            Self::Generated(world) => world.set_block(x, y, z, state),
        }
    }

    pub fn sky_light(&mut self, x: i32, y: i32, z: i32) -> u8 {
        match self {
            Self::Flat(world) => world.sky_light(x, y, z),
            Self::Generated(world) => world.sky_light(x, y, z),
        }
    }

    pub fn chunk_packet(&mut self, cx: i32, cz: i32) -> ChunkData {
        match self {
            Self::Flat(world) => world.chunk_packet(cx, cz),
            Self::Generated(world) => world.chunk_packet(cx, cz),
        }
    }

    pub fn chunk_positions(&self) -> Vec<(i32, i32)> {
        match self {
            Self::Flat(world) => world.chunk_positions().collect(),
            Self::Generated(world) => world.chunk_positions().collect(),
        }
    }

    pub fn chunk_diff(&self, cx: i32, cz: i32) -> Option<Vec<(u8, Section)>> {
        match self {
            Self::Flat(world) => world.chunk_diff(cx, cz),
            Self::Generated(world) => world.chunk_diff(cx, cz),
        }
    }

    pub fn apply_chunk(&mut self, cx: i32, cz: i32, sections: &[(u8, Section)]) -> bool {
        match self {
            Self::Flat(world) => world.apply_chunk(cx, cz, sections),
            Self::Generated(world) => world.apply_chunk(cx, cz, sections),
        }
    }
}

pub fn encode_chunk(
    dimension: Dimension,
    cx: i32,
    cz: i32,
    sections: &[Section],
    opacity: &dyn Fn(BlockState) -> u8,
) -> ChunkData {
    encode_chunk_biomes(dimension, cx, cz, sections, opacity, &|_, _| 0)
}

/// Biome container of one section: `biome_at(cell x, cell z)` gives the biome (registry index) of
/// each 4 x 4 column cell (cell = block / 4, absolute); a section with one biome writes a single
/// value.
fn write_biome_container(out: &mut Vec<u8>, cx: i32, cz: i32, biome_at: &dyn Fn(i32, i32) -> u8) {
    let mut columns = [0u8; 16];
    for cell_z in 0..4 {
        for cell_x in 0..4 {
            columns[cell_z * 4 + cell_x] = biome_at(cx * 4 + cell_x as i32, cz * 4 + cell_z as i32);
        }
    }
    let mut palette: Vec<u8> = Vec::new();
    for &biome in &columns {
        if !palette.contains(&biome) {
            palette.push(biome);
        }
    }
    if palette.len() == 1 {
        write_u8(out, 0);
        write_var_int(out, i32::from(palette[0]));
        return;
    }
    let bits = bits_for(palette.len() - 1);
    write_u8(out, bits);
    write_var_int(out, palette.len() as i32);
    for &biome in &palette {
        write_var_int(out, i32::from(biome));
    }
    // 64 cells, y slowest, then z, then x; the biome is the same at every height.
    let index = |column: usize| {
        palette
            .iter()
            .position(|&b| b == columns[column])
            .unwrap_or(0) as u64
    };
    write_packed(out, bits, (0..64).map(|cell| index(cell & 15)), 64);
}

pub fn encode_chunk_biomes(
    dimension: Dimension,
    cx: i32,
    cz: i32,
    sections: &[Section],
    opacity: &dyn Fn(BlockState) -> u8,
    biome_at: &dyn Fn(i32, i32) -> u8,
) -> ChunkData {
    let mut data = Vec::new();
    for section in sections {
        let mut blocks = Vec::new();
        let non_air = write_block_container(&mut blocks, section);
        write_i16(&mut data, non_air);
        data.extend_from_slice(&blocks);
        write_biome_container(&mut data, cx, cz, biome_at);
    }
    let tops = column_tops(dimension, sections);
    let surface = heightmap(dimension, &tops);
    ChunkData {
        x: cx,
        z: cz,
        heightmaps: vec![
            (HEIGHTMAP_WORLD_SURFACE, surface.clone()),
            (HEIGHTMAP_MOTION_BLOCKING, surface),
        ],
        data,
        block_entities: Vec::new(),
        light: light_data(dimension, sky_arrays(sections, opacity)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world_v774::World;

    fn flat() -> FlatWorld {
        FlatWorld::classic(FlatBlocks::default())
    }

    #[test]
    fn surface_is_four_above_the_bottom() {
        assert_eq!(flat().surface_y(), -60);
    }

    #[test]
    fn layers_match_the_classic_preset() {
        let blocks = FlatBlocks::default();
        let mut world = flat();
        assert_eq!(world.block(3, -64, 5), Some(blocks.bedrock));
        assert_eq!(world.block(3, -63, 5), Some(blocks.dirt));
        assert_eq!(world.block(3, -62, 5), Some(blocks.dirt));
        assert_eq!(world.block(3, -61, 5), Some(blocks.grass));
        assert_eq!(world.block(3, -60, 5), Some(AIR));
        assert_eq!(world.block(3, 320, 5), None);
        assert_eq!(world.block(-17, -61, -1), Some(blocks.grass));
    }

    #[test]
    fn set_block_changes_only_that_block() {
        let blocks = FlatBlocks::default();
        let mut world = flat();
        assert!(world.set_block(1, -61, 1, AIR));
        assert_eq!(world.block(1, -61, 1), Some(AIR));
        assert_eq!(world.block(2, -61, 1), Some(blocks.grass));
        assert!(!world.set_block(1, 400, 1, AIR));
    }

    fn sky_at(arrays: &[Vec<u8>], section: usize, x: usize, y: usize, z: usize) -> u8 {
        let i = (y << 8) | (z << 4) | x;
        (arrays[section][i >> 1] >> ((i & 1) * 4)) & 15
    }

    #[test]
    fn sky_light_passes_plants_and_dims_through_water_and_leaves() {
        const STONE: BlockState = 1;
        const FLOWER: BlockState = 2;
        const WATER: BlockState = 3;
        const LEAVES: BlockState = 4;
        let opacity = |state: BlockState| match state {
            AIR | FLOWER => 0,
            WATER | LEAVES => 1,
            _ => 15,
        };
        let mut section = Section::Uniform(AIR);
        section.set(0, 4, 0, STONE);
        section.set(0, 5, 0, FLOWER);
        section.set(1, 4, 0, STONE);
        for y in 5..8 {
            section.set(1, y, 0, WATER);
        }
        section.set(2, 4, 0, STONE);
        section.set(2, 9, 0, LEAVES);
        let arrays = sky_arrays(&[section], &opacity);
        assert_eq!(
            sky_at(&arrays, 0, 0, 5, 0),
            15,
            "a flower lets the sun through"
        );
        assert_eq!(sky_at(&arrays, 0, 0, 4, 0), 0);
        assert_eq!(sky_at(&arrays, 0, 1, 7, 0), 14);
        assert_eq!(
            sky_at(&arrays, 0, 1, 5, 0),
            14,
            "light comes into the water from the air beside it"
        );
        assert_eq!(sky_at(&arrays, 0, 2, 8, 0), 14, "under leaves");
        assert_eq!(sky_at(&arrays, 0, 2, 5, 0), 14);
        assert_eq!(
            sky_at(&arrays, 0, 3, 0, 0),
            15,
            "an empty column is lit to the bottom"
        );
    }

    #[test]
    fn sky_light_spreads_under_a_roof_one_level_a_block() {
        const STONE: BlockState = 1;
        let opacity = |state: BlockState| if state == AIR { 0 } else { 15 };
        let mut section = Section::Uniform(AIR);
        for x in 0..16 {
            for z in 0..16 {
                section.set(x, 0, z, STONE);
                if x > 0 {
                    section.set(x, 3, z, STONE);
                }
            }
        }
        let arrays = sky_arrays(&[section], &opacity);
        assert_eq!(sky_at(&arrays, 0, 0, 1, 8), 15);
        assert_eq!(sky_at(&arrays, 0, 1, 1, 8), 14);
        assert_eq!(sky_at(&arrays, 0, 9, 2, 8), 6);
        assert_eq!(sky_at(&arrays, 0, 15, 1, 8), 0);
        assert_eq!(sky_at(&arrays, 0, 9, 4, 8), 15, "above the roof");
    }

    #[test]
    fn light_opacity_follows_the_render_class() {
        let registry = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:poppy": {"states": [{"id": 2, "default": true}]},
            "minecraft:water": {"states": [{"id": 3, "default": true}]},
            "minecraft:oak_leaves": {"states": [{"id": 4, "default": true}]},
            "minecraft:ice": {"states": [{"id": 5, "default": true}]}
        }"#,
        )
        .unwrap();
        assert_eq!(&*light_opacity(&registry), &[0, 15, 0, 1, 1, 1]);
    }

    #[test]
    fn chunk_packet_loads_into_the_client_world() {
        let blocks = FlatBlocks::default();
        let mut server = flat();
        let packet = server.chunk_packet(2, -3);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        assert_eq!(client.block(32, -64, -48), Some(blocks.bedrock));
        assert_eq!(client.block(40, -62, -40), Some(blocks.dirt));
        assert_eq!(client.block(47, -61, -33), Some(blocks.grass));
        assert_eq!(client.block(40, -60, -40), Some(AIR));
        assert_eq!(client.block(40, 300, -40), Some(AIR));
    }

    #[test]
    fn chunk_packet_carries_edited_blocks() {
        let mut server = flat();
        assert!(server.set_block(0, -61, 0, 1234));
        let packet = server.chunk_packet(0, 0);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        assert_eq!(client.block(0, -61, 0), Some(1234));
        assert_eq!(client.block(1, -61, 0), Some(FlatBlocks::default().grass));
    }

    #[test]
    fn many_distinct_states_use_the_direct_palette() {
        let mut server = flat();
        for i in 0..300u32 {
            let x = (i % 16) as i32;
            let z = ((i / 16) % 16) as i32;
            let y = -64 + (i / 256) as i32;
            assert!(server.set_block(x, y, z, 100 + i));
        }
        let packet = server.chunk_packet(0, 0);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        for i in 0..300u32 {
            let x = (i % 16) as i32;
            let z = ((i / 16) % 16) as i32;
            let y = -64 + (i / 256) as i32;
            assert_eq!(client.block(x, y, z), Some(100 + i));
        }
    }

    #[test]
    fn light_is_full_above_the_surface_and_dark_below() {
        let mut server = flat();
        let packet = server.chunk_packet(0, 0);
        let mut client = World::new(Dimension::OVERWORLD);
        client.load_chunk(&packet).unwrap();
        assert_eq!(client.sky_light(5, -60, 5), Some(15));
        assert_eq!(client.sky_light(5, 100, 5), Some(15));
        assert_eq!(client.sky_light(5, -62, 5), Some(0));
        assert_eq!(client.sky_light(5, 330, 5), Some(15));
    }

    #[test]
    fn heightmap_marks_the_first_free_block() {
        let mut server = flat();
        let packet = server.chunk_packet(0, 0);
        assert_eq!(packet.heightmaps.len(), 2);
        let (_, longs) = &packet.heightmaps[1];
        assert_eq!(longs.len(), 37);
        assert_eq!(longs[0] & 0x1ff, 4);
        assert_eq!((longs[0] >> 9) & 0x1ff, 4);
    }
}
