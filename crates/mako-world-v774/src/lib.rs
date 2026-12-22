pub mod block_sounds;
mod block_sounds_data;
pub mod component_hash;
pub mod display;
pub mod entities;
pub mod environment;
pub mod inventory;
pub mod lectern_ui;
pub mod lid;
pub mod machine_rules;
pub mod menu_click;
pub mod menu_pointer;
pub mod menus;
pub mod merchant_ui;
pub mod motion;
pub mod position;
pub mod registry;
pub mod sizes;
pub mod tool;
pub mod ui_state;

use mako_protocol::v774::ConfiguredSession;
use mako_protocol::v774::chunk::{
    ChunkData, ChunkSection, LIGHT_ARRAY_BYTES, LightData, MAX_SECTIONS, Palette, SECTION_BIOMES,
    SECTION_BLOCKS,
};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::clientbound::{
    BlockEntityData, BlockUpdate, SectionBlocksUpdate, UpdateLight,
};
use rustc_hash::FxHashMap;

pub use entities::{AttributeInstance, Entity, EntityStore, MobEffect, PlayerInfo, PlayerList};
pub use inventory::{
    CLICK_LEFT, CLICK_RIGHT, DEFAULT_MAX_STACK, InventoryState, OpenContainer, PLAYER_MENU_SLOTS,
    max_stack_size, menu_index_to_player_inventory_slot, player_inventory_slot_to_menu_index,
};
pub use menus::{MenuKind, PLAYER_STORAGE_SLOTS};
pub use motion::{
    AVATAR_HEAD_LIMIT, EntityPose, HEAD_LIMIT, Motion, MotionEvent, MotionRules, Motions,
    RawMotion, RiderTurn, Seat, SwingState, TICK_SECONDS, motion_rules, motion_rules_aged,
    motion_rules_for, vehicle_seat, wrap_degrees,
};
pub use registry::{
    BlockEntry, BlockRegistry, BlockRenderClass, BlockStateInfo, EntityTypeEntry,
    EntityTypeRegistry, ItemEntry, ItemRegistry, RegistryError, RegistryLookups, ReportNames,
    SoundEventRegistry, placed_block_name,
};
pub use tool::{BlockSet, Tool, ToolRule};
pub use ui_state::{
    BossBar, DISPLAY_SLOT_BELOW_NAME, DISPLAY_SLOT_LIST, DISPLAY_SLOT_SIDEBAR,
    DISPLAY_SLOT_TEAM_FIRST, Objective, ScoreEntry, Scoreboard, Team, TickingState, TitleState,
    UiState, WorldBorder,
};

pub type BlockState = u32;
pub type BiomeId = u32;

pub const AIR: BlockState = 0;
const SMALL_PALETTE: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dimension {
    pub min_y: i32,
    pub height: u32,
}

impl Dimension {
    pub const OVERWORLD: Self = Self {
        min_y: -64,
        height: 384,
    };
    pub const NETHER: Self = Self {
        min_y: 0,
        height: 256,
    };
    pub const END: Self = Self {
        min_y: 0,
        height: 256,
    };

    pub fn from_min_y_height(min_y: i32, height: u32) -> Option<Self> {
        if min_y.rem_euclid(16) != 0 || height == 0 || !height.is_multiple_of(16) {
            return None;
        }
        let sections = (height / 16) as usize;
        if sections > MAX_SECTIONS {
            return None;
        }
        Some(Self { min_y, height })
    }

    pub const fn min_section_y(self) -> i32 {
        self.min_y >> 4
    }

    pub fn sections(self) -> usize {
        (self.height / 16) as usize
    }

    pub fn light_sections(self) -> usize {
        self.sections() + 2
    }

    fn section_index(self, y: i32) -> Option<usize> {
        let offset = y.checked_sub(self.min_y)?;
        u32::try_from(offset)
            .ok()
            .filter(|&o| o < self.height)
            .map(|o| (o / 16) as usize)
    }

    /// The section y of every light section a light update's masks name
    /// (sky, block, and both empty masks), lowest first. Light sections run
    /// from one below the world to one above it.
    pub fn light_update_section_ys(self, light: &LightData) -> impl Iterator<Item = i32> {
        let first = self.min_section_y() - 1;
        let masks = [
            &light.sky_mask,
            &light.block_mask,
            &light.empty_sky_mask,
            &light.empty_block_mask,
        ];
        (0..self.light_sections())
            .filter(move |&bit| masks.iter().any(|mask| mask_bit(mask, bit)))
            .map(move |bit| first + bit as i32)
    }

    pub fn light_section_index(self, y: i32) -> Option<(usize, usize)> {
        let base = self.min_y.checked_sub(16)?;
        let offset = y.checked_sub(base)?;
        let total = self.height.checked_add(32)?;
        u32::try_from(offset)
            .ok()
            .filter(|&o| o < total)
            .map(|o| ((o / 16) as usize, (o & 15) as usize))
    }
}

/// A section's blocks. `Uniform` is used whenever all cells hold one state
/// and a palette never keeps a state no cell uses, but the palette order may
/// differ between equal sections: equality compares the blocks.
#[derive(Debug, Clone)]
pub enum Section {
    Uniform(BlockState),
    Palette {
        palette: Vec<BlockState>,
        indices: Box<[u8; SECTION_BLOCKS]>,
    },
    Direct(Box<[BlockState; SECTION_BLOCKS]>),
}

fn cell(x: usize, y: usize, z: usize) -> usize {
    (y << 8) | (z << 4) | x
}

impl Section {
    pub fn from_states(states: &[BlockState; SECTION_BLOCKS]) -> Self {
        let first = states[0];
        if states.iter().all(|&s| s == first) {
            return Self::Uniform(first);
        }
        let mut lookup: FxHashMap<BlockState, u8> = FxHashMap::default();
        let mut palette = Vec::new();
        let mut indices = Box::new([0u8; SECTION_BLOCKS]);
        for (slot, &state) in indices.iter_mut().zip(states) {
            let index = match lookup.get(&state) {
                Some(&i) => i,
                None => {
                    if palette.len() == SMALL_PALETTE {
                        return Self::Direct(Box::new(*states));
                    }
                    let i = palette.len() as u8;
                    palette.push(state);
                    lookup.insert(state, i);
                    i
                }
            };
            *slot = index;
        }
        Self::Palette { palette, indices }
    }

    fn from_protocol(section: &ChunkSection) -> Option<Self> {
        if let Palette::Single(id) = section.blocks.palette {
            return Some(Self::Uniform(BlockState::try_from(id).ok()?));
        }
        let mut states = Box::new([AIR; SECTION_BLOCKS]);
        for (i, state) in states.iter_mut().enumerate() {
            *state = BlockState::try_from(section.blocks.get(i)?).ok()?;
        }
        Some(Self::from_states(&states))
    }

    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockState {
        let i = cell(x & 15, y & 15, z & 15);
        match self {
            Self::Uniform(state) => *state,
            Self::Palette { palette, indices } => palette[usize::from(indices[i])],
            Self::Direct(states) => states[i],
        }
    }

    pub fn set(&mut self, x: usize, y: usize, z: usize, state: BlockState) {
        let i = cell(x & 15, y & 15, z & 15);
        if self.get(x, y, z) == state {
            return;
        }
        match self {
            Self::Uniform(old) => {
                let old = *old;
                let mut indices = Box::new([0u8; SECTION_BLOCKS]);
                let palette = if i == 0 {
                    indices[1..].fill(1);
                    vec![state, old]
                } else {
                    indices[i] = 1;
                    vec![old, state]
                };
                *self = Self::Palette { palette, indices };
                return;
            }
            Self::Palette { palette, indices } => {
                let old = indices[i];
                let still_used = indices[..i].contains(&old) || indices[i + 1..].contains(&old);
                match palette.iter().position(|&s| s == state) {
                    Some(new) => {
                        indices[i] = new as u8;
                        if !still_used {
                            palette.remove(usize::from(old));
                            for index in indices.iter_mut() {
                                if *index > old {
                                    *index -= 1;
                                }
                            }
                            if let [only] = palette[..] {
                                *self = Self::Uniform(only);
                            }
                        }
                        return;
                    }
                    None if !still_used => {
                        palette[usize::from(old)] = state;
                        return;
                    }
                    None if palette.len() < SMALL_PALETTE => {
                        indices[i] = palette.len() as u8;
                        palette.push(state);
                        return;
                    }
                    None => {}
                }
            }
            Self::Direct(_) => {}
        }
        let mut states = Box::new([AIR; SECTION_BLOCKS]);
        for yy in 0..16 {
            for zz in 0..16 {
                for xx in 0..16 {
                    states[cell(xx, yy, zz)] = self.get(xx, yy, zz);
                }
            }
        }
        states[i] = state;
        *self = Self::from_states(&states);
    }
}

impl PartialEq for Section {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Uniform(a), Self::Uniform(b)) => a == b,
            _ => (0..16)
                .all(|y| (0..16).all(|z| (0..16).all(|x| self.get(x, y, z) == other.get(x, y, z)))),
        }
    }
}

impl Eq for Section {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BiomeSection {
    Uniform(BiomeId),
    Direct(Box<[BiomeId; SECTION_BIOMES]>),
}

impl BiomeSection {
    fn from_protocol(section: &ChunkSection) -> Option<Self> {
        Self::from_container(&section.biomes)
    }

    fn from_container(container: &mako_protocol::v774::chunk::PalettedContainer) -> Option<Self> {
        if let Palette::Single(id) = container.palette {
            return Some(Self::Uniform(BiomeId::try_from(id).ok()?));
        }
        let mut biomes = [0; SECTION_BIOMES];
        for (i, slot) in biomes.iter_mut().enumerate() {
            *slot = BiomeId::try_from(container.get(i)?).ok()?;
        }
        let first = biomes[0];
        if biomes.iter().all(|&b| b == first) {
            Some(Self::Uniform(first))
        } else {
            Some(Self::Direct(Box::new(biomes)))
        }
    }

    pub fn get(&self, qx: usize, qy: usize, qz: usize) -> BiomeId {
        match self {
            Self::Uniform(id) => *id,
            Self::Direct(biomes) => biomes[((qy & 3) << 4) | ((qz & 3) << 2) | (qx & 3)],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LightSection {
    /// The server has sent nothing for this section; `World::sky_source` says what it holds.
    Absent,
    Uniform(u8),
    Array(Box<[u8; LIGHT_ARRAY_BYTES]>),
}

impl LightSection {
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let arr: &[u8; LIGHT_ARRAY_BYTES] = bytes.try_into().ok()?;
        let first = arr[0];
        if (first & 15) == (first >> 4) && arr.iter().all(|&b| b == first) {
            return Some(Self::Uniform(first & 15));
        }
        Some(Self::Array(Box::new(*arr)))
    }

    pub fn get(&self, x: usize, y: usize, z: usize) -> u8 {
        match self {
            Self::Absent => 0,
            Self::Uniform(v) => *v,
            Self::Array(arr) => {
                let i = cell(x & 15, y & 15, z & 15);
                let byte = arr[i >> 1];
                if i & 1 == 0 { byte & 0x0f } else { byte >> 4 }
            }
        }
    }

    /// Sets one cell, turning a uniform section into an array first.
    pub fn set(&mut self, x: usize, y: usize, z: usize, level: u8) {
        let level = level & 15;
        if let Self::Absent = *self {
            *self = Self::Uniform(0);
        }
        if let Self::Uniform(v) = *self {
            if v == level {
                return;
            }
            *self = Self::Array(Box::new([v * 0x11; LIGHT_ARRAY_BYTES]));
        }
        if let Self::Array(arr) = self {
            let i = cell(x & 15, y & 15, z & 15);
            let byte = &mut arr[i >> 1];
            *byte = if i & 1 == 0 {
                (*byte & 0xf0) | level
            } else {
                (*byte & 0x0f) | (level << 4)
            };
        }
    }
}

const NO_SKY: LightSection = LightSection::Uniform(0);
const OPEN_SKY: LightSection = LightSection::Uniform(15);

#[derive(Debug, Clone, PartialEq)]
pub struct BlockEntityEntry {
    pub kind: i32,
    pub data: Option<Nbt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub sections: Vec<Section>,
    pub biomes: Vec<BiomeSection>,
    pub sky_light: Vec<LightSection>,
    pub block_light: Vec<LightSection>,
    pub block_entities: FxHashMap<(u8, i32, u8), BlockEntityEntry>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum WorldError {
    #[error("chunk sections: {0}")]
    Sections(String),
    #[error("block state id out of range")]
    BadState,
    #[error("biome id out of range")]
    BadBiome,
    #[error("invalid chunk light mask or array count")]
    BadLight,
}

fn mask_bit(mask: &[i64], bit: usize) -> bool {
    mask.get(bit / 64)
        .is_some_and(|&w| ((w as u64) & (1u64 << (bit % 64))) != 0)
}

/// Whether `apply_light_layer` would accept these arrays: one per mask bit,
/// each a full light array.
fn light_layer_valid(mask: &[i64], arrays: &[Vec<u8>]) -> bool {
    let set_bits: usize = mask.iter().map(|&w| (w as u64).count_ones() as usize).sum();
    set_bits == arrays.len() && arrays.iter().all(|a| a.len() == LIGHT_ARRAY_BYTES)
}

fn apply_light_layer(
    target: &mut [LightSection],
    mask: &[i64],
    empty_mask: &[i64],
    arrays: &[Vec<u8>],
) -> Result<(), WorldError> {
    let set_bits: usize = mask.iter().map(|&w| (w as u64).count_ones() as usize).sum();
    if set_bits != arrays.len() {
        return Err(WorldError::BadLight);
    }
    for (bit, slot) in target
        .iter_mut()
        .enumerate()
        .take(empty_mask.len().saturating_mul(64))
    {
        if mask_bit(empty_mask, bit) {
            *slot = LightSection::Uniform(0);
        }
    }
    let mut array_idx = 0usize;
    for bit in 0..mask.len().saturating_mul(64) {
        if mask_bit(mask, bit) {
            let section =
                LightSection::from_bytes(&arrays[array_idx]).ok_or(WorldError::BadLight)?;
            array_idx += 1;
            if let Some(slot) = target.get_mut(bit) {
                *slot = section;
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct World {
    pub dimension: Dimension,
    columns: FxHashMap<(i32, i32), Column>,
    pub entities: EntityStore,
    pub players: PlayerList,
    pub ui: UiState,
    pub inventory: InventoryState,
    pub registries: RegistryLookups,
    /// Chests whose lid swings as its own entity: the chunk mesh leaves their lid out.
    lidless: rustc_hash::FxHashSet<[i32; 3]>,
    /// The dimension type's `has_skylight`.
    has_sky_light: bool,
}

impl World {
    pub fn new(dimension: Dimension) -> Self {
        Self {
            dimension,
            columns: FxHashMap::default(),
            entities: EntityStore::new(),
            players: PlayerList::new(),
            ui: UiState::default(),
            inventory: InventoryState::default(),
            registries: RegistryLookups::empty(),
            lidless: Default::default(),
            has_sky_light: true,
        }
    }

    pub fn set_has_sky_light(&mut self, has_sky_light: bool) {
        self.has_sky_light = has_sky_light;
    }

    /// Where the sky light of a light section comes from: the section and, when every cell
    /// reads one of its layers, that layer. A vanilla server sends nothing for a section away
    /// from any block, and the real client reads there the bottom layer of the next section
    /// above that it has data for, or full light when there is none.
    pub fn sky_source<'a>(
        &self,
        column: &'a Column,
        section: usize,
    ) -> (&'a LightSection, Option<usize>) {
        match column.sky_light.get(section) {
            Some(LightSection::Absent) => {}
            Some(light) => return (light, None),
            None => return (&OPEN_SKY, None),
        }
        if !self.has_sky_light {
            return (&NO_SKY, None);
        }
        column.sky_light[section + 1..]
            .iter()
            .find(|light| !matches!(light, LightSection::Absent))
            .map_or((&OPEN_SKY, None), |light| (light, Some(0)))
    }

    /// Marks a chest as drawn without its lid by the chunk mesh (or not), true when that changed.
    pub fn set_lidless(&mut self, at: [i32; 3], lidless: bool) -> bool {
        if lidless {
            self.lidless.insert(at)
        } else {
            self.lidless.remove(&at)
        }
    }

    pub fn is_lidless(&self, at: [i32; 3]) -> bool {
        !self.lidless.is_empty() && self.lidless.contains(&at)
    }

    pub fn apply_registries(&mut self, session: &ConfiguredSession) -> Result<(), RegistryError> {
        self.registries = RegistryLookups::from_session(session)?;
        Ok(())
    }

    pub fn entity_name(&self, id: i32) -> Option<&str> {
        self.entities.entity_name(&self.registries, id)
    }

    pub fn entity_kind_name(&self, kind: i32) -> Option<&str> {
        self.registries.entity_type_name(kind)
    }

    pub fn entity_in_tag(&self, id: i32, tag: &str) -> bool {
        let Some(entity) = self.entities.get(id) else {
            return false;
        };
        self.registries.entity_type_in_tag(tag, entity.kind)
    }

    pub fn item_name(&self, item_id: i32) -> Option<&str> {
        self.registries.item_name(item_id)
    }

    pub fn held_item_name(&self) -> Option<&str> {
        self.inventory.held_item_name(&self.registries)
    }

    pub fn reset(&mut self, dimension: Dimension) {
        self.dimension = dimension;
        self.columns.clear();
        self.lidless.clear();
        self.entities.clear();
        self.inventory.open_container = None;
    }

    pub fn load_chunk(&mut self, chunk: &ChunkData) -> Result<(), WorldError> {
        let proto_sections = chunk
            .sections(self.dimension.sections())
            .map_err(|e| WorldError::Sections(e.to_string()))?;
        let sections = proto_sections
            .iter()
            .map(Section::from_protocol)
            .collect::<Option<Vec<_>>>()
            .ok_or(WorldError::BadState)?;
        let biomes = proto_sections
            .iter()
            .map(BiomeSection::from_protocol)
            .collect::<Option<Vec<_>>>()
            .ok_or(WorldError::BadBiome)?;
        let light_len = self.dimension.light_sections();
        let mut sky_light = vec![LightSection::Absent; light_len];
        let mut block_light = vec![LightSection::Uniform(0); light_len];
        apply_light_layer(
            &mut sky_light,
            &chunk.light.sky_mask,
            &chunk.light.empty_sky_mask,
            &chunk.light.sky,
        )?;
        apply_light_layer(
            &mut block_light,
            &chunk.light.block_mask,
            &chunk.light.empty_block_mask,
            &chunk.light.block,
        )?;
        let mut block_entities = FxHashMap::default();
        for entity in &chunk.block_entities {
            block_entities.insert(
                (entity.x & 15, i32::from(entity.y), entity.z & 15),
                BlockEntityEntry {
                    kind: entity.kind,
                    data: entity.data.clone(),
                },
            );
        }
        self.columns.insert(
            (chunk.x, chunk.z),
            Column {
                sections,
                biomes,
                sky_light,
                block_light,
                block_entities,
            },
        );
        Ok(())
    }

    /// Applies a Chunk Biomes packet to the columns that are loaded. Returns their positions.
    pub fn apply_chunk_biomes(
        &mut self,
        packet: &mako_protocol::v774::chunk::ChunkBiomes,
    ) -> Vec<(i32, i32)> {
        let mut changed = Vec::new();
        for chunk in &packet.chunks {
            let Some(column) = self.columns.get_mut(&(chunk.x, chunk.z)) else {
                continue;
            };
            for (slot, container) in column.biomes.iter_mut().zip(&chunk.biomes) {
                if let Some(section) = BiomeSection::from_container(container) {
                    *slot = section;
                }
            }
            changed.push((chunk.x, chunk.z));
        }
        changed
    }

    #[doc(hidden)]
    pub fn insert_column(&mut self, x: i32, z: i32, column: Column) {
        self.columns.insert((x, z), column);
    }

    pub fn unload(&mut self, x: i32, z: i32) -> bool {
        self.columns.remove(&(x, z)).is_some()
    }

    pub fn column(&self, x: i32, z: i32) -> Option<&Column> {
        self.columns.get(&(x, z))
    }

    pub fn len(&self) -> usize {
        self.columns.len()
    }

    /// The chunk positions of every loaded column.
    pub fn column_positions(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        self.columns.keys().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        let section = self.dimension.section_index(y)?;
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        let local_y = (y - self.dimension.min_y) as usize & 15;
        Some(
            column
                .sections
                .get(section)?
                .get((x & 15) as usize, local_y, (z & 15) as usize),
        )
    }

    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> bool {
        let Some(section) = self.dimension.section_index(y) else {
            return false;
        };
        let local_y = (y - self.dimension.min_y) as usize & 15;
        match self
            .columns
            .get_mut(&(x >> 4, z >> 4))
            .and_then(|c| c.sections.get_mut(section))
        {
            Some(s) => {
                s.set((x & 15) as usize, local_y, (z & 15) as usize, state);
                true
            }
            None => false,
        }
    }

    pub fn biome(&self, x: i32, y: i32, z: i32) -> Option<BiomeId> {
        let section = self.dimension.section_index(y)?;
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        let local_y = (y - self.dimension.min_y) as usize & 15;
        Some(column.biomes.get(section)?.get(
            ((x & 15) >> 2) as usize,
            local_y >> 2,
            ((z & 15) >> 2) as usize,
        ))
    }

    pub fn sky_light(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let (section, local_y) = self.dimension.light_section_index(y)?;
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        if section >= column.sky_light.len() {
            return None;
        }
        let (light, layer) = self.sky_source(column, section);
        Some(light.get(
            (x & 15) as usize,
            layer.unwrap_or(local_y),
            (z & 15) as usize,
        ))
    }

    /// Recomputes the sky light inside the box `min..=max` (and a ring of `margin` blocks round
    /// it in x and z) from the blocks `opaque` calls solid: a column with nothing solid above is
    /// 15, and light spreads sideways and down losing one level per block. The shot harness
    /// places blocks on the client alone, with no light update from a server; the real client
    /// then shades whatever stands under a roof. Cells above the box keep their light. Returns
    /// the sections (block coordinates divided by 16) whose light changed.
    pub fn relight_sky_box(
        &mut self,
        min: [i32; 3],
        max: [i32; 3],
        margin: i32,
        opaque: &dyn Fn(BlockState) -> bool,
    ) -> Vec<[i32; 3]> {
        self.relight_sky_box_dimmed(min, max, margin, opaque, &|_| false)
    }

    /// `relight_sky_box` where `dims` marks blocks (water) that take one level off the straight
    /// sky light that falls through them.
    pub fn relight_sky_box_dimmed(
        &mut self,
        min: [i32; 3],
        max: [i32; 3],
        margin: i32,
        opaque: &dyn Fn(BlockState) -> bool,
        dims: &dyn Fn(BlockState) -> bool,
    ) -> Vec<[i32; 3]> {
        let (x0, x1) = (min[0] - margin, max[0] + margin);
        let (z0, z1) = (min[2] - margin, max[2] + margin);
        let (y0, y1) = (min[1] - 1, max[1] + 16);
        let (nx, ny, nz) = (
            (x1 - x0 + 1) as usize,
            (y1 - y0 + 1) as usize,
            (z1 - z0 + 1) as usize,
        );
        if nx * ny * nz > 8_000_000 {
            return Vec::new();
        }
        let index = |x: usize, y: usize, z: usize| (y * nz + z) * nx + x;
        let mut level = vec![0u8; nx * ny * nz];
        let mut solid = vec![false; nx * ny * nz];
        let mut queue = std::collections::VecDeque::new();
        for z in 0..nz {
            for x in 0..nx {
                let mut open = true;
                let mut lost = 0u8;
                for y in (0..ny).rev() {
                    let at = [x0 + x as i32, y0 + y as i32, z0 + z as i32];
                    let state = self.block(at[0], at[1], at[2]);
                    let blocked = state.is_some_and(opaque);
                    let i = index(x, y, z);
                    solid[i] = blocked;
                    if blocked {
                        open = false;
                    } else if open {
                        if state.is_some_and(dims) {
                            lost = lost.saturating_add(1);
                        }
                        level[i] = 15u8.saturating_sub(lost);
                        if level[i] > 0 {
                            queue.push_back((x, y, z));
                        }
                    }
                }
            }
        }
        while let Some((x, y, z)) = queue.pop_front() {
            let here = level[index(x, y, z)];
            if here <= 1 {
                continue;
            }
            for (dx, dy, dz) in [
                (1i32, 0i32, 0i32),
                (-1, 0, 0),
                (0, 1, 0),
                (0, -1, 0),
                (0, 0, 1),
                (0, 0, -1),
            ] {
                let (Some(nx_), Some(ny_), Some(nz_)) = (
                    x.checked_add_signed(dx as isize).filter(|v| *v < nx),
                    y.checked_add_signed(dy as isize).filter(|v| *v < ny),
                    z.checked_add_signed(dz as isize).filter(|v| *v < nz),
                ) else {
                    continue;
                };
                let i = index(nx_, ny_, nz_);
                if !solid[i] && level[i] + 1 < here {
                    level[i] = here - 1;
                    queue.push_back((nx_, ny_, nz_));
                }
            }
        }
        let mut changed = Vec::new();
        for z in 0..nz {
            for x in 0..nx {
                for y in 0..ny {
                    let at = [x0 + x as i32, y0 + y as i32, z0 + z as i32];
                    let Some((section, local_y)) = self.dimension.light_section_index(at[1]) else {
                        continue;
                    };
                    let key = (at[0] >> 4, at[2] >> 4);
                    self.materialise_sky(key, section);
                    let Some(column) = self.columns.get_mut(&key) else {
                        continue;
                    };
                    let Some(light) = column.sky_light.get_mut(section) else {
                        continue;
                    };
                    let (lx, lz) = ((at[0] & 15) as usize, (at[2] & 15) as usize);
                    let new = level[index(x, y, z)];
                    if light.get(lx, local_y, lz) != new {
                        light.set(lx, local_y, lz, new);
                        let pos = [at[0] >> 4, at[1] >> 4, at[2] >> 4];
                        if !changed.contains(&pos) {
                            changed.push(pos);
                        }
                    }
                }
            }
        }
        changed
    }

    /// Writes down what an absent sky section reads, so that single cells of it can be changed.
    fn materialise_sky(&mut self, key: (i32, i32), section: usize) {
        let Some(column) = self.columns.get(&key) else {
            return;
        };
        if column.sky_light.get(section) != Some(&LightSection::Absent) {
            return;
        }
        let (source, layer) = self.sky_source(column, section);
        let mut filled = LightSection::Uniform(source.get(0, layer.unwrap_or(0), 0));
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    filled.set(x, y, z, source.get(x, layer.unwrap_or(y), z));
                }
            }
        }
        if let Some(column) = self.columns.get_mut(&key) {
            column.sky_light[section] = filled;
        }
    }

    /// Recomputes the block light inside `min..=max` plus `margin` round it, from the light
    /// `emission` gives each block: sources spread to the six neighbours and lose one level per
    /// block, solid blocks (`opaque`) stop it. The shot harness places `light` blocks and torches
    /// on the client alone, with no server light update. Returns the changed sections.
    pub fn relight_block_box(
        &mut self,
        min: [i32; 3],
        max: [i32; 3],
        margin: i32,
        opaque: &dyn Fn(BlockState) -> bool,
        emission: &dyn Fn(BlockState) -> u8,
    ) -> Vec<[i32; 3]> {
        let (x0, x1) = (min[0] - margin, max[0] + margin);
        let (y0, y1) = (min[1] - margin, max[1] + margin);
        let (z0, z1) = (min[2] - margin, max[2] + margin);
        let (nx, ny, nz) = (
            (x1 - x0 + 1) as usize,
            (y1 - y0 + 1) as usize,
            (z1 - z0 + 1) as usize,
        );
        if nx * ny * nz > 8_000_000 {
            return Vec::new();
        }
        let index = |x: usize, y: usize, z: usize| (y * nz + z) * nx + x;
        let mut level = vec![0u8; nx * ny * nz];
        let mut solid = vec![false; nx * ny * nz];
        let mut queue = std::collections::VecDeque::new();
        for y in 0..ny {
            for z in 0..nz {
                for x in 0..nx {
                    let at = [x0 + x as i32, y0 + y as i32, z0 + z as i32];
                    let Some(state) = self.block(at[0], at[1], at[2]) else {
                        continue;
                    };
                    let i = index(x, y, z);
                    solid[i] = opaque(state);
                    let source = emission(state).min(15);
                    if source > 0 {
                        level[i] = source;
                        queue.push_back((x, y, z));
                    }
                }
            }
        }
        while let Some((x, y, z)) = queue.pop_front() {
            let here = level[index(x, y, z)];
            if here <= 1 {
                continue;
            }
            for (dx, dy, dz) in [
                (1i32, 0i32, 0i32),
                (-1, 0, 0),
                (0, 1, 0),
                (0, -1, 0),
                (0, 0, 1),
                (0, 0, -1),
            ] {
                let (Some(ax), Some(ay), Some(az)) = (
                    x.checked_add_signed(dx as isize).filter(|v| *v < nx),
                    y.checked_add_signed(dy as isize).filter(|v| *v < ny),
                    z.checked_add_signed(dz as isize).filter(|v| *v < nz),
                ) else {
                    continue;
                };
                let i = index(ax, ay, az);
                if !solid[i] && level[i] + 1 < here {
                    level[i] = here - 1;
                    queue.push_back((ax, ay, az));
                }
            }
        }
        let mut changed = Vec::new();
        for z in 0..nz {
            for x in 0..nx {
                for y in 0..ny {
                    let at = [x0 + x as i32, y0 + y as i32, z0 + z as i32];
                    let Some((section, local_y)) = self.dimension.light_section_index(at[1]) else {
                        continue;
                    };
                    let Some(column) = self.columns.get_mut(&(at[0] >> 4, at[2] >> 4)) else {
                        continue;
                    };
                    let Some(light) = column.block_light.get_mut(section) else {
                        continue;
                    };
                    let (lx, lz) = ((at[0] & 15) as usize, (at[2] & 15) as usize);
                    let new = level[index(x, y, z)];
                    if light.get(lx, local_y, lz) != new {
                        light.set(lx, local_y, lz, new);
                        let pos = [at[0] >> 4, at[1] >> 4, at[2] >> 4];
                        if !changed.contains(&pos) {
                            changed.push(pos);
                        }
                    }
                }
            }
        }
        changed
    }

    pub fn block_light(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let (section, local_y) = self.dimension.light_section_index(y)?;
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        Some(
            column
                .block_light
                .get(section)?
                .get((x & 15) as usize, local_y, (z & 15) as usize),
        )
    }

    pub fn block_entity(&self, x: i32, y: i32, z: i32) -> Option<&BlockEntityEntry> {
        let column = self.columns.get(&(x >> 4, z >> 4))?;
        column
            .block_entities
            .get(&((x & 15) as u8, y, (z & 15) as u8))
    }

    /// The block entities within `radius` blocks (horizontally) of `x`, `z`, with their positions.
    pub fn block_entities_near(
        &self,
        x: f64,
        z: f64,
        radius: f64,
    ) -> impl Iterator<Item = ([i32; 3], &BlockEntityEntry)> {
        let min = (
            ((x - radius).floor() as i32) >> 4,
            ((z - radius).floor() as i32) >> 4,
        );
        let max = (
            ((x + radius).floor() as i32) >> 4,
            ((z + radius).floor() as i32) >> 4,
        );
        (min.0..=max.0).flat_map(move |cx| {
            (min.1..=max.1).flat_map(move |cz| {
                self.columns
                    .get(&(cx, cz))
                    .into_iter()
                    .flat_map(move |column| {
                        column
                            .block_entities
                            .iter()
                            .map(move |(&(lx, y, lz), entry)| {
                                (
                                    [(cx << 4) + i32::from(lx), y, (cz << 4) + i32::from(lz)],
                                    entry,
                                )
                            })
                    })
            })
        })
    }

    pub fn set_block_entity(&mut self, packet: &BlockEntityData) -> bool {
        let pos = packet.location;
        let Some(column) = self.columns.get_mut(&(pos.x >> 4, pos.z >> 4)) else {
            return false;
        };
        column.block_entities.insert(
            ((pos.x & 15) as u8, pos.y, (pos.z & 15) as u8),
            BlockEntityEntry {
                kind: packet.kind,
                data: packet.data.clone(),
            },
        );
        true
    }

    pub fn apply_block_update(&mut self, update: &BlockUpdate) -> Result<bool, WorldError> {
        let state = BlockState::try_from(update.block_state).map_err(|_| WorldError::BadState)?;
        Ok(self.set_block(
            update.location.x,
            update.location.y,
            update.location.z,
            state,
        ))
    }

    pub fn apply_section_blocks_update(&mut self, update: &SectionBlocksUpdate) -> usize {
        let Some(section_y_base) = update.section.y.checked_mul(16) else {
            return 0;
        };
        let Some(section_idx) = self.dimension.section_index(section_y_base) else {
            return 0;
        };
        let Some(column) = self.columns.get_mut(&(update.section.x, update.section.z)) else {
            return 0;
        };
        let Some(section) = column.sections.get_mut(section_idx) else {
            return 0;
        };
        for change in &update.records {
            section.set(
                usize::from(change.x & 15),
                usize::from(change.y & 15),
                usize::from(change.z & 15),
                change.state,
            );
        }
        update.records.len()
    }

    pub fn apply_light_update(&mut self, update: &UpdateLight) -> Result<bool, WorldError> {
        let Some(column) = self.columns.get_mut(&(update.chunk_x, update.chunk_z)) else {
            return Ok(false);
        };
        let light = &update.light;
        // Checked up front so a bad packet leaves the column untouched while
        // the good path writes in place.
        if !light_layer_valid(&light.sky_mask, &light.sky)
            || !light_layer_valid(&light.block_mask, &light.block)
        {
            return Err(WorldError::BadLight);
        }
        apply_light_layer(
            &mut column.sky_light,
            &light.sky_mask,
            &light.empty_sky_mask,
            &light.sky,
        )?;
        apply_light_layer(
            &mut column.block_light,
            &light.block_mask,
            &light.empty_block_mask,
            &light.block,
        )?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::Packet;
    use mako_protocol::codec::{write_i16, write_i32, write_i64, write_u8, write_var_int};
    use mako_protocol::v774::chunk::LightData;
    use mako_protocol::v774::play::{BlockPos, SectionBlockChange, SectionPos};

    use super::*;

    fn single(out: &mut Vec<u8>, count: i16, state: i32) {
        write_i16(out, count);
        write_u8(out, 0);
        write_var_int(out, state);
        write_u8(out, 0);
        write_var_int(out, 0);
    }

    fn flat_bottom(out: &mut Vec<u8>) {
        write_i16(out, 1024);
        write_u8(out, 4);
        write_var_int(out, 4);
        for id in [0, 85, 10, 9] {
            write_var_int(out, id);
        }
        let layer_index = [1u64, 2, 2, 3];
        for long in 0..256 {
            let y = long * 16 / 256;
            let index = layer_index.get(y).copied().unwrap_or(0);
            let mut value = 0u64;
            for slot in 0..16 {
                value |= index << (slot * 4);
            }
            write_i64(out, value as i64);
        }
        write_u8(out, 2);
        write_var_int(out, 2);
        write_var_int(out, 12);
        write_var_int(out, 27);
        let mut biome_long = 0u64;
        for slot in 0..32 {
            biome_long |= ((slot & 1) as u64) << (slot * 2);
        }
        write_i64(out, biome_long as i64);
        write_i64(out, 0);
    }

    fn flat_chunk(x: i32, z: i32) -> ChunkData {
        let mut bytes = vec![0x2c];
        write_i32(&mut bytes, x);
        write_i32(&mut bytes, z);
        write_var_int(&mut bytes, 0);
        let mut data = Vec::new();
        flat_bottom(&mut data);
        for _ in 1..Dimension::OVERWORLD.sections() {
            single(&mut data, 0, 0);
        }
        write_var_int(&mut bytes, data.len() as i32);
        bytes.extend_from_slice(&data);
        write_var_int(&mut bytes, 1);
        write_u8(&mut bytes, (5 << 4) | 9);
        write_i16(&mut bytes, -60);
        write_var_int(&mut bytes, 3);
        write_u8(&mut bytes, 0);

        write_var_int(&mut bytes, 1);
        write_i64(&mut bytes, (1i64 << 0) | (1i64 << 25));
        write_var_int(&mut bytes, 1);
        write_i64(&mut bytes, 1i64 << 1);
        write_var_int(&mut bytes, 0);
        write_var_int(&mut bytes, 0);

        write_var_int(&mut bytes, 2);
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend(std::iter::repeat_n(0x33u8, LIGHT_ARRAY_BYTES));
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend(std::iter::repeat_n(0xffu8, LIGHT_ARRAY_BYTES));

        let mut block_arr = vec![0u8; LIGHT_ARRAY_BYTES];
        block_arr[0] = 0x94;
        write_var_int(&mut bytes, 1);
        write_var_int(&mut bytes, LIGHT_ARRAY_BYTES as i32);
        bytes.extend_from_slice(&block_arr);

        ChunkData::decode(&bytes).unwrap()
    }

    #[test]
    fn chunk_biomes_replace_the_loaded_columns_biomes_only() {
        use mako_protocol::v774::chunk::{ChunkBiomeData, ChunkBiomes, PalettedContainer};
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        let before = world.biome(1, -64, 1).unwrap();
        let single_seven = PalettedContainer::read(&mut [0u8, 7].as_slice(), 64, 4).unwrap();
        let packet = ChunkBiomes {
            chunks: vec![
                ChunkBiomeData {
                    x: 0,
                    z: 0,
                    biomes: vec![single_seven.clone()],
                },
                ChunkBiomeData {
                    x: 9,
                    z: 9,
                    biomes: vec![single_seven],
                },
            ],
        };
        assert_eq!(world.apply_chunk_biomes(&packet), vec![(0, 0)]);
        assert_eq!(world.biome(1, -64, 1), Some(7));
        assert_ne!(before, 7);
        // The second section was not in the packet and keeps its biome.
        assert_eq!(world.biome(1, -48, 1), Some(0));
    }

    #[test]
    fn a_flat_chunk_reads_back_by_world_position() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(-1, 2)).unwrap();
        assert_eq!(world.len(), 1);
        assert_eq!(world.block(-16, -64, 32), Some(85));
        assert_eq!(world.block(-1, -63, 47), Some(10));
        assert_eq!(world.block(-8, -61, 40), Some(9));
        assert_eq!(world.block(-8, -60, 40), Some(AIR));
        assert_eq!(world.block(-8, 319, 40), Some(AIR));
        assert_eq!(world.block(-8, 320, 40), None);
        assert_eq!(world.block(-8, -65, 40), None);
        assert_eq!(world.block(0, -64, 32), None);
        let column = world.column(-1, 2).unwrap();
        assert!(
            matches!(column.sections[0], Section::Palette { ref palette, .. } if palette.len() == 4)
        );
        assert!(matches!(column.sections[1], Section::Uniform(AIR)));
        assert_eq!(world.biome(-16, -64, 32), Some(12));
        assert_eq!(world.biome(-12, -64, 32), Some(27));
        assert_eq!(world.biome(-8, -48, 40), Some(0));
        assert_eq!(world.sky_light(-16, -65, 32), Some(3));
        assert_eq!(world.sky_light(-16, -64, 32), Some(15));
        assert_eq!(world.sky_light(-16, 320, 32), Some(15));
        assert_eq!(world.sky_light(-16, 336, 32), None);
        assert_eq!(world.block_light(-16, -64, 32), Some(4));
        assert_eq!(world.block_light(-15, -64, 32), Some(9));
        assert_eq!(
            world.block_entity(-11, -60, 41),
            Some(&BlockEntityEntry {
                kind: 3,
                data: None
            })
        );
        assert!(world.unload(-1, 2));
        assert!(world.is_empty());
    }

    #[test]
    fn block_light_spreads_from_a_source_and_stops_at_solid_blocks() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        // State 1 stands for a light source (level 14), state 2 for a wall.
        assert!(world.set_block(3, 100, 4, 1));
        assert!(world.set_block(5, 100, 4, 2));
        let changed =
            world.relight_block_box([3, 100, 4], [3, 100, 4], 4, &|state| state == 2, &|state| {
                if state == 1 { 14 } else { 0 }
            });
        assert!(!changed.is_empty());
        assert_eq!(world.block_light(3, 100, 4), Some(14));
        assert_eq!(world.block_light(4, 100, 4), Some(13));
        assert_eq!(world.block_light(3, 100, 8), Some(10));
        assert_eq!(world.block_light(5, 100, 4), Some(0), "the wall");
        assert_eq!(
            world.block_light(6, 100, 4),
            Some(9),
            "round the wall, five steps"
        );
    }

    #[test]
    fn set_block_switches_storage_as_the_section_fills() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        assert!(world.set_block(3, 100, 4, 1));
        assert_eq!(world.block(3, 100, 4), Some(1));
        assert!(!world.set_block(16, 100, 4, 1));
        assert!(!world.set_block(3, 400, 4, 1));
        let mut states = Box::new([0u32; SECTION_BLOCKS]);
        for (i, s) in states.iter_mut().enumerate() {
            *s = i as u32;
        }
        let direct = Section::from_states(&states);
        assert!(matches!(direct, Section::Direct(_)));
        assert_eq!(direct.get(15, 15, 15), 4095);
        assert_eq!(
            Section::from_states(&Box::new([7; SECTION_BLOCKS])),
            Section::Uniform(7)
        );
    }

    /// The storage a section must use for these cells: the same variant and
    /// palette contents `from_states` picks, whatever order writes came in.
    fn assert_canonical(section: &Section, cells: &[BlockState; SECTION_BLOCKS]) {
        for (i, &want) in cells.iter().enumerate() {
            assert_eq!(section.get(i & 15, i >> 8, (i >> 4) & 15), want, "cell {i}");
        }
        let mut distinct: Vec<BlockState> = cells.to_vec();
        distinct.sort_unstable();
        distinct.dedup();
        match section {
            Section::Uniform(state) => assert_eq!(distinct, vec![*state]),
            Section::Palette { palette, indices } => {
                let mut sorted = palette.clone();
                sorted.sort_unstable();
                assert_eq!(sorted, distinct, "no missing or unused palette entries");
                assert!(indices.iter().all(|&i| usize::from(i) < palette.len()));
            }
            Section::Direct(_) => assert!(distinct.len() > SMALL_PALETTE),
        }
        assert_eq!(*section, Section::from_states(cells));
    }

    #[test]
    fn section_writes_keep_the_palette_exact() {
        let mut cells = [AIR; SECTION_BLOCKS];
        let mut section = Section::Uniform(AIR);
        let mut checks = 0u32;
        let mut put = |section: &mut Section, i: usize, state: BlockState| {
            section.set(i & 15, i >> 8, (i >> 4) & 15, state);
            cells[i] = state;
            // Every write early on, then a sample: a full check is slow.
            checks += 1;
            if checks < 64 || checks.is_multiple_of(97) || cells.iter().all(|&c| c == state) {
                assert_canonical(section, &cells);
            }
        };
        // Uniform to a two-entry palette, at the first cell and elsewhere.
        put(&mut section, 0, 5);
        put(&mut section, 0, AIR);
        assert!(matches!(section, Section::Uniform(AIR)));
        put(&mut section, 300, 5);
        // A state already in the palette; then the last use of a state goes.
        put(&mut section, 301, 5);
        put(&mut section, 300, AIR);
        put(&mut section, 301, AIR);
        assert!(matches!(section, Section::Uniform(AIR)));
        // A new state replacing the last use of another reuses its entry.
        put(&mut section, 7, 9);
        put(&mut section, 8, 10);
        put(&mut section, 7, 11);
        // Removing a middle entry renumbers the ones above it.
        put(&mut section, 9, 12);
        put(&mut section, 8, AIR);
        assert_eq!(section.get(9, 0, 0), 12);
        // A pseudo-random walk through many states, past the palette limit
        // and back.
        let mut seed = 0x2545_f491_u32;
        for step in 0..6_000u32 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let i = (seed as usize) % SECTION_BLOCKS;
            let state = if step < 4_000 { seed % 400 } else { seed % 3 };
            put(&mut section, i, state);
        }
        for i in 0..SECTION_BLOCKS {
            put(&mut section, i, 4);
        }
        assert!(matches!(section, Section::Uniform(4)));
    }

    #[test]
    fn a_chunk_with_the_wrong_height_is_refused() {
        let mut world = World::new(Dimension::NETHER);
        assert!(matches!(
            world.load_chunk(&flat_chunk(0, 0)),
            Err(WorldError::Sections(_))
        ));
        assert!(world.is_empty());
        assert_eq!(
            Dimension::from_min_y_height(-64, 384),
            Some(Dimension::OVERWORLD)
        );
        assert_eq!(Dimension::from_min_y_height(-3, 256), None);
        assert_eq!(Dimension::from_min_y_height(0, 0), None);
    }

    #[test]
    fn a_bad_light_update_leaves_the_column_unchanged() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(0, 0)).unwrap();
        let before = (world.sky_light(0, -64, 0), world.block_light(0, -64, 0));
        // A valid sky layer next to a block layer with a short array.
        let result = world.apply_light_update(&UpdateLight {
            chunk_x: 0,
            chunk_z: 0,
            light: LightData {
                sky_mask: vec![1i64 << 1],
                block_mask: vec![1i64 << 1],
                sky: vec![vec![0xFF; LIGHT_ARRAY_BYTES]],
                block: vec![vec![0xFF; 16]],
                ..LightData::default()
            },
        });
        assert!(matches!(result, Err(WorldError::BadLight)));
        assert_eq!(
            (world.sky_light(0, -64, 0), world.block_light(0, -64, 0)),
            before
        );
    }

    #[test]
    fn light_update_section_ys_follow_all_four_masks() {
        let light = LightData {
            sky_mask: vec![1i64 << 1],
            block_mask: vec![1i64 << 5],
            empty_sky_mask: vec![1i64 << 25 | 1],
            empty_block_mask: vec![1i64 << 5 | 1i64 << 40],
            ..LightData::default()
        };
        let ys: Vec<i32> = Dimension::OVERWORLD
            .light_update_section_ys(&light)
            .collect();
        // Bit 0 is the light section below the world (-5), bit 25 the one
        // above it (20); bit 40 lies past the column and is ignored.
        assert_eq!(ys, vec![-5, -4, 0, 20]);
        assert_eq!(
            Dimension::OVERWORLD
                .light_update_section_ys(&LightData::default())
                .count(),
            0
        );
    }

    #[test]
    fn updates_and_light_patches_keep_world_state_current() {
        let mut world = World::new(Dimension::OVERWORLD);
        world.load_chunk(&flat_chunk(-1, 2)).unwrap();

        assert!(
            world
                .apply_block_update(&BlockUpdate {
                    location: BlockPos {
                        x: -10,
                        y: -60,
                        z: 40,
                    },
                    block_state: 77,
                })
                .unwrap()
        );
        assert_eq!(world.block(-10, -60, 40), Some(77));
        assert!(matches!(
            world.apply_block_update(&BlockUpdate {
                location: BlockPos { x: 0, y: 0, z: 0 },
                block_state: -1,
            }),
            Err(WorldError::BadState)
        ));

        let updated = world.apply_section_blocks_update(&SectionBlocksUpdate {
            section: SectionPos { x: -1, y: -4, z: 2 },
            records: vec![
                SectionBlockChange {
                    x: 2,
                    y: 4,
                    z: 8,
                    state: 555,
                },
                SectionBlockChange {
                    x: 15,
                    y: 15,
                    z: 15,
                    state: 999,
                },
            ],
        });
        assert_eq!(updated, 2);
        assert_eq!(world.block(-14, -60, 40), Some(555));
        assert_eq!(world.block(-1, -49, 47), Some(999));

        assert!(world.set_block_entity(&BlockEntityData {
            location: BlockPos {
                x: -14,
                y: -60,
                z: 40,
            },
            kind: 8,
            data: Some(Nbt::String("sign".into())),
        }));
        assert_eq!(
            world.block_entity(-14, -60, 40),
            Some(&BlockEntityEntry {
                kind: 8,
                data: Some(Nbt::String("sign".into())),
            })
        );

        let light_ok = world
            .apply_light_update(&UpdateLight {
                chunk_x: -1,
                chunk_z: 2,
                light: LightData {
                    sky_mask: vec![1i64 << 1],
                    empty_sky_mask: vec![1i64 << 25],
                    sky: vec![vec![0x77; LIGHT_ARRAY_BYTES]],
                    ..LightData::default()
                },
            })
            .unwrap();
        assert!(light_ok);
        assert_eq!(world.sky_light(-16, -65, 32), Some(3));
        assert_eq!(world.sky_light(-16, -64, 32), Some(7));
        assert_eq!(world.sky_light(-16, 320, 32), Some(0));

        assert!(matches!(
            world.apply_light_update(&UpdateLight {
                chunk_x: -1,
                chunk_z: 2,
                light: LightData {
                    sky_mask: vec![1i64 << 1],
                    ..LightData::default()
                },
            }),
            Err(WorldError::BadLight)
        ));

        world.reset(Dimension::END);
        assert_eq!(world.dimension, Dimension::END);
        assert!(world.is_empty());
    }
}
