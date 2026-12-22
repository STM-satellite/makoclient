use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use mako_protocol::v774::chunk::{ChunkData, SECTION_BLOCKS};
use mako_world_v774::{AIR, BlockRegistry, BlockState, Dimension, Section};

use super::registries::BIOME_NAMES;
use super::terrain_v2::V2;
use super::world::{LightOpacity, LitChunks, encode_chunk_biomes, opacity_of};

pub const SEA_LEVEL: i32 = 62;
const STONE_LINE: i32 = 90;
/// Lakes: one candidate per cell of this many blocks, one cell in `LAKE_ONE_IN` has a lake.
const LAKE_CELL: i32 = 48;
const LAKE_ONE_IN: u32 = 3;
const LAKE_MIN_RADIUS: i32 = 5;
const LAKE_MAX_RADIUS: i32 = 10;
/// A lake needs its rim this far above the sea (so it is no coast) and no steeper than this.
const LAKE_MIN_LEVEL: i32 = SEA_LEVEL + 4;
const LAKE_MAX_RIM_SPREAD: i32 = 6;
const LAKE_DEPTH: i32 = 3;
/// Peaks from here are covered in snow (a snow block on top of the stone).
const SNOW_LINE: i32 = 92;
const BEACH_LINE: i32 = SEA_LEVEL + 2;
const BASE_HEIGHT: f64 = 66.0;
const CONTINENT_SCALE: f64 = 160.0;
const CONTINENT_AMPLITUDE: f64 = 26.0;
const DETAIL_SCALE: f64 = 24.0;
const DETAIL_AMPLITUDE: f64 = 5.0;
const PATCH_SCALE: f64 = 14.0;
const PATCH_GRAVEL: f64 = 0.45;
const BEDROCK_LAYERS: i32 = 5;
const TREE_MARGIN: i32 = 2;
const TREE_SPACING: i32 = 5;
/// Of 1000 dry grass columns: this many get short grass, then this many more a flower.
const GRASS_PER_MILLE: u32 = 130;
const FLOWER_PER_MILLE: u32 = 18;
const ORE_DEPTH: i32 = 4;
const FALLBACK_BEDROCK: BlockState = 85;
const FALLBACK_DIRT: BlockState = 10;
const FALLBACK_GRASS: BlockState = 9;
const FALLBACK_STONE: BlockState = 1;
const FALLBACK_SAND: BlockState = 12;

fn mix64(mut h: u64) -> u64 {
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

struct Noise {
    salt: u64,
}

impl Noise {
    fn new(seed: u64, layer: u64) -> Self {
        Self {
            salt: mix64(seed ^ layer.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
        }
    }

    fn lattice(&self, x: i32, z: i32) -> f64 {
        let h = mix64(
            self.salt ^ (x as u64).wrapping_mul(0x85EB_CA77) ^ (z as u64).wrapping_mul(0xC2B2_AE3D),
        );
        (h >> 11) as f64 / 9_007_199_254_740_992.0
    }

    fn at(&self, x: f64, z: f64) -> f64 {
        let xf = x.floor();
        let zf = z.floor();
        let (xi, zi) = (xf as i32, zf as i32);
        let (fx, fz) = (x - xf, z - zf);
        let ux = fx * fx * (3.0 - 2.0 * fx);
        let uz = fz * fz * (3.0 - 2.0 * fz);
        let a = self.lattice(xi, zi);
        let b = self.lattice(xi + 1, zi);
        let c = self.lattice(xi, zi + 1);
        let d = self.lattice(xi + 1, zi + 1);
        let top = a + (b - a) * ux;
        let bottom = c + (d - c) * ux;
        (top + (bottom - top) * uz) * 2.0 - 1.0
    }

    fn fbm(&self, x: f64, z: f64, octaves: u32) -> f64 {
        let (mut amplitude, mut frequency, mut sum, mut norm) = (1.0, 1.0, 0.0, 0.0);
        for octave in 0..octaves {
            let shift = 17.31 * octave as f64;
            sum += self.at(x * frequency + shift, z * frequency - shift) * amplitude;
            norm += amplitude;
            amplitude *= 0.5;
            frequency *= 2.0;
        }
        sum / norm
    }
}

struct Rng(u64);

impl Rng {
    fn at(seed: u64, cx: i32, cz: i32, layer: u64) -> Self {
        let h = mix64(
            seed ^ (cx as u64).wrapping_mul(0x9E37_79B9)
                ^ (cz as u64).wrapping_mul(0x85EB_CA77)
                ^ layer.wrapping_mul(0xC2B2_AE3D),
        );
        let mut rng = Self(h);
        rng.next_u64();
        rng
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix64(self.0)
    }

    fn below(&mut self, n: u32) -> u32 {
        if n <= 1 {
            return 0;
        }
        (((self.next_u64() >> 32) * u64::from(n)) >> 32) as u32
    }

    fn range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + self.below((hi - lo).max(1) as u32) as i32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainBlocks {
    pub bedrock: BlockState,
    pub stone: BlockState,
    pub dirt: BlockState,
    pub grass: BlockState,
    pub sand: BlockState,
    pub gravel: Option<BlockState>,
    pub water: Option<BlockState>,
    pub oak_log: Option<BlockState>,
    pub oak_leaves: Option<BlockState>,
    pub coal_ore: Option<BlockState>,
    pub iron_ore: Option<BlockState>,
    pub short_grass: Option<BlockState>,
    pub dandelion: Option<BlockState>,
    pub poppy: Option<BlockState>,
    pub snow_block: Option<BlockState>,
}

impl Default for TerrainBlocks {
    fn default() -> Self {
        Self {
            bedrock: FALLBACK_BEDROCK,
            stone: FALLBACK_STONE,
            dirt: FALLBACK_DIRT,
            grass: FALLBACK_GRASS,
            sand: FALLBACK_SAND,
            gravel: None,
            water: None,
            oak_log: None,
            oak_leaves: None,
            coal_ore: None,
            iron_ore: None,
            short_grass: None,
            dandelion: None,
            poppy: None,
            snow_block: None,
        }
    }
}

impl TerrainBlocks {
    pub fn from_registry(registry: &BlockRegistry) -> Self {
        let fallback = Self::default();
        let core = |name: &str, fallback: BlockState| {
            let state = registry.default_state(name);
            if state.is_none() {
                log::warn!("block {name} is missing from the registry; using a fallback state");
            }
            state.unwrap_or(fallback)
        };
        let optional = |name: &str| {
            let state = registry.default_state(name);
            if state.is_none() {
                log::warn!("block {name} is missing from the registry; the feature is skipped");
            }
            state
        };
        Self {
            bedrock: core("minecraft:bedrock", fallback.bedrock),
            stone: core("minecraft:stone", fallback.stone),
            dirt: core("minecraft:dirt", fallback.dirt),
            grass: core("minecraft:grass_block", fallback.grass),
            sand: core("minecraft:sand", fallback.sand),
            gravel: optional("minecraft:gravel"),
            water: optional("minecraft:water"),
            oak_log: optional("minecraft:oak_log"),
            oak_leaves: optional("minecraft:oak_leaves"),
            coal_ore: optional("minecraft:coal_ore"),
            iron_ore: optional("minecraft:iron_ore"),
            short_grass: optional("minecraft:short_grass"),
            dandelion: optional("minecraft:dandelion"),
            poppy: optional("minecraft:poppy"),
            snow_block: optional("minecraft:snow_block"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cap {
    Grass,
    Sand,
    Gravel,
    Stone,
    Snow,
}

pub struct TerrainWorld {
    dimension: Dimension,
    seed: i64,
    blocks: TerrainBlocks,
    chunks: HashMap<(i32, i32), Vec<Section>>,
    dirty: HashSet<(i32, i32)>,
    opacity: Option<LightOpacity>,
    lit: LitChunks,
    continental: Noise,
    detail: Noise,
    patch: Noise,
    lakes: Mutex<HashMap<(i32, i32), Option<Lake>>>,
    /// The nine lake cells around the last column asked about (generation walks column by
    /// column, so this answers nearly every call without a hash lookup).
    lakes_near: Mutex<Option<NearLakes>>,
    /// Set for worlds of the current generator; `None` keeps a world saved with the first
    /// one (below) as it was.
    v2: Option<V2>,
}

/// The lake cell a lookup was for and the lakes in the nine cells around it.
type NearLakes = ((i32, i32), [Option<Lake>; 9]);

/// A round pond: the water stands at `level`, the floor is up to `LAKE_DEPTH` below it.
#[derive(Debug, Clone, Copy)]
struct Lake {
    x: f64,
    z: f64,
    radius: f64,
    level: i32,
}

impl TerrainWorld {
    pub fn new(dimension: Dimension, blocks: TerrainBlocks, seed: i64) -> Self {
        Self {
            dimension,
            seed,
            blocks,
            chunks: HashMap::new(),
            dirty: HashSet::new(),
            opacity: None,
            lit: LitChunks::default(),
            continental: Noise::new(seed as u64, 1),
            detail: Noise::new(seed as u64, 2),
            patch: Noise::new(seed as u64, 3),
            lakes: Mutex::new(HashMap::new()),
            lakes_near: Mutex::new(None),
            v2: None,
        }
    }

    /// A world of the current generator: see [`super::terrain_v2`].
    pub fn current(dimension: Dimension, registry: &BlockRegistry, seed: i64) -> Self {
        Self {
            v2: Some(V2::new(registry, seed)),
            ..Self::new(dimension, TerrainBlocks::from_registry(registry), seed)
        }
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    pub fn dimension(&self) -> Dimension {
        self.dimension
    }

    fn max_y(&self) -> i32 {
        self.dimension.min_y + self.dimension.height as i32 - 1
    }

    /// The lake of one cell, if it has one: a spot with a flat enough rim well above the sea.
    fn lake_in_cell(&self, gx: i32, gz: i32) -> Option<Lake> {
        if let Some(found) = self
            .lakes
            .lock()
            .ok()
            .and_then(|map| map.get(&(gx, gz)).copied())
        {
            return found;
        }
        let mut rng = Rng::at(self.seed as u64, gx, gz, 7);
        let lake = (rng.below(LAKE_ONE_IN) == 0)
            .then(|| {
                let radius = rng.range(LAKE_MIN_RADIUS, LAKE_MAX_RADIUS + 1);
                let margin = LAKE_MAX_RADIUS + 2;
                let x = gx * LAKE_CELL + rng.range(margin, LAKE_CELL - margin);
                let z = gz * LAKE_CELL + rng.range(margin, LAKE_CELL - margin);
                let ring = f64::from(radius) + 1.5;
                let (mut low, mut high) = (i32::MAX, i32::MIN);
                for step in 0..24 {
                    let angle = f64::from(step) * std::f64::consts::TAU / 24.0;
                    let h = self.base_height(
                        (f64::from(x) + angle.cos() * ring).round() as i32,
                        (f64::from(z) + angle.sin() * ring).round() as i32,
                    );
                    low = low.min(h);
                    high = high.max(h);
                }
                let level = low - 1;
                (level >= LAKE_MIN_LEVEL
                    && high - low <= LAKE_MAX_RIM_SPREAD
                    && self.base_height(x, z) >= level)
                    .then_some(Lake {
                        x: f64::from(x) + 0.5,
                        z: f64::from(z) + 0.5,
                        radius: f64::from(radius),
                        level,
                    })
            })
            .flatten();
        if let Ok(mut map) = self.lakes.lock() {
            map.insert((gx, gz), lake);
        }
        lake
    }

    /// The lake over column (x, z) and the depth of its floor there (1 at the shore).
    fn lake_at(&self, x: i32, z: i32) -> Option<(Lake, i32)> {
        let key = (x.div_euclid(LAKE_CELL), z.div_euclid(LAKE_CELL));
        let cached = self
            .lakes_near
            .lock()
            .ok()
            .and_then(|near| near.filter(|(k, _)| *k == key));
        let near = match cached {
            Some((_, near)) => near,
            None => {
                let mut near = [None; 9];
                for (index, slot) in near.iter_mut().enumerate() {
                    let (dx, dz) = (index as i32 % 3 - 1, index as i32 / 3 - 1);
                    *slot = self.lake_in_cell(key.0 + dx, key.1 + dz);
                }
                if let Ok(mut last) = self.lakes_near.lock() {
                    *last = Some((key, near));
                }
                near
            }
        };
        for lake in near.into_iter().flatten() {
            let distance = (f64::from(x) + 0.5 - lake.x).hypot(f64::from(z) + 0.5 - lake.z);
            if distance < lake.radius {
                let depth = 1 + ((1.0 - distance / lake.radius) * f64::from(LAKE_DEPTH)) as i32;
                return Some((lake, depth.min(LAKE_DEPTH)));
            }
        }
        None
    }

    /// The level of the water standing in column (x, z): a lake's, else the sea's.
    pub fn water_level_at(&self, x: i32, z: i32) -> i32 {
        self.lake_at(x, z).map_or(SEA_LEVEL, |(lake, _)| lake.level)
    }

    /// The terrain height before lakes.
    fn base_height(&self, x: i32, z: i32) -> i32 {
        let (x, z) = (f64::from(x), f64::from(z));
        let continents = self
            .continental
            .fbm(x / CONTINENT_SCALE, z / CONTINENT_SCALE, 4);
        let detail = self.detail.fbm(x / DETAIL_SCALE, z / DETAIL_SCALE, 2);
        let height = BASE_HEIGHT + continents * CONTINENT_AMPLITUDE + detail * DETAIL_AMPLITUDE;
        (height.round() as i32).clamp(self.dimension.min_y + BEDROCK_LAYERS + 1, self.max_y() - 8)
    }

    pub fn height_at(&self, x: i32, z: i32) -> i32 {
        match self.lake_at(x, z) {
            Some((lake, depth)) => lake.level - depth,
            None => self.base_height(x, z),
        }
    }

    fn gravel_patch(&self, x: i32, z: i32) -> bool {
        if self.blocks.gravel.is_none() {
            return false;
        }
        let (x, z) = (f64::from(x), f64::from(z));
        self.patch.fbm(x / PATCH_SCALE, z / PATCH_SCALE, 2) > PATCH_GRAVEL
    }

    fn cap(&self, x: i32, z: i32, height: i32) -> Cap {
        if self.lake_at(x, z).is_some() {
            return Cap::Sand;
        }
        if height >= SNOW_LINE && self.blocks.snow_block.is_some() {
            Cap::Snow
        } else if height >= STONE_LINE {
            if self.gravel_patch(x, z) {
                Cap::Gravel
            } else {
                Cap::Stone
            }
        } else if height < SEA_LEVEL {
            if self.gravel_patch(x, z) {
                Cap::Gravel
            } else {
                Cap::Sand
            }
        } else if height <= BEACH_LINE {
            Cap::Sand
        } else {
            Cap::Grass
        }
    }

    fn bedrock_at(&self, x: i32, y: i32, z: i32) -> bool {
        let depth = y - self.dimension.min_y;
        if depth == 0 {
            return true;
        }
        if depth >= BEDROCK_LAYERS {
            return false;
        }
        let h = mix64(
            self.continental.salt
                ^ (x as u64).wrapping_mul(0x8DA6_B343)
                ^ (y as u64).wrapping_mul(0xD816_3841)
                ^ (z as u64).wrapping_mul(0xCB1A_B31F),
        );
        (h >> 11) as f64 / 9_007_199_254_740_992.0
            < f64::from(BEDROCK_LAYERS - depth) / f64::from(BEDROCK_LAYERS)
    }

    fn underground_state(&self, x: i32, y: i32, z: i32, height: i32) -> BlockState {
        if self.bedrock_at(x, y, z) {
            return self.blocks.bedrock;
        }
        if y == height {
            return match self.cap(x, z, height) {
                Cap::Grass => self.blocks.grass,
                Cap::Sand => self.blocks.sand,
                Cap::Gravel => self.blocks.gravel.unwrap_or(self.blocks.sand),
                Cap::Stone => self.blocks.stone,
                Cap::Snow => self.blocks.snow_block.unwrap_or(self.blocks.stone),
            };
        }
        if y > height - 4 {
            match self.cap(x, z, height) {
                Cap::Grass => self.blocks.dirt,
                Cap::Sand => self.blocks.sand,
                Cap::Gravel => self.blocks.gravel.unwrap_or(self.blocks.sand),
                Cap::Stone | Cap::Snow => self.blocks.stone,
            }
        } else {
            self.blocks.stone
        }
    }

    fn set_cell(
        cells: &mut [Box<[BlockState; SECTION_BLOCKS]>],
        dimension: Dimension,
        x: i32,
        y: i32,
        z: i32,
        state: BlockState,
    ) -> bool {
        let offset = match u32::try_from(y - dimension.min_y) {
            Ok(offset) if offset < dimension.height => offset as usize,
            _ => return false,
        };
        let section = offset / 16;
        let local_y = offset & 15;
        let lx = (x & 15) as usize;
        let lz = (z & 15) as usize;
        cells[section][(local_y << 8) | (lz << 4) | lx] = state;
        true
    }

    fn cell(
        cells: &[Box<[BlockState; SECTION_BLOCKS]>],
        dimension: Dimension,
        x: i32,
        y: i32,
        z: i32,
    ) -> Option<BlockState> {
        let offset = u32::try_from(y - dimension.min_y).ok()?;
        if offset >= dimension.height {
            return None;
        }
        let section = (offset / 16) as usize;
        let local_y = (offset & 15) as usize;
        let lx = (x & 15) as usize;
        let lz = (z & 15) as usize;
        Some(cells[section][(local_y << 8) | (lz << 4) | lx])
    }

    fn grow_ores(
        &self,
        cells: &mut [Box<[BlockState; SECTION_BLOCKS]>],
        cx: i32,
        cz: i32,
        rng: &mut Rng,
    ) {
        let ores = [
            (self.blocks.coal_ore, 10, SEA_LEVEL + 18, 3, 6),
            (self.blocks.iron_ore, 6, SEA_LEVEL - 14, 3, 4),
        ];
        for (ore, attempts, top, min_size, span) in ores {
            let Some(ore) = ore else { continue };
            for _ in 0..attempts {
                let lx = rng.below(16) as i32;
                let lz = rng.below(16) as i32;
                let x = cx * 16 + lx;
                let z = cz * 16 + lz;
                let y = rng.range(self.dimension.min_y + BEDROCK_LAYERS, top);
                if y >= self.height_at(x, z) - ORE_DEPTH {
                    continue;
                }
                let size = min_size + rng.below(span) as i32;
                let mut cursor = [x, y, z];
                for _ in 0..size {
                    let [bx, by, bz] = cursor;
                    if bx >> 4 == cx
                        && bz >> 4 == cz
                        && by < self.height_at(bx, bz) - ORE_DEPTH
                        && Self::cell(cells, self.dimension, bx, by, bz) == Some(self.blocks.stone)
                    {
                        Self::set_cell(cells, self.dimension, bx, by, bz, ore);
                    }
                    cursor = [
                        bx + rng.range(-1, 2),
                        by + rng.range(-1, 2),
                        bz + rng.range(-1, 2),
                    ];
                }
            }
        }
    }

    fn grow_trees(
        &self,
        cells: &mut [Box<[BlockState; SECTION_BLOCKS]>],
        cx: i32,
        cz: i32,
        rng: &mut Rng,
    ) {
        let (Some(log), Some(leaves)) = (self.blocks.oak_log, self.blocks.oak_leaves) else {
            return;
        };
        let mut trunks: Vec<(i32, i32)> = Vec::new();
        for _ in 0..rng.below(3) {
            let lx = TREE_MARGIN + rng.below((16 - 2 * TREE_MARGIN) as u32) as i32;
            let lz = TREE_MARGIN + rng.below((16 - 2 * TREE_MARGIN) as u32) as i32;
            let x = cx * 16 + lx;
            let z = cz * 16 + lz;
            let height = self.height_at(x, z);
            if self.cap(x, z, height) != Cap::Grass {
                continue;
            }
            if trunks
                .iter()
                .any(|&(tx, tz)| (tx - x).abs().max((tz - z).abs()) < TREE_SPACING)
            {
                continue;
            }
            let trunk = 4 + rng.below(3) as i32;
            let top = height + trunk;
            if top + 2 > self.max_y() {
                continue;
            }
            trunks.push((x, z));
            for y in height + 1..=top {
                Self::set_cell(cells, self.dimension, x, y, z, log);
            }
            for dy in -2..=1i32 {
                let radius: i32 = if dy <= -1 { 2 } else { 1 };
                for dx in -radius..=radius {
                    for dz in -radius..=radius {
                        if dx == 0 && dz == 0 && dy <= 0 {
                            continue;
                        }
                        if dx.abs() == 2 && dz.abs() == 2 && rng.below(2) == 0 {
                            continue;
                        }
                        let (lx, ly, lz) = (x + dx, top + dy, z + dz);
                        if Self::cell(cells, self.dimension, lx, ly, lz) == Some(AIR) {
                            Self::set_cell(cells, self.dimension, lx, ly, lz, leaves);
                        }
                    }
                }
            }
        }
    }

    /// Short grass and flowers on grass above the sea, in the open.
    fn grow_plants(
        &self,
        cells: &mut [Box<[BlockState; SECTION_BLOCKS]>],
        cx: i32,
        cz: i32,
        rng: &mut Rng,
    ) {
        let Some(grass) = self.blocks.short_grass else {
            return;
        };
        for lz in 0..16 {
            for lx in 0..16 {
                let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                let height = self.height_at(x, z);
                if height < SEA_LEVEL || self.cap(x, z, height) != Cap::Grass {
                    continue;
                }
                let roll = rng.below(1000);
                let plant = if roll < FLOWER_PER_MILLE {
                    let flower = if roll.is_multiple_of(2) {
                        self.blocks.dandelion
                    } else {
                        self.blocks.poppy
                    };
                    flower.unwrap_or(grass)
                } else if roll < FLOWER_PER_MILLE + GRASS_PER_MILLE {
                    grass
                } else {
                    continue;
                };
                if Self::cell(cells, self.dimension, x, height + 1, z) == Some(AIR) {
                    Self::set_cell(cells, self.dimension, x, height + 1, z, plant);
                }
            }
        }
    }

    fn generate(&self, cx: i32, cz: i32) -> Vec<Section> {
        if let Some(v2) = &self.v2 {
            return v2.generate(self.dimension, cx, cz);
        }
        let mut cells: Vec<Box<[BlockState; SECTION_BLOCKS]>> = (0..self.dimension.sections())
            .map(|_| Box::new([AIR; SECTION_BLOCKS]))
            .collect();
        for lz in 0..16 {
            for lx in 0..16 {
                let x = cx * 16 + lx;
                let z = cz * 16 + lz;
                let height = self.height_at(x, z);
                let mut y = self.dimension.min_y;
                while y <= height {
                    let state = self.underground_state(x, y, z, height);
                    Self::set_cell(&mut cells, self.dimension, x, y, z, state);
                    y += 1;
                }
                if let Some(water) = self.blocks.water {
                    let mut y = height + 1;
                    let top = self.water_level_at(x, z);
                    while y <= top {
                        Self::set_cell(&mut cells, self.dimension, x, y, z, water);
                        y += 1;
                    }
                }
            }
        }
        let mut rng = Rng::at(self.seed as u64, cx, cz, 1);
        self.grow_ores(&mut cells, cx, cz, &mut rng);
        self.grow_trees(&mut cells, cx, cz, &mut rng);
        self.grow_plants(&mut cells, cx, cz, &mut rng);
        cells
            .iter()
            .map(|cell| Section::from_states(cell))
            .collect()
    }

    pub fn surface_y(&self) -> i32 {
        if let Some(v2) = &self.v2 {
            return v2.spawn_block().1;
        }
        let height = self.height_at(0, 0);
        if height >= SEA_LEVEL {
            height + 1
        } else {
            SEA_LEVEL + 1
        }
    }

    /// The first dry land on a square spiral around the origin, so a new
    /// player does not start at the bottom of a lake. Falls back to the
    /// water surface above the origin.
    pub fn spawn_block(&self) -> (i32, i32, i32) {
        if let Some(v2) = &self.v2 {
            return v2.spawn_block();
        }
        const STEP: i32 = 8;
        const RINGS: i32 = 64;
        for ring in 0..=RINGS {
            let r = ring * STEP;
            for i in -ring..=ring {
                let d = i * STEP;
                for (x, z) in [(d, -r), (d, r), (-r, d), (r, d)] {
                    let height = self.height_at(x, z);
                    if height > SEA_LEVEL {
                        return (x, height + 1, z);
                    }
                }
            }
        }
        (0, self.surface_y(), 0)
    }

    pub fn loaded_chunks(&self) -> usize {
        self.chunks.len()
    }

    fn column_mut(&mut self, cx: i32, cz: i32) -> &mut Vec<Section> {
        if !self.chunks.contains_key(&(cx, cz)) {
            let sections = self.generate(cx, cz);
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
        let key = (x >> 4, z >> 4);
        let column = self.column_mut(key.0, key.1);
        match column.get_mut(index) {
            Some(section) => {
                section.set((x & 15) as usize, local_y, (z & 15) as usize, state);
                self.lit.forget(key);
                self.dirty.insert(key);
                true
            }
            None => false,
        }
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
        let filters: Vec<BlockState> = [self.blocks.water, self.blocks.oak_leaves]
            .into_iter()
            .flatten()
            .collect();
        let sections = &self.chunks[&(x >> 4, z >> 4)];
        self.lit.level(x, height, z, sections, &|state| {
            opacity_of(table, &filters, state)
        })
    }

    pub fn chunk_packet(&mut self, cx: i32, cz: i32) -> ChunkData {
        let dimension = self.dimension;
        let sections = self.column_mut(cx, cz).clone();
        let table = self.opacity.as_ref();
        let filters: Vec<BlockState> = [self.blocks.water, self.blocks.oak_leaves]
            .into_iter()
            .flatten()
            .collect();
        let this = &*self;
        encode_chunk_biomes(
            dimension,
            cx,
            cz,
            &sections,
            &|state| opacity_of(table, &filters, state),
            &|cell_x, cell_z| this.biome_at(cell_x * 4 + 2, cell_z * 4 + 2),
        )
    }

    /// The biome (registry index) of a column: what the client tints the grass, the water and
    /// the sky by. Plains by default, river for a lake, beach and ocean by the shore, stony and
    /// frozen peaks up high.
    pub fn biome_at(&self, x: i32, z: i32) -> u8 {
        if let Some(v2) = &self.v2 {
            return v2.biome_at(x, z);
        }
        let name = if self.lake_at(x, z).is_some() {
            "minecraft:river"
        } else {
            let height = self.base_height(x, z);
            if height < SEA_LEVEL - 20 {
                "minecraft:deep_ocean"
            } else if height < SEA_LEVEL {
                "minecraft:ocean"
            } else if height <= BEACH_LINE {
                "minecraft:beach"
            } else if height >= SNOW_LINE && self.blocks.snow_block.is_some() {
                "minecraft:frozen_peaks"
            } else if height >= STONE_LINE {
                "minecraft:stony_peaks"
            } else {
                "minecraft:plains"
            }
        };
        BIOME_NAMES
            .iter()
            .position(|&n| n == name)
            .map_or(0, |index| index as u8)
    }

    pub fn set_light_opacity(&mut self, opacity: LightOpacity) {
        self.opacity = Some(opacity);
    }

    pub fn chunk_positions(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.chunks.keys().copied()
    }

    pub fn chunk_diff(&self, cx: i32, cz: i32) -> Option<Vec<(u8, Section)>> {
        if !self.dirty.contains(&(cx, cz)) {
            return None;
        }
        let column = self.chunks.get(&(cx, cz))?;
        let pristine = self.generate(cx, cz);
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
        if !sections.is_empty() {
            self.dirty.insert((cx, cz));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const BLOCKS_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 3, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 2, "default": true}]},
        "minecraft:bedrock": {"states": [{"id": 4, "default": true}]},
        "minecraft:sand": {"states": [{"id": 12, "default": true}]},
        "minecraft:gravel": {"states": [{"id": 13, "default": true}]},
        "minecraft:water": {"states": [{"id": 90, "default": true, "properties": {"level": "0"}}]},
        "minecraft:oak_log": {"states": [{"id": 100, "default": true, "properties": {"axis": "y"}}]},
        "minecraft:oak_leaves": {"states": [{"id": 101, "default": true, "properties": {"persistent": "false", "waterlogged": "false"}}]},
        "minecraft:coal_ore": {"states": [{"id": 110, "default": true}]},
        "minecraft:iron_ore": {"states": [{"id": 111, "default": true}]},
        "minecraft:short_grass": {"states": [{"id": 120, "default": true}]},
        "minecraft:dandelion": {"states": [{"id": 121, "default": true}]},
        "minecraft:poppy": {"states": [{"id": 122, "default": true}]},
        "minecraft:snow_block": {"states": [{"id": 130, "default": true}]}
    }"#;

    fn registry() -> BlockRegistry {
        BlockRegistry::from_blocks_report(BLOCKS_REPORT).expect("registry")
    }

    fn world(seed: i64) -> TerrainWorld {
        TerrainWorld::new(
            Dimension::OVERWORLD,
            TerrainBlocks::from_registry(&registry()),
            seed,
        )
    }

    fn column(world: &mut TerrainWorld, cx: i32, cz: i32) -> Vec<Section> {
        let _ = world.chunk_packet(cx, cz);
        world.chunks.get(&(cx, cz)).expect("chunk").clone()
    }

    fn block_at(column: &[Section], x: i32, y: i32, z: i32) -> BlockState {
        let offset = (y - Dimension::OVERWORLD.min_y) as usize;
        column[offset / 16].get((x & 15) as usize, offset & 15, (z & 15) as usize)
    }

    #[test]
    fn the_same_seed_generates_identical_chunks() {
        let mut first = world(42);
        let mut second = world(42);
        for (cx, cz) in [(0, 0), (-3, 5), (12, -7)] {
            let a = first.chunk_packet(cx, cz);
            let b = second.chunk_packet(cx, cz);
            assert_eq!(a.data, b.data, "chunk {cx},{cz}");
            assert_eq!(a.heightmaps, b.heightmaps);
        }
    }

    #[test]
    fn a_different_seed_generates_different_terrain() {
        let mut first = world(42);
        let mut second = world(43);
        let mut identical = 0;
        for (cx, cz) in [(0, 0), (1, 0), (0, 1), (-1, -1), (5, 5)] {
            if first.chunk_packet(cx, cz).data == second.chunk_packet(cx, cz).data {
                identical += 1;
            }
        }
        assert!(identical <= 1, "{identical} chunks identical across seeds");
    }

    #[test]
    fn players_spawn_on_dry_land() {
        for seed in [1, 7, 774, 1_796_890_499_091_746_897] {
            let mut world = world(seed);
            let (x, y, z) = world.spawn_block();
            assert!(y > SEA_LEVEL, "seed {seed}: spawn y {y} is in the sea");
            // Air, or a short plant (grass and flowers do not stop a player).
            let feet = world.block(x, y, z).unwrap();
            assert!(
                feet == AIR || (120..=122).contains(&feet),
                "seed {seed}: feet in a block ({feet})"
            );
            let ground = world.block(x, y - 1, z).unwrap();
            assert_ne!(ground, AIR, "seed {seed}: nothing to stand on");
            assert_ne!(
                Some(ground),
                world.blocks.water,
                "seed {seed}: standing on water"
            );
        }
    }

    #[test]
    fn water_fills_every_column_below_sea_level() {
        let blocks = TerrainBlocks::from_registry(&registry());
        let mut world = world(7);
        let mut checked = 0;
        'outer: for cz in -4..=4 {
            for cx in -4..=4 {
                let column = column(&mut world, cx, cz);
                for lz in 0..16i32 {
                    for lx in 0..16i32 {
                        let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                        let height = world.height_at(x, z);
                        if height < SEA_LEVEL - 2 {
                            assert_eq!(
                                block_at(&column, x, SEA_LEVEL, z),
                                blocks.water.expect("water"),
                                "sea-level cell above a deep floor at {x},{z}"
                            );
                            assert_eq!(
                                block_at(&column, x, height + 1, z),
                                blocks.water.expect("water"),
                                "the water starts right above the floor"
                            );
                            assert_eq!(
                                block_at(&column, x, SEA_LEVEL + 1, z),
                                AIR,
                                "the sea surface is open to the sky"
                            );
                            let floor = block_at(&column, x, height, z);
                            assert!(
                                floor == blocks.sand || Some(floor) == blocks.gravel,
                                "the ocean floor is sand or gravel, got {floor}"
                            );
                            checked += 1;
                            if checked >= 24 {
                                break 'outer;
                            }
                        }
                    }
                }
            }
        }
        assert!(checked >= 8, "seed 7 must produce deep water somewhere");
    }

    #[test]
    fn trees_stand_on_grass_and_never_touch() {
        let blocks = TerrainBlocks::from_registry(&registry());
        let log = blocks.oak_log.expect("log");
        let mut world = world(11);
        let mut trunks: Vec<(i32, i32, i32)> = Vec::new();
        for cz in -3..=3 {
            for cx in -3..=3 {
                let column = column(&mut world, cx, cz);
                for lz in 0..16i32 {
                    for lx in 0..16i32 {
                        let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                        let height = world.height_at(x, z);
                        if block_at(&column, x, height + 1, z) == log {
                            assert_eq!(
                                block_at(&column, x, height, z),
                                blocks.grass,
                                "the trunk at {x},{z} stands on grass"
                            );
                            assert!(
                                (TREE_MARGIN..16 - TREE_MARGIN).contains(&lx)
                                    && (TREE_MARGIN..16 - TREE_MARGIN).contains(&lz),
                                "the trunk at {lx},{lz} leaves room for the canopy"
                            );
                            trunks.push((x, z, height));
                        }
                    }
                }
            }
        }
        assert!(!trunks.is_empty(), "seed 11 must grow trees somewhere");
        for (i, &(ax, az, _)) in trunks.iter().enumerate() {
            for &(bx, bz, _) in &trunks[i + 1..] {
                let distance = (ax - bx).abs().max((az - bz).abs());
                assert!(
                    distance >= TREE_SPACING,
                    "trunks at {ax},{az} and {bx},{bz} are {distance} apart"
                );
            }
        }
    }

    #[test]
    fn every_leaf_belongs_to_a_trunk_in_the_same_chunk() {
        let blocks = TerrainBlocks::from_registry(&registry());
        let (log, leaves) = (
            blocks.oak_log.expect("log"),
            blocks.oak_leaves.expect("leaves"),
        );
        let mut world = world(11);
        let mut checked = 0;
        for cz in -2..=2 {
            for cx in -2..=2 {
                let column = column(&mut world, cx, cz);
                let mut logs = Vec::new();
                let mut leaf_cells = Vec::new();
                for lz in 0..16i32 {
                    for lx in 0..16i32 {
                        let height = world.height_at(cx * 16 + lx, cz * 16 + lz);
                        for y in height + 1..=height + 8 {
                            let state = block_at(&column, cx * 16 + lx, y, cz * 16 + lz);
                            if state == log {
                                logs.push((lx, lz));
                            } else if state == leaves {
                                leaf_cells.push((lx, lz));
                            }
                        }
                    }
                }
                for cell in &leaf_cells {
                    assert!(
                        logs.iter()
                            .any(|&(tx, tz)| (tx - cell.0).abs().max((tz - cell.1).abs()) <= 2),
                        "the leaf at {},{} belongs to no trunk in this chunk",
                        cx * 16 + cell.0,
                        cz * 16 + cell.1
                    );
                }
                checked += leaf_cells.len();
            }
        }
        assert!(checked > 0, "seed 11 must grow leaves somewhere");
    }

    #[test]
    fn ores_only_hide_underground_in_stone() {
        let blocks = TerrainBlocks::from_registry(&registry());
        let ores = [
            blocks.coal_ore.expect("coal"),
            blocks.iron_ore.expect("iron"),
        ];
        let mut world = world(13);
        let mut found = 0;
        for cz in -2..=2 {
            for cx in -2..=2 {
                let column = column(&mut world, cx, cz);
                for lz in 0..16i32 {
                    for lx in 0..16i32 {
                        let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                        let height = world.height_at(x, z);
                        for y in Dimension::OVERWORLD.min_y..height {
                            if ores.contains(&block_at(&column, x, y, z)) {
                                assert!(
                                    y < height - ORE_DEPTH,
                                    "ore at {x},{y},{z} is too close to the surface {height}"
                                );
                                assert!(!world.bedrock_at(x, y, z), "ore never replaces bedrock");
                                found += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(found > 0, "seed 13 must place ore somewhere");
    }

    #[test]
    fn grass_and_flowers_grow_only_on_dry_grass_in_the_open() {
        let mut world = world(11);
        let (mut grass, mut flowers, mut columns) = (0, 0, 0);
        for cx in -3..3 {
            for cz in -3..3 {
                let column = column(&mut world, cx, cz);
                for lz in 0..16 {
                    for lx in 0..16 {
                        let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                        let height = world.height_at(x, z);
                        let above = block_at(&column, x, height + 1, z);
                        let on_grass = block_at(&column, x, height, z) == world.blocks.grass;
                        if on_grass && height >= SEA_LEVEL {
                            columns += 1;
                        }
                        match above {
                            120 => grass += 1,
                            121 | 122 => flowers += 1,
                            _ => continue,
                        }
                        assert!(on_grass && height >= SEA_LEVEL, "plant on {x} {z}");
                    }
                }
            }
        }
        assert!(columns > 500, "enough dry grass: {columns}");
        let share = f64::from(grass) / f64::from(columns);
        assert!((0.05..0.2).contains(&share), "grass share {share}");
        assert!(flowers > 0 && flowers < grass, "flowers {flowers}");
    }

    #[test]
    fn peaks_above_the_snow_line_wear_snow() {
        let mut world = world(29);
        let snow = world.blocks.snow_block.expect("the test registry has snow");
        // Peaks are rare in the generated land, so ask the cap rules directly.
        assert_eq!(
            world.underground_state(0, SNOW_LINE + 3, 0, SNOW_LINE + 3),
            snow
        );
        assert_eq!(
            world.underground_state(0, SNOW_LINE + 2, 0, SNOW_LINE + 3),
            world.blocks.stone,
            "stone below the snow"
        );
        assert_ne!(world.underground_state(0, STONE_LINE, 0, STONE_LINE), snow);
        let _ = world.chunk_packet(0, 0);
    }

    #[test]
    fn lakes_hold_water_above_the_sea_with_a_rim_all_round() {
        let mut found = 0;
        for seed in [29i64, 5, 77, 1234] {
            let mut world = world(seed);
            let water = world.blocks.water.unwrap();
            for cell_x in -2..3 {
                for cell_z in -2..3 {
                    let Some(lake) = world.lake_in_cell(cell_x, cell_z) else {
                        continue;
                    };
                    found += 1;
                    assert!(lake.level >= LAKE_MIN_LEVEL);
                    let (cx, cz) = (
                        (lake.x as i32).div_euclid(16),
                        (lake.z as i32).div_euclid(16),
                    );
                    let mut chunks = std::collections::HashMap::new();
                    for dz in -2..=2 {
                        for dx in -2..=2 {
                            chunks.insert((cx + dx, cz + dz), column(&mut world, cx + dx, cz + dz));
                        }
                    }
                    let at = |x: i32, y: i32, z: i32| {
                        block_at(&chunks[&(x.div_euclid(16), z.div_euclid(16))], x, y, z)
                    };
                    let mut wet = 0;
                    for x in lake.x as i32 - 12..=lake.x as i32 + 12 {
                        for z in lake.z as i32 - 12..=lake.z as i32 + 12 {
                            if (x.div_euclid(16) - cx).abs() > 2
                                || (z.div_euclid(16) - cz).abs() > 2
                            {
                                continue;
                            }
                            if at(x, lake.level, z) != water {
                                continue;
                            }
                            wet += 1;
                            assert_ne!(at(x, lake.level + 1, z), water, "water stops at the level");
                            assert_ne!(
                                at(x, world.height_at(x, z), z),
                                water,
                                "the floor is solid"
                            );
                            for (nx, nz) in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                                assert_ne!(
                                    at(nx, lake.level, nz),
                                    AIR,
                                    "seed {seed}: water at {x} {z} is open to the side at {nx} {nz}"
                                );
                            }
                        }
                    }
                    assert!(
                        wet > 20,
                        "a lake of radius {} holds {wet} water columns",
                        lake.radius
                    );
                }
            }
        }
        assert!(found >= 3, "only {found} lakes in four seeds");
    }

    #[test]
    fn each_biome_matches_the_land_it_covers() {
        let world = world(29);
        let name = |x, z| BIOME_NAMES[usize::from(world.biome_at(x, z))];
        let mut seen = HashSet::new();
        for x in (-400..400).step_by(4) {
            for z in (-400..400).step_by(4) {
                let height = world.base_height(x, z);
                let biome = name(x, z);
                if world.lake_at(x, z).is_some() {
                    assert_eq!(biome, "minecraft:river");
                } else if height < SEA_LEVEL {
                    assert!(biome.ends_with("ocean"), "{biome} at height {height}");
                } else if height > STONE_LINE {
                    assert!(biome.ends_with("peaks"), "{biome} at height {height}");
                }
                seen.insert(biome);
            }
        }
        assert!(seen.len() >= 3, "only {seen:?}");
        // The chunk packet carries them: the biome bytes differ from the all-plains default.
        // The client reads the biome back out of the packet as we meant them.
        let mut world = world;
        let mut client = mako_world_v774::World::new(Dimension::OVERWORLD);
        for (cx, cz) in [(0, 0), (5, -4), (-9, 7), (12, 12)] {
            let packet = world.chunk_packet(cx, cz);
            client
                .load_chunk(&packet)
                .expect("the client decodes the chunk");
            for lx in (0..16).step_by(4) {
                for lz in (0..16).step_by(4) {
                    let (x, z) = (cx * 16 + lx, cz * 16 + lz);
                    let expected = world.biome_at(x + 2, z + 2);
                    let got = client.biome(x, 70, z).map(|b| b as u8);
                    assert_eq!(got, Some(expected), "biome at {x} {z}");
                }
            }
        }
    }

    #[test]
    fn the_terrain_varies_between_columns() {
        let world = world(5);
        let mut heights = HashSet::new();
        for z in -100..100 {
            for x in -100..100 {
                heights.insert(world.height_at(x, z));
            }
        }
        assert!(
            heights.len() >= 20,
            "only {} distinct heights over 40000 columns",
            heights.len()
        );
        assert!(heights.iter().any(|&h| h < SEA_LEVEL - 2));
        assert!(heights.iter().any(|&h| h > SEA_LEVEL + 8));
    }

    #[test]
    fn missing_block_names_skip_their_features() {
        let report: &[u8] = br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:dirt": {"states": [{"id": 3, "default": true}]},
            "minecraft:grass_block": {"states": [{"id": 2, "default": true}]},
            "minecraft:bedrock": {"states": [{"id": 4, "default": true}]},
            "minecraft:sand": {"states": [{"id": 12, "default": true}]}
        }"#;
        let registry = BlockRegistry::from_blocks_report(report).expect("registry");
        let blocks = TerrainBlocks::from_registry(&registry);
        assert!(blocks.water.is_none());
        assert!(blocks.oak_log.is_none());
        assert!(blocks.coal_ore.is_none());
        let mut world = TerrainWorld::new(Dimension::OVERWORLD, blocks, 17);
        let column = column(&mut world, 0, 0);
        for y in Dimension::OVERWORLD.min_y..SEA_LEVEL + 1 {
            for lz in 0..16i32 {
                for lx in 0..16i32 {
                    let state = block_at(&column, lx, y, lz);
                    assert!(state == AIR || (1..=12).contains(&state), "state {state}");
                }
            }
        }
    }

    #[test]
    fn edits_make_chunks_dirty_and_reverting_cleans_the_diff() {
        let mut world = world(23);
        assert!(
            world.chunk_diff(0, 0).is_none(),
            "pristine chunks skip the diff"
        );
        let height = world.height_at(3, 5);
        let top = world.block(3, height, 5).expect("top block");
        assert!(world.set_block(3, height, 5, AIR));
        let diff = world.chunk_diff(0, 0).expect("diff");
        assert!(!diff.is_empty());
        assert!(world.set_block(3, height, 5, top));
        let diff = world.chunk_diff(0, 0).expect("diff");
        assert!(diff.is_empty(), "a reverted chunk matches the generator");
    }

    #[test]
    fn a_chunk_generates_well_under_the_time_budget() {
        // Budget: 50 ms per chunk including packet encoding. Measured runs land
        // around 8 ms in the dev profile (up to 14 with the whole suite running in parallel, 40 on
        // a laptop at 100 C); the budget is an order-of-magnitude
        // guard so interactive play never stalls on generation.
        let budget = Duration::from_millis(50);
        let chunks = [
            (0, 0),
            (1, 0),
            (0, 1),
            (-1, 0),
            (0, -1),
            (4, -3),
            (-6, 2),
            (7, 7),
        ];
        // The median of five rounds, each over fresh chunks: one slow round on a busy machine
        // (another build, a thermal dip) cannot fail the test, a real slowdown still does.
        let mut rounds = Vec::new();
        for round in 0..5 {
            let mut world = world(29 + round);
            let start = Instant::now();
            for &(cx, cz) in &chunks {
                world.chunk_packet(cx, cz);
            }
            rounds.push(start.elapsed() / chunks.len() as u32);
        }
        rounds.sort();
        let median = rounds[rounds.len() / 2];
        assert!(
            median < budget,
            "a chunk takes {median:?} (median of {rounds:?}), the budget is {budget:?}"
        );
    }
}
