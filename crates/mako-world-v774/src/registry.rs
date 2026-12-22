use crate::environment::{self, Attributes, BiomeInfo};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use rustc_hash::FxHashMap;
use serde::Deserialize;

use mako_protocol::v774::ConfiguredSession;
use mako_protocol::v774::configuration::{
    MAX_REGISTRIES, MAX_REGISTRY_ENTRIES, MAX_TAG_ENTRIES, Registry, RegistryTags,
};
use mako_protocol::v774::nbt::Nbt;

use crate::tool::Tool;
use crate::{AIR, BlockState};

pub const MAX_REPORT_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_BLOCKS: usize = 8192;
pub const MAX_STATE_ID: u32 = 65_536;
pub const MAX_ITEMS: usize = 8192;
pub const MAX_ENTITY_TYPES: usize = 4096;
pub const MAX_ENTITY_TYPE_ID: u32 = 65_536;
pub const MAX_SOUND_EVENTS: usize = 4096;
pub const MAX_SOUND_EVENT_ID: u32 = 65_536;

pub const REGISTRY_BLOCK: &str = "minecraft:block";
pub const REGISTRY_ITEM: &str = "minecraft:item";
pub const REGISTRY_ENTITY_TYPE: &str = "minecraft:entity_type";
pub const REGISTRY_SOUND_EVENT: &str = "minecraft:sound_event";

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("registry report too large: {0} bytes")]
    FileTooLarge(u64),
    #[error("registry report json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("too many blocks: {0}")]
    TooManyBlocks(usize),
    #[error("block state id {0} out of range")]
    StateOutOfRange(u32),
    #[error("duplicate block state id {0}")]
    DuplicateState(u32),
    #[error("too many items: {0}")]
    TooManyItems(usize),
    #[error("too many entity types: {0}")]
    TooManyEntityTypes(usize),
    #[error("entity type id {0} out of range")]
    EntityTypeIdOutOfRange(u32),
    #[error("duplicate entity type id {0}")]
    DuplicateEntityType(u32),
    #[error("too many sound events: {0}")]
    TooManySoundEvents(usize),
    #[error("sound event id {0} out of range")]
    SoundEventIdOutOfRange(u32),
    #[error("duplicate sound event id {0}")]
    DuplicateSoundEvent(u32),
    #[error("too many registries: {0}")]
    TooManyRegistries(usize),
    #[error("too many registry entries: {0}")]
    TooManyEntries(usize),
    #[error("too many tags: {0}")]
    TooManyTags(usize),
    #[error("registry entry id {0} out of range")]
    ProtocolIdOutOfRange(u32),
}

fn read_report_bytes(path: &Path) -> Result<Vec<u8>, RegistryError> {
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    if len > MAX_REPORT_BYTES as u64 {
        return Err(RegistryError::FileTooLarge(len));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(MAX_REPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_REPORT_BYTES {
        return Err(RegistryError::FileTooLarge(bytes.len() as u64));
    }
    Ok(bytes)
}

fn strip_minecraft_prefix(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// Waterlogged blocks and the plants that always grow in water hold a water source.
pub fn holds_water(short_name: &str, properties: &[(Box<str>, Box<str>)]) -> bool {
    matches!(
        short_name,
        "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass"
    ) || properties
        .iter()
        .any(|(k, v)| k.as_ref() == "waterlogged" && v.as_ref() == "true")
}

/// The block a block-item places when its item id differs from the block id. These
/// exceptions are oracle-pinned: `place_redstone`, `place_wheat_seeds` and `place_string`
/// consume their main-hand item rather than passing to the offhand.
pub fn placed_block_name(item_name: &str) -> &str {
    match strip_minecraft_prefix(item_name) {
        "redstone" => "redstone_wire",
        "wheat_seeds" => "wheat",
        "string" => "tripwire",
        short => short,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockRenderClass {
    Air,
    Opaque,
    Cutout,
    Translucent,
    Liquid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntry {
    pub name: String,
    pub short_name: String,
    pub default_state: BlockState,
    pub render_class: BlockRenderClass,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockStateInfo {
    pub block: u16,
    pub properties: Box<[(Box<str>, Box<str>)]>,
    pub variant_key: Box<str>,
}

#[derive(Debug, Clone, Default)]
pub struct BlockRegistry {
    blocks: Vec<BlockEntry>,
    states: Vec<Option<BlockStateInfo>>,
    by_name: FxHashMap<String, u16>,
    by_state_name: FxHashMap<String, BlockState>,
    protocol_ids: Vec<i32>,
}

#[derive(Deserialize)]
struct RawBlock {
    #[serde(default)]
    states: Vec<RawState>,
}

#[derive(Deserialize)]
struct RawState {
    id: u32,
    #[serde(default)]
    default: bool,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}

impl BlockRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_file(path: &Path) -> Result<Self, RegistryError> {
        Self::from_blocks_report(&read_report_bytes(path)?)
    }

    pub fn from_blocks_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let raw: BTreeMap<String, RawBlock> = serde_json::from_slice(bytes)?;
        if raw.len() > MAX_BLOCKS {
            return Err(RegistryError::TooManyBlocks(raw.len()));
        }

        let mut max_id = 0u32;
        let mut any_state = false;
        for block in raw.values() {
            for state in &block.states {
                if state.id >= MAX_STATE_ID {
                    return Err(RegistryError::StateOutOfRange(state.id));
                }
                max_id = max_id.max(state.id);
                any_state = true;
            }
        }

        let mut blocks = Vec::with_capacity(raw.len());
        let mut by_name = FxHashMap::default();
        let mut by_state_name = FxHashMap::default();
        let mut states = if any_state {
            vec![None; max_id as usize + 1]
        } else {
            Vec::new()
        };

        for (name, raw_block) in raw {
            let Some(default_raw) = raw_block
                .states
                .iter()
                .find(|s| s.default)
                .or_else(|| raw_block.states.first())
            else {
                continue;
            };
            let block_index = blocks.len() as u16;
            let short_name = strip_minecraft_prefix(&name).to_string();
            let render_class = classify_render_class(&short_name);
            by_name.insert(name.clone(), block_index);
            blocks.push(BlockEntry {
                name,
                short_name,
                default_state: default_raw.id,
                render_class,
            });

            for state in raw_block.states {
                let slot = &mut states[state.id as usize];
                if slot.is_some() {
                    return Err(RegistryError::DuplicateState(state.id));
                }
                let variant_key = format_variant_key(&state.properties).into_boxed_str();
                let block_name = &blocks[usize::from(block_index)].name;
                let state_name = if variant_key.is_empty() {
                    block_name.clone()
                } else {
                    format!("{block_name}[{variant_key}]")
                };
                by_state_name.insert(state_name, state.id);
                let properties: Box<[(Box<str>, Box<str>)]> = state
                    .properties
                    .into_iter()
                    .map(|(k, v)| (k.into_boxed_str(), v.into_boxed_str()))
                    .collect();
                *slot = Some(BlockStateInfo {
                    block: block_index,
                    properties,
                    variant_key,
                });
            }
        }

        // Block state ids are handed out in block registry order, so a
        // block's network id is its rank by lowest state id.
        let mut first_state: Vec<(u32, usize)> = vec![(u32::MAX, 0); blocks.len()];
        for (index, entry) in first_state.iter_mut().enumerate() {
            entry.1 = index;
        }
        for (state, info) in states.iter().enumerate() {
            if let Some(info) = info
                && let Some(entry) = first_state.get_mut(usize::from(info.block))
            {
                entry.0 = entry.0.min(state as u32);
            }
        }
        first_state.sort_unstable();
        let mut protocol_ids = vec![0; blocks.len()];
        for (rank, (_, index)) in first_state.into_iter().enumerate() {
            protocol_ids[index] = rank as i32;
        }

        Ok(Self {
            blocks,
            states,
            by_name,
            by_state_name,
            protocol_ids,
        })
    }

    pub fn state(&self, id: BlockState) -> Option<&BlockStateInfo> {
        self.states.get(id as usize)?.as_ref()
    }

    pub fn property(&self, id: BlockState, key: &str) -> Option<&str> {
        self.state(id)?
            .properties
            .iter()
            .find(|(name, _)| name.as_ref() == key)
            .map(|(_, value)| value.as_ref())
    }

    pub fn block(&self, id: BlockState) -> Option<&BlockEntry> {
        let info = self.state(id)?;
        self.blocks.get(usize::from(info.block))
    }

    pub fn block_protocol_id(&self, id: BlockState) -> Option<i32> {
        let block = self.state(id)?.block;
        self.protocol_ids.get(usize::from(block)).copied()
    }

    pub fn block_name(&self, id: BlockState) -> Option<&str> {
        self.block(id).map(|b| b.name.as_str())
    }

    pub fn short_name(&self, id: BlockState) -> Option<&str> {
        self.block(id).map(|b| b.short_name.as_str())
    }

    pub fn render_class(&self, id: BlockState) -> BlockRenderClass {
        match self.block(id) {
            Some(entry) => entry.render_class,
            None if id == AIR => BlockRenderClass::Air,
            None => BlockRenderClass::Opaque,
        }
    }

    pub fn is_air(&self, id: BlockState) -> bool {
        self.render_class(id) == BlockRenderClass::Air
    }

    /// Whether placement into this state replaces it rather than using the adjacent cell.
    /// minecraft.wiki/w/Block_properties and minecraft.wiki/w/Block_tag list these
    /// replaceable blocks; the 1.21.11 oracle pins short grass and one-layer snow in
    /// `replace_short_grass_stone` and `replace_snow_layer_stone`.
    pub fn is_replaceable(&self, id: BlockState) -> bool {
        if self.is_air(id) {
            return true;
        }
        match self.short_name(id) {
            Some(
                "water" | "lava" | "bubble_column" | "bush" | "dead_bush" | "fern" | "large_fern"
                | "fire" | "soul_fire" | "glow_lichen" | "hanging_roots" | "leaf_litter" | "light"
                | "nether_sprouts" | "red_shrub" | "resin_clump" | "crimson_roots" | "warped_roots"
                | "seagrass" | "tall_seagrass" | "short_dry_grass" | "short_grass"
                | "tall_dry_grass" | "structure_void" | "tall_grass" | "vine",
            ) => true,
            Some("snow") => self.state(id).is_some_and(|info| {
                info.properties
                    .iter()
                    .any(|(name, value)| name.as_ref() == "layers" && value.as_ref() == "1")
            }),
            _ => false,
        }
    }

    pub fn default_state(&self, name: &str) -> Option<BlockState> {
        let idx = if name.contains(':') {
            self.by_name.get(name).copied()
        } else {
            self.by_name
                .get(name)
                .copied()
                .or_else(|| self.by_name.get(&format!("minecraft:{name}")).copied())
        }?;
        Some(self.blocks[usize::from(idx)].default_state)
    }

    pub fn state_name(&self, id: BlockState) -> Option<String> {
        let info = self.state(id)?;
        let name = &self.blocks[usize::from(info.block)].name;
        if info.variant_key.is_empty() {
            Some(name.clone())
        } else {
            Some(format!("{name}[{}]", info.variant_key))
        }
    }

    pub fn state_by_name(&self, name: &str) -> Option<BlockState> {
        if !name.contains(':') {
            return self.by_state_name.get(name).copied().or_else(|| {
                self.by_state_name
                    .get(&format!("minecraft:{name}"))
                    .copied()
            });
        }
        self.by_state_name.get(name).copied()
    }

    pub fn state_count(&self) -> usize {
        self.states.len()
    }

    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }
}

fn format_variant_key(properties: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    for (i, (k, v)) in properties.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(k);
        out.push('=');
        out.push_str(v);
    }
    out
}

fn classify_render_class(short_name: &str) -> BlockRenderClass {
    if matches!(short_name, "air" | "cave_air" | "void_air") {
        return BlockRenderClass::Air;
    }
    if matches!(short_name, "water" | "lava" | "bubble_column") {
        return BlockRenderClass::Liquid;
    }
    if matches!(
        short_name,
        "ice" | "frosted_ice" | "slime_block" | "honey_block" | "nether_portal" | "tinted_glass"
    ) || short_name.ends_with("_stained_glass")
        || short_name.ends_with("_stained_glass_pane")
    {
        return BlockRenderClass::Translucent;
    }
    if short_name.starts_with("potted_")
        || [
            "_leaves",
            "_sapling",
            "_door",
            "_trapdoor",
            "_bars",
            "_rail",
            "_torch",
            "_lantern",
            "_flower",
            "_tulip",
            "_mushroom",
            "_coral",
            "_coral_fan",
            "_vine",
            "_vines",
            "_vines_plant",
            "_bush",
            "_fern",
            "_grass",
            "_roots",
            "_sprouts",
            "_blossom",
            "_carpet",
            "_copper_grate",
            "_amethyst_bud",
        ]
        .iter()
        .any(|suffix| short_name.ends_with(suffix))
        || matches!(
            short_name,
            "glass"
                | "glass_pane"
                | "iron_bars"
                | "vine"
                | "ladder"
                | "cobweb"
                | "sugar_cane"
                | "cactus"
                | "rail"
                | "torch"
                | "soul_torch"
                | "redstone_torch"
                | "redstone_wire"
                | "tripwire"
                | "fire"
                | "soul_fire"
                | "lily_pad"
                | "wheat"
                | "carrots"
                | "potatoes"
                | "beetroots"
                | "nether_wart"
                | "sweet_berry_bush"
                | "glow_lichen"
                | "sculk_vein"
                | "tall_grass"
                | "short_grass"
                | "fern"
                | "large_fern"
                | "dead_bush"
                | "dandelion"
                | "poppy"
                | "blue_orchid"
                | "allium"
                | "azure_bluet"
                | "oxeye_daisy"
                | "cornflower"
                | "lily_of_the_valley"
                | "wither_rose"
                | "sunflower"
                | "lilac"
                | "rose_bush"
                | "peony"
                | "spawner"
                | "trial_spawner"
                | "vault"
                | "chain"
                | "iron_chain"
                | "barrier"
                | "light"
                | "scaffolding"
                | "bamboo"
                | "bamboo_sapling"
                | "seagrass"
                | "tall_seagrass"
                | "kelp"
                | "kelp_plant"
                | "beacon"
                | "end_rod"
                | "amethyst_cluster"
                | "pointed_dripstone"
                | "big_dripleaf"
                | "small_dripleaf"
                | "mangrove_propagule"
                | "chorus_plant"
                | "chorus_flower"
                | "copper_grate"
        )
    {
        return BlockRenderClass::Cutout;
    }
    BlockRenderClass::Opaque
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemEntry {
    pub name: String,
    pub short_name: String,
    pub max_stack_size: i32,
    pub max_damage: i32,
    pub is_food: bool,
    pub is_equippable: bool,
    pub is_damageable: bool,
    pub tool: Option<Tool>,
    pub components: serde_json::Map<String, serde_json::Value>,
}

impl ItemEntry {
    /// Whether the report describes the item form of a block. The generated item report
    /// names most of those translations `block.minecraft.*`; wheat shows why the registry-name
    /// match alone is not enough, because its crop block is also `minecraft:wheat` while
    /// the item translation is `item.minecraft.wheat`. Nether wart and resin clumps are
    /// pinned exceptions with item translations that place their same-named blocks;
    /// redstone, wheat seeds and string are pinned exceptions whose block ids differ
    /// (`place_redstone`, `place_wheat_seeds` and `place_string`).
    pub fn is_block_item(&self) -> bool {
        matches!(
            self.short_name.as_str(),
            "nether_wart" | "resin_clump" | "redstone" | "wheat_seeds" | "string"
        ) || self
            .components
            .get("minecraft:item_name")
            .and_then(|name| name.get("translate"))
            .and_then(serde_json::Value::as_str)
            .is_some_and(|key| key.starts_with("block.minecraft."))
    }
}

#[derive(Debug, Clone, Default)]
pub struct ItemRegistry {
    items: Vec<ItemEntry>,
    by_name: FxHashMap<String, u16>,
}

#[derive(Deserialize)]
struct RawItem {
    #[serde(default)]
    components: serde_json::Value,
}

fn components_map(value: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    match value {
        serde_json::Value::Object(map) => map,
        serde_json::Value::Array(list) => list
            .into_iter()
            .filter_map(|entry| {
                let kind = entry.get("type")?.as_str()?.to_string();
                let value = entry.get("value").cloned()?;
                Some((kind, value))
            })
            .collect(),
        _ => serde_json::Map::new(),
    }
}

fn component_i64(
    components: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Option<i64> {
    components.get(key)?.as_i64()
}

impl ItemRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Reads `items.json` and, when `registries.json` sits next to it, puts
    /// the items in network id order. Without it the order is alphabetical.
    pub fn from_file(path: &Path) -> Result<Self, RegistryError> {
        let items = Self::from_items_report(&read_report_bytes(path)?)?;
        let registries = path.with_file_name("registries.json");
        if !registries.is_file() {
            return Ok(items);
        }
        let names = ReportNames::from_file(&registries, &[REGISTRY_ITEM])?;
        Ok(match names.first() {
            Some(order) if !order.is_empty() => items.in_network_order(order),
            _ => items,
        })
    }

    pub fn in_network_order(self, order: &ReportNames) -> Self {
        let mut slots: Vec<Option<ItemEntry>> = self.items.into_iter().map(Some).collect();
        let mut items = Vec::with_capacity(slots.len());
        for name in order.names.iter().flatten() {
            if let Some(slot) = self.by_name.get(name.as_ref())
                && let Some(entry) = slots[usize::from(*slot)].take()
            {
                items.push(entry);
            }
        }
        items.extend(slots.into_iter().flatten());
        let by_name = items
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.name.clone(), index as u16))
            .collect();
        Self { items, by_name }
    }

    pub fn from_items_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let raw: BTreeMap<String, RawItem> = serde_json::from_slice(bytes)?;
        if raw.len() > MAX_ITEMS {
            return Err(RegistryError::TooManyItems(raw.len()));
        }

        let mut items = Vec::with_capacity(raw.len());
        let mut by_name = FxHashMap::default();
        for (name, raw_item) in raw {
            let components = components_map(raw_item.components);
            let max_stack_size = component_i64(&components, "minecraft:max_stack_size")
                .map(|v| v.clamp(1, 99) as i32)
                .unwrap_or(64);
            let max_damage = component_i64(&components, "minecraft:max_damage")
                .map(|v| v.clamp(0, i64::from(i32::MAX)) as i32)
                .unwrap_or(0);
            by_name.insert(name.clone(), items.len() as u16);
            items.push(ItemEntry {
                short_name: strip_minecraft_prefix(&name).to_string(),
                name,
                max_stack_size,
                max_damage,
                is_food: components.contains_key("minecraft:consumable")
                    || components.contains_key("minecraft:food"),
                is_equippable: components.contains_key("minecraft:equippable"),
                is_damageable: components.contains_key("minecraft:max_damage"),
                tool: components.get("minecraft:tool").map(Tool::from_component),
                components,
            });
        }
        Ok(Self { items, by_name })
    }

    /// Builds a registry from `(name, max stack size, components)` in network id order.
    pub fn from_listing(
        listing: impl IntoIterator<Item = (String, i32, serde_json::Map<String, serde_json::Value>)>,
    ) -> Self {
        let mut items = Vec::new();
        let mut by_name = FxHashMap::default();
        for (name, max_stack_size, components) in listing {
            by_name.insert(name.clone(), items.len() as u16);
            items.push(ItemEntry {
                short_name: strip_minecraft_prefix(&name).to_string(),
                name,
                max_stack_size,
                max_damage: component_i64(&components, "minecraft:max_damage")
                    .and_then(|v| i32::try_from(v).ok())
                    .unwrap_or(0),
                is_food: false,
                is_equippable: components.contains_key("minecraft:equippable"),
                is_damageable: components.contains_key("minecraft:max_damage"),
                tool: None,
                components,
            });
        }
        Self { items, by_name }
    }

    pub fn item(&self, index: u16) -> Option<&ItemEntry> {
        self.items.get(usize::from(index))
    }

    pub fn name(&self, index: u16) -> Option<&str> {
        self.item(index).map(|i| i.name.as_str())
    }

    pub fn index(&self, name: &str) -> Option<u16> {
        if name.contains(':') {
            self.by_name.get(name).copied()
        } else {
            self.by_name
                .get(name)
                .copied()
                .or_else(|| self.by_name.get(&format!("minecraft:{name}")).copied())
        }
    }

    pub fn by_name(&self, name: &str) -> Option<&ItemEntry> {
        self.item(self.index(name)?)
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    /// The item an item leaves behind when it is used up in a recipe (a
    /// bucket for milk, a bowl for stew), from its `use_remainder` component.
    pub fn use_remainder(&self, index: u16) -> Option<u16> {
        let name = self
            .item(index)?
            .components
            .get("minecraft:use_remainder")?
            .get("id")?
            .as_str()?;
        self.index(name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntityTypeEntry {
    pub name: String,
    pub short_name: String,
    pub id: u32,
    pub width: Option<f32>,
    pub height: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct EntityTypeRegistry {
    types: Vec<Option<EntityTypeEntry>>,
    by_name: FxHashMap<String, u32>,
}

#[derive(Deserialize, Default)]
struct RawRegistrySection {
    #[serde(default)]
    entries: BTreeMap<String, RawEntityType>,
}

#[derive(Deserialize)]
struct RawEntityType {
    protocol_id: u32,
    #[serde(default)]
    width: Option<f32>,
    #[serde(default)]
    height: Option<f32>,
}

#[derive(Deserialize)]
struct RawRegistries {
    #[serde(default, rename = "minecraft:entity_type")]
    entity_type: RawRegistrySection,
}

impl EntityTypeRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_file(path: &Path) -> Result<Self, RegistryError> {
        Self::from_registries_report(&read_report_bytes(path)?)
    }

    pub fn from_registries_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let raw: RawRegistries = serde_json::from_slice(bytes)?;
        let entries = raw.entity_type.entries;
        if entries.len() > MAX_ENTITY_TYPES {
            return Err(RegistryError::TooManyEntityTypes(entries.len()));
        }

        let mut max_id = 0u32;
        let mut any = false;
        for entry in entries.values() {
            if entry.protocol_id >= MAX_ENTITY_TYPE_ID {
                return Err(RegistryError::EntityTypeIdOutOfRange(entry.protocol_id));
            }
            max_id = max_id.max(entry.protocol_id);
            any = true;
        }

        let mut types = if any {
            vec![None; max_id as usize + 1]
        } else {
            Vec::new()
        };
        let mut by_name = FxHashMap::default();
        for (name, raw) in entries {
            let slot = &mut types[raw.protocol_id as usize];
            if slot.is_some() {
                return Err(RegistryError::DuplicateEntityType(raw.protocol_id));
            }
            by_name.insert(name.clone(), raw.protocol_id);
            *slot = Some(EntityTypeEntry {
                short_name: strip_minecraft_prefix(&name).to_string(),
                name,
                id: raw.protocol_id,
                width: raw.width,
                height: raw.height,
            });
        }
        Ok(Self { types, by_name })
    }

    pub fn entity_type(&self, id: u32) -> Option<&EntityTypeEntry> {
        self.types.get(id as usize)?.as_ref()
    }

    pub fn name(&self, id: u32) -> Option<&str> {
        self.entity_type(id).map(|e| e.name.as_str())
    }

    pub fn short_name(&self, id: u32) -> Option<&str> {
        self.entity_type(id).map(|e| e.short_name.as_str())
    }

    pub fn size(&self, id: u32) -> Option<(f32, f32)> {
        let entry = self.entity_type(id)?;
        Some((entry.width?, entry.height?))
    }

    pub fn id(&self, name: &str) -> Option<u32> {
        if name.contains(':') {
            self.by_name.get(name).copied()
        } else {
            self.by_name
                .get(name)
                .copied()
                .or_else(|| self.by_name.get(&format!("minecraft:{name}")).copied())
        }
    }

    pub fn by_name(&self, name: &str) -> Option<&EntityTypeEntry> {
        self.entity_type(self.id(name)?)
    }

    pub fn entity_type_count(&self) -> usize {
        self.types.len()
    }
}

#[derive(Debug, Clone, Default)]
pub struct SoundEventRegistry {
    names: Vec<Option<Box<str>>>,
}

#[derive(Deserialize, Default)]
struct RawSoundEventSection {
    #[serde(default)]
    entries: BTreeMap<String, RawSoundEvent>,
}

#[derive(Deserialize)]
struct RawSoundEvent {
    protocol_id: u32,
}

#[derive(Deserialize)]
struct RawSoundRegistries {
    #[serde(default, rename = "minecraft:sound_event")]
    sound_event: RawSoundEventSection,
}

impl SoundEventRegistry {
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_file(path: &Path) -> Result<Self, RegistryError> {
        Self::from_registries_report(&read_report_bytes(path)?)
    }

    pub fn from_registries_report(bytes: &[u8]) -> Result<Self, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let raw: RawSoundRegistries = serde_json::from_slice(bytes)?;
        let entries = raw.sound_event.entries;
        if entries.len() > MAX_SOUND_EVENTS {
            return Err(RegistryError::TooManySoundEvents(entries.len()));
        }

        let mut max_id = 0u32;
        let mut any = false;
        for entry in entries.values() {
            if entry.protocol_id >= MAX_SOUND_EVENT_ID {
                return Err(RegistryError::SoundEventIdOutOfRange(entry.protocol_id));
            }
            max_id = max_id.max(entry.protocol_id);
            any = true;
        }

        let mut names = if any {
            vec![None; max_id as usize + 1]
        } else {
            Vec::new()
        };
        for (name, raw) in entries {
            let slot = &mut names[raw.protocol_id as usize];
            if slot.is_some() {
                return Err(RegistryError::DuplicateSoundEvent(raw.protocol_id));
            }
            *slot = Some(name.into_boxed_str());
        }
        Ok(Self { names })
    }

    pub fn name(&self, id: i32) -> Option<&str> {
        let index = usize::try_from(id).ok()?;
        self.names.get(index)?.as_deref()
    }

    pub fn sound_event_count(&self) -> usize {
        self.names.len()
    }
}

/// Names by network id of built-in registries the server never sends, read
/// from the player's own `registries.json`.
#[derive(Debug, Clone, Default)]
pub struct ReportNames {
    names: Vec<Option<Box<str>>>,
}

#[derive(Deserialize, Default)]
struct RawNamesSection {
    #[serde(default)]
    entries: BTreeMap<String, RawSoundEvent>,
}

impl ReportNames {
    pub fn from_file(path: &Path, registries: &[&str]) -> Result<Vec<Self>, RegistryError> {
        Self::from_registries_report(&read_report_bytes(path)?, registries)
    }

    pub fn from_registries_report(
        bytes: &[u8],
        registries: &[&str],
    ) -> Result<Vec<Self>, RegistryError> {
        if bytes.len() > MAX_REPORT_BYTES {
            return Err(RegistryError::FileTooLarge(bytes.len() as u64));
        }
        let mut raw: BTreeMap<String, RawNamesSection> = serde_json::from_slice(bytes)?;
        registries
            .iter()
            .map(|registry| {
                let entries = raw.remove(*registry).unwrap_or_default().entries;
                if entries.len() > MAX_REGISTRY_ENTRIES {
                    return Err(RegistryError::TooManyEntries(entries.len()));
                }
                let mut names = vec![None; entries.len()];
                for (name, entry) in entries {
                    let slot = usize::try_from(entry.protocol_id)
                        .ok()
                        .and_then(|id| names.get_mut(id))
                        .ok_or(RegistryError::ProtocolIdOutOfRange(entry.protocol_id))?;
                    *slot = Some(name.into_boxed_str());
                }
                Ok(Self { names })
            })
            .collect()
    }

    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            names: names.into_iter().map(|name| Some(name.into())).collect(),
        }
    }

    pub fn name(&self, id: i32) -> Option<&str> {
        let index = usize::try_from(id).ok()?;
        self.names.get(index)?.as_deref()
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
struct RegistryOrder {
    names: Vec<Box<str>>,
    by_name: FxHashMap<Box<str>, u32>,
}

#[derive(Debug, Clone, Default)]
pub struct RegistryLookups {
    songs: Vec<JukeboxSong>,
    orders: FxHashMap<String, RegistryOrder>,
    tags: FxHashMap<String, FxHashMap<String, Box<[i32]>>>,
    /// Highest level of each enchantment, by registry id, from the server's registry data.
    enchantment_max_levels: Vec<i32>,
    /// By biome registry id; `None` where the server sent no data.
    biomes: Vec<Option<BiomeInfo>>,
    /// By dimension type registry id.
    dimension_types: Vec<Attributes>,
}

pub const REGISTRY_JUKEBOX_SONG: &str = "minecraft:jukebox_song";

/// A jukebox song from the server's registry: the sound it plays and the title shown.
#[derive(Debug, Clone, PartialEq)]
pub struct JukeboxSong {
    pub sound_event: String,
    pub description: Nbt,
}

fn jukebox_song(data: &Nbt) -> Option<JukeboxSong> {
    let sound = data.get("sound_event")?;
    let sound_event = match sound {
        Nbt::String(name) => name.as_str(),
        other => other.get("sound_id")?.as_str()?,
    };
    Some(JukeboxSong {
        sound_event: strip_minecraft_prefix(sound_event).to_string(),
        description: data.get("description")?.clone(),
    })
}

impl RegistryLookups {
    /// What the server said about the biome with registry id `id`.
    pub fn biome_info(&self, id: i32) -> Option<&BiomeInfo> {
        self.biomes.get(usize::try_from(id).ok()?)?.as_ref()
    }

    pub fn dimension_attributes(&self, id: i32) -> Option<&Attributes> {
        self.dimension_types.get(usize::try_from(id).ok()?)
    }

    /// The song with registry id `id`, `None` for an unknown id.
    pub fn jukebox_song(&self, id: i32) -> Option<&JukeboxSong> {
        self.songs.get(usize::try_from(id).ok()?)
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn from_session(session: &ConfiguredSession) -> Result<Self, RegistryError> {
        Self::from_registries(&session.registries, &session.tags)
    }

    pub fn from_registries(
        registries: &[Registry],
        tags: &[RegistryTags],
    ) -> Result<Self, RegistryError> {
        if registries.len() > MAX_REGISTRIES {
            return Err(RegistryError::TooManyRegistries(registries.len()));
        }
        let mut orders = FxHashMap::default();
        let mut songs = Vec::new();
        let mut enchantment_max_levels = Vec::new();
        let mut biomes = Vec::new();
        let mut dimension_types = Vec::new();
        for registry in registries {
            if registry.id == "minecraft:enchantment" {
                for entry in &registry.entries {
                    let max = entry
                        .data
                        .as_ref()
                        .and_then(|data| data.get("max_level"))
                        .and_then(|level| match level {
                            Nbt::Int(v) => Some(*v),
                            Nbt::Byte(v) => Some(i32::from(*v)),
                            Nbt::Short(v) => Some(i32::from(*v)),
                            _ => None,
                        });
                    enchantment_max_levels.push(max.unwrap_or(1));
                }
            }
            if registry.entries.len() > MAX_REGISTRY_ENTRIES {
                return Err(RegistryError::TooManyEntries(registry.entries.len()));
            }
            if registry.id == "minecraft:worldgen/biome" {
                biomes = registry
                    .entries
                    .iter()
                    .map(|entry| entry.data.as_ref().and_then(environment::biome_info))
                    .collect();
            }
            if registry.id == "minecraft:dimension_type" {
                dimension_types = registry
                    .entries
                    .iter()
                    .map(|entry| {
                        entry
                            .data
                            .as_ref()
                            .map(environment::attributes)
                            .unwrap_or_default()
                    })
                    .collect();
            }
            if registry.id == REGISTRY_JUKEBOX_SONG {
                for entry in &registry.entries {
                    songs.push(
                        entry
                            .data
                            .as_ref()
                            .and_then(jukebox_song)
                            .unwrap_or(JukeboxSong {
                                sound_event: String::new(),
                                description: Nbt::String(String::new()),
                            }),
                    );
                }
            }
            let mut order = RegistryOrder {
                names: Vec::with_capacity(registry.entries.len()),
                by_name: FxHashMap::default(),
            };
            for entry in &registry.entries {
                let id = order.names.len() as u32;
                order.by_name.insert(entry.id.as_str().into(), id);
                order.names.push(entry.id.as_str().into());
            }
            orders.insert(registry.id.clone(), order);
        }
        if tags.len() > MAX_REGISTRIES {
            return Err(RegistryError::TooManyRegistries(tags.len()));
        }
        let mut tag_map: FxHashMap<String, FxHashMap<String, Box<[i32]>>> = FxHashMap::default();
        for registry in tags {
            if registry.tags.len() > MAX_REGISTRY_ENTRIES {
                return Err(RegistryError::TooManyTags(registry.tags.len()));
            }
            let mut sets = FxHashMap::default();
            for tag in &registry.tags {
                if tag.entries.len() > MAX_TAG_ENTRIES {
                    return Err(RegistryError::TooManyEntries(tag.entries.len()));
                }
                sets.insert(tag.name.clone(), tag.entries.as_slice().into());
            }
            tag_map.insert(registry.registry.clone(), sets);
        }
        Ok(Self {
            songs,
            orders,
            tags: tag_map,
            enchantment_max_levels,
            biomes,
            dimension_types,
        })
    }

    /// Replaces the names of one registry, in id order. The dev shot harness uses it to give a
    /// hosted world the whole entity type list, which the small integrated server does not send.
    pub fn set_names(&mut self, registry: &str, names: &[String]) {
        let order = RegistryOrder {
            names: names.iter().map(|n| n.as_str().into()).collect(),
            by_name: names
                .iter()
                .enumerate()
                .map(|(id, n)| (n.as_str().into(), id as u32))
                .collect(),
        };
        self.orders.insert(registry.to_string(), order);
    }

    /// Sets the contents of one tag (registry ids, in the tag's order). The dev shot harness
    /// uses it to give a hosted world the tags the small integrated server does not send.
    pub fn set_tag(&mut self, registry: &str, tag: &str, ids: &[i32]) {
        self.tags
            .entry(registry.to_string())
            .or_default()
            .insert(tag.to_string(), ids.into());
    }

    pub fn entries(&self, registry: &str) -> usize {
        self.orders.get(registry).map_or(0, |o| o.names.len())
    }

    pub fn name(&self, registry: &str, id: i32) -> Option<&str> {
        let index = usize::try_from(id).ok()?;
        self.orders
            .get(registry)?
            .names
            .get(index)
            .map(|n| n.as_ref())
    }

    pub fn id(&self, registry: &str, name: &str) -> Option<u32> {
        let order = self.orders.get(registry)?;
        if name.contains(':') {
            order.by_name.get(name).copied()
        } else {
            order.by_name.get(name).copied().or_else(|| {
                order
                    .by_name
                    .get(format!("minecraft:{name}").as_str())
                    .copied()
            })
        }
    }

    /// The highest level of enchantment `id`, if the server sent it.
    pub fn enchantment_max_level(&self, id: i32) -> Option<i32> {
        self.enchantment_max_levels
            .get(usize::try_from(id).ok()?)
            .copied()
    }

    pub fn item_name(&self, id: i32) -> Option<&str> {
        self.name(REGISTRY_ITEM, id)
    }

    pub fn block_name(&self, id: i32) -> Option<&str> {
        self.name(REGISTRY_BLOCK, id)
    }

    pub fn entity_type_name(&self, id: i32) -> Option<&str> {
        self.name(REGISTRY_ENTITY_TYPE, id)
    }

    pub fn item_id(&self, name: &str) -> Option<u32> {
        self.id(REGISTRY_ITEM, name)
    }

    pub fn block_id(&self, name: &str) -> Option<u32> {
        self.id(REGISTRY_BLOCK, name)
    }

    pub fn entity_type_id(&self, name: &str) -> Option<u32> {
        self.id(REGISTRY_ENTITY_TYPE, name)
    }

    pub fn tag(&self, registry: &str, name: &str) -> Option<&[i32]> {
        let sets = self.tags.get(registry)?;
        let tag = if name.contains(':') {
            sets.get(name)
        } else {
            sets.get(name)
                .or_else(|| sets.get(&format!("minecraft:{name}")))
        }?;
        Some(tag.as_ref())
    }

    pub fn item_tag(&self, name: &str) -> Option<&[i32]> {
        self.tag(REGISTRY_ITEM, name)
    }

    pub fn block_tag(&self, name: &str) -> Option<&[i32]> {
        self.tag(REGISTRY_BLOCK, name)
    }

    pub fn entity_type_tag(&self, name: &str) -> Option<&[i32]> {
        self.tag(REGISTRY_ENTITY_TYPE, name)
    }

    pub fn item_in_tag(&self, name: &str, id: i32) -> bool {
        self.item_tag(name).is_some_and(|ids| ids.contains(&id))
    }

    pub fn block_in_tag(&self, name: &str, id: i32) -> bool {
        self.block_tag(name).is_some_and(|ids| ids.contains(&id))
    }

    pub fn entity_type_in_tag(&self, name: &str, id: i32) -> bool {
        self.entity_type_tag(name)
            .is_some_and(|ids| ids.contains(&id))
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::configuration::{RegistryEntry, TagSet};

    use super::*;

    const SAMPLE_REPORT: &[u8] = br#"{
        "minecraft:air": {
            "states": [{"id": 0, "default": true}]
        },
        "minecraft:stone": {
            "states": [{"id": 1, "default": true}]
        },
        "minecraft:oak_stairs": {
            "states": [
                {"id": 10, "properties": {"waterlogged": "false", "facing": "north", "half": "bottom"}},
                {"id": 11, "default": true, "properties": {"half": "top", "facing": "east", "waterlogged": "true"}}
            ]
        },
        "minecraft:oak_leaves": {
            "states": [{"id": 20, "default": true}]
        },
        "minecraft:blue_stained_glass": {
            "states": [{"id": 21, "default": true}]
        },
        "minecraft:water": {
            "states": [{"id": 22, "default": true, "properties": {"level": "0"}}]
        }
    }"#;

    #[test]
    fn parses_blocks_report_and_sorts_variant_keys() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        assert_eq!(reg.block_count(), 6);
        assert_eq!(reg.state_count(), 23);

        assert!(reg.is_air(0));
        assert!(!reg.is_air(1));
        assert_eq!(reg.block_name(1), Some("minecraft:stone"));
        assert_eq!(reg.short_name(1), Some("stone"));
        assert_eq!(reg.default_state("minecraft:oak_stairs"), Some(11));
        assert_eq!(reg.default_state("oak_stairs"), Some(11));
        assert_eq!(reg.default_state("minecraft:missing"), None);

        let stair = reg.state(10).unwrap();
        assert_eq!(
            stair.variant_key.as_ref(),
            "facing=north,half=bottom,waterlogged=false"
        );
        let stair_def = reg.state(11).unwrap();
        assert_eq!(
            stair_def.variant_key.as_ref(),
            "facing=east,half=top,waterlogged=true"
        );
        assert_eq!(reg.state(1).unwrap().variant_key.as_ref(), "");

        assert_eq!(reg.render_class(0), BlockRenderClass::Air);
        assert_eq!(reg.render_class(1), BlockRenderClass::Opaque);
        assert_eq!(reg.render_class(20), BlockRenderClass::Cutout);
        assert_eq!(reg.render_class(21), BlockRenderClass::Translucent);
        assert_eq!(reg.render_class(22), BlockRenderClass::Liquid);
    }

    #[test]
    fn state_names_round_trip() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        assert_eq!(reg.state_name(0).as_deref(), Some("minecraft:air"));
        assert_eq!(reg.state_name(1).as_deref(), Some("minecraft:stone"));
        assert_eq!(
            reg.state_name(10).as_deref(),
            Some("minecraft:oak_stairs[facing=north,half=bottom,waterlogged=false]")
        );
        assert_eq!(
            reg.state_name(11).as_deref(),
            Some("minecraft:oak_stairs[facing=east,half=top,waterlogged=true]")
        );
        assert_eq!(
            reg.state_name(22).as_deref(),
            Some("minecraft:water[level=0]")
        );
        assert_eq!(reg.state_name(9999), None);

        assert_eq!(reg.state_by_name("minecraft:stone"), Some(1));
        assert_eq!(reg.state_by_name("stone"), Some(1));
        assert_eq!(
            reg.state_by_name("minecraft:oak_stairs[facing=north,half=bottom,waterlogged=false]"),
            Some(10)
        );
        assert_eq!(
            reg.state_by_name("oak_stairs[facing=east,half=top,waterlogged=true]"),
            Some(11)
        );
        assert_eq!(reg.state_by_name("minecraft:water[level=0]"), Some(22));
        assert_eq!(reg.state_by_name("minecraft:water"), None);
        assert_eq!(reg.state_by_name("minecraft:oak_stairs"), None);
        assert_eq!(reg.state_by_name("minecraft:missing"), None);
        assert_eq!(reg.state_by_name("minecraft:stone[x=y]"), None);
        for id in [0, 1, 10, 11, 20, 21, 22] {
            let name = reg.state_name(id).unwrap();
            assert_eq!(reg.state_by_name(&name), Some(id));
        }
    }

    #[test]
    fn rejects_duplicate_out_of_range_and_bad_json() {
        let dup = br#"{
            "minecraft:a": {"states": [{"id": 5}]},
            "minecraft:b": {"states": [{"id": 5}]}
        }"#;
        assert!(matches!(
            BlockRegistry::from_blocks_report(dup),
            Err(RegistryError::DuplicateState(5))
        ));

        let big = format!(r#"{{"minecraft:a": {{"states": [{{"id": {MAX_STATE_ID}}}]}}}}"#);
        assert!(matches!(
            BlockRegistry::from_blocks_report(big.as_bytes()),
            Err(RegistryError::StateOutOfRange(MAX_STATE_ID))
        ));

        assert!(matches!(
            BlockRegistry::from_blocks_report(b"not json"),
            Err(RegistryError::Json(_))
        ));
    }

    #[test]
    fn block_network_ids_follow_the_lowest_state_id() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        assert_eq!(reg.block_protocol_id(0), Some(0));
        assert_eq!(reg.block_protocol_id(1), Some(1));
        assert_eq!(reg.block_protocol_id(10), Some(2));
        assert_eq!(reg.block_protocol_id(11), Some(2));
        assert_eq!(reg.block_protocol_id(20), Some(3));
        assert_eq!(reg.block_protocol_id(22), Some(5));
        assert_eq!(reg.block_protocol_id(5), None);
    }

    const ITEM_ORDER_REPORT: &[u8] = br#"{
        "minecraft:item": {"entries": {
            "minecraft:air": {"protocol_id": 0},
            "minecraft:stick": {"protocol_id": 2},
            "minecraft:diamond_pickaxe": {"protocol_id": 1}
        }},
        "minecraft:attribute": {"entries": {
            "minecraft:block_break_speed": {"protocol_id": 0}
        }}
    }"#;

    #[test]
    fn report_names_index_by_network_id() {
        let [items, attributes, missing] = &ReportNames::from_registries_report(
            ITEM_ORDER_REPORT,
            &[REGISTRY_ITEM, "minecraft:attribute", "minecraft:mob_effect"],
        )
        .unwrap()[..] else {
            panic!("expected three registries");
        };
        assert_eq!(items.name(1), Some("minecraft:diamond_pickaxe"));
        assert_eq!(items.name(3), None);
        assert_eq!(items.name(-1), None);
        assert_eq!(attributes.name(0), Some("minecraft:block_break_speed"));
        assert!(missing.is_empty());

        let gap = br#"{"minecraft:item": {"entries": {"minecraft:air": {"protocol_id": 4}}}}"#;
        assert!(matches!(
            ReportNames::from_registries_report(gap, &[REGISTRY_ITEM]),
            Err(RegistryError::ProtocolIdOutOfRange(4))
        ));
    }

    #[test]
    fn use_remainder_names_the_item_left_behind() {
        let reg = ItemRegistry::from_items_report(
            br#"{
                "minecraft:bucket": {},
                "minecraft:milk_bucket": {"components": {"minecraft:use_remainder": {"count": 1, "id": "minecraft:bucket"}}},
                "minecraft:lost": {"components": {"minecraft:use_remainder": {"id": "minecraft:nothing"}}},
                "minecraft:stick": {}
            }"#,
        )
        .unwrap();
        let id = |name| reg.index(name).unwrap();
        assert_eq!(
            reg.use_remainder(id("minecraft:milk_bucket")),
            Some(id("minecraft:bucket"))
        );
        assert_eq!(reg.use_remainder(id("minecraft:stick")), None);
        assert_eq!(reg.use_remainder(id("minecraft:lost")), None);
        assert_eq!(reg.use_remainder(999), None);
    }

    #[test]
    fn items_move_to_network_order_and_keep_unlisted_ones_last() {
        let reg = ItemRegistry::from_items_report(ITEMS_REPORT).unwrap();
        let order =
            ReportNames::from_names(["minecraft:air", "minecraft:stick", "minecraft:apple"]);
        let reg = reg.in_network_order(&order);
        assert_eq!(reg.item_count(), 5);
        assert_eq!(reg.name(0), Some("minecraft:air"));
        assert_eq!(reg.name(1), Some("minecraft:stick"));
        assert_eq!(reg.name(2), Some("minecraft:apple"));
        assert_eq!(reg.index("diamond_pickaxe"), Some(3));
        assert_eq!(reg.index("minecraft:iron_chestplate"), Some(4));
    }

    #[test]
    fn items_read_from_disk_use_the_registries_report_beside_them() {
        let dir = std::env::temp_dir().join(format!("mako-items-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("items.json"), ITEMS_REPORT).unwrap();
        let alphabetical = ItemRegistry::from_file(&dir.join("items.json")).unwrap();
        assert_eq!(alphabetical.name(0), Some("minecraft:air"));
        assert_eq!(alphabetical.name(1), Some("minecraft:apple"));
        std::fs::write(dir.join("registries.json"), ITEM_ORDER_REPORT).unwrap();
        let ordered = ItemRegistry::from_file(&dir.join("items.json")).unwrap();
        assert_eq!(ordered.name(1), Some("minecraft:diamond_pickaxe"));
        assert_eq!(ordered.name(2), Some("minecraft:stick"));
        assert!(ordered.by_name("diamond_pickaxe").unwrap().tool.is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    const ITEMS_REPORT: &[u8] = br#"{
        "minecraft:stick": {
            "components": {"minecraft:max_stack_size": 64}
        },
        "minecraft:diamond_pickaxe": {
            "components": {
                "minecraft:max_stack_size": 1,
                "minecraft:max_damage": 1561,
                "minecraft:tool": {"rules": []}
            }
        },
        "minecraft:apple": {
            "components": {
                "minecraft:max_stack_size": 64,
                "minecraft:consumable": {},
                "minecraft:food": {"nutrition": 4}
            }
        },
        "minecraft:iron_chestplate": {
            "components": {
                "minecraft:max_stack_size": 1,
                "minecraft:max_damage": 240,
                "minecraft:equippable": {"slot": "chest"}
            }
        },
        "minecraft:air": {}
    }"#;

    #[test]
    fn parses_items_report_components_and_flags() {
        let reg = ItemRegistry::from_items_report(ITEMS_REPORT).unwrap();
        assert_eq!(reg.item_count(), 5);

        let pickaxe = reg.by_name("minecraft:diamond_pickaxe").unwrap();
        assert_eq!(pickaxe.short_name, "diamond_pickaxe");
        assert_eq!(pickaxe.max_stack_size, 1);
        assert_eq!(pickaxe.max_damage, 1561);
        assert!(pickaxe.is_damageable);
        assert!(!pickaxe.is_food);
        assert!(!pickaxe.is_equippable);
        assert_eq!(
            pickaxe.components.get("minecraft:tool"),
            Some(&serde_json::json!({"rules": []}))
        );

        let apple = reg.by_name("apple").unwrap();
        assert!(apple.is_food);
        assert_eq!(apple.max_stack_size, 64);
        assert_eq!(apple.max_damage, 0);

        let chest = reg.by_name("minecraft:iron_chestplate").unwrap();
        assert!(chest.is_equippable);
        assert!(chest.is_damageable);

        let air = reg.by_name("minecraft:air").unwrap();
        assert_eq!(air.max_stack_size, 64);
        assert!(air.components.is_empty());
        assert!(!air.is_food);

        let idx = reg.index("minecraft:stick").unwrap();
        assert_eq!(reg.name(idx), Some("minecraft:stick"));
        assert_eq!(reg.item(idx), Some(reg.by_name("minecraft:stick").unwrap()));
        assert_eq!(reg.by_name("minecraft:missing"), None);
    }

    #[test]
    fn block_items_use_translations_and_pinned_exceptions() {
        let reg = ItemRegistry::from_items_report(
            br##"{
                "minecraft:stone": {"components": {"minecraft:item_name": {"translate": "block.minecraft.stone"}}},
                "minecraft:wheat": {"components": {"minecraft:item_name": {"translate": "item.minecraft.wheat"}}},
                "minecraft:nether_wart": {"components": {"minecraft:item_name": {"translate": "item.minecraft.nether_wart"}}},
                "minecraft:resin_clump": {"components": {"minecraft:item_name": {"translate": "item.minecraft.resin_clump"}}},
                "minecraft:redstone": {"components": {"minecraft:item_name": {"translate": "item.minecraft.redstone"}}},
                "minecraft:wheat_seeds": {"components": {"minecraft:item_name": {"translate": "item.minecraft.wheat_seeds"}}},
                "minecraft:string": {"components": {"minecraft:item_name": {"translate": "item.minecraft.string"}}}
            }"##,
        )
        .unwrap();
        assert!(reg.by_name("stone").unwrap().is_block_item());
        assert!(!reg.by_name("wheat").unwrap().is_block_item());
        assert!(reg.by_name("nether_wart").unwrap().is_block_item());
        assert!(reg.by_name("resin_clump").unwrap().is_block_item());
        assert!(reg.by_name("redstone").unwrap().is_block_item());
        assert!(reg.by_name("wheat_seeds").unwrap().is_block_item());
        assert!(reg.by_name("string").unwrap().is_block_item());
    }

    #[test]
    fn items_report_supports_tagged_pair_components_and_limits() {
        let tagged = br#"{
            "minecraft:apple": {
                "components": [
                    {"type": "minecraft:max_stack_size", "value": 64},
                    {"type": "minecraft:food", "value": {"nutrition": 4}},
                    {"type": "broken"}
                ]
            }
        }"#;
        let reg = ItemRegistry::from_items_report(tagged).unwrap();
        let apple = reg.by_name("minecraft:apple").unwrap();
        assert_eq!(apple.max_stack_size, 64);
        assert!(apple.is_food);
        assert_eq!(apple.components.len(), 2);

        let mut many = String::from("{");
        for i in 0..=MAX_ITEMS {
            if i > 0 {
                many.push(',');
            }
            many.push_str(&format!("\"minecraft:i{i}\": {{}}"));
        }
        many.push('}');
        assert!(matches!(
            ItemRegistry::from_items_report(many.as_bytes()),
            Err(RegistryError::TooManyItems(_))
        ));

        assert!(matches!(
            ItemRegistry::from_items_report(b"not json"),
            Err(RegistryError::Json(_))
        ));
    }

    const REGISTRIES_REPORT: &[u8] = br#"{
        "minecraft:entity_type": {
            "protocol_id": 5,
            "entries": {
                "minecraft:item": {"protocol_id": 0},
                "minecraft:zombie": {"protocol_id": 7, "width": 0.6, "height": 1.95},
                "minecraft:creeper": {"protocol_id": 9}
            }
        },
        "minecraft:item": {
            "protocol_id": 7,
            "entries": {"minecraft:stick": {"protocol_id": 100}}
        }
    }"#;

    #[test]
    fn parses_entity_types_from_registries_report() {
        let reg = EntityTypeRegistry::from_registries_report(REGISTRIES_REPORT).unwrap();
        assert_eq!(reg.entity_type_count(), 10);

        assert_eq!(reg.name(0), Some("minecraft:item"));
        assert_eq!(reg.short_name(7), Some("zombie"));
        assert_eq!(reg.entity_type(9).unwrap().name, "minecraft:creeper");
        assert_eq!(reg.entity_type(1), None);
        assert_eq!(reg.size(7), Some((0.6, 1.95)));
        assert_eq!(reg.size(9), None);
        assert_eq!(reg.id("minecraft:zombie"), Some(7));
        assert_eq!(reg.id("zombie"), Some(7));
        assert_eq!(reg.by_name("creeper").unwrap().id, 9);
        assert_eq!(reg.by_name("minecraft:missing"), None);
    }

    #[test]
    fn entity_types_reject_duplicates_out_of_range_and_caps() {
        let dup = br#"{"minecraft:entity_type": {"entries": {
            "minecraft:a": {"protocol_id": 3},
            "minecraft:b": {"protocol_id": 3}
        }}}"#;
        assert!(matches!(
            EntityTypeRegistry::from_registries_report(dup),
            Err(RegistryError::DuplicateEntityType(3))
        ));

        let big = format!(
            r#"{{"minecraft:entity_type": {{"entries": {{"minecraft:a": {{"protocol_id": {MAX_ENTITY_TYPE_ID}}}}}}}}}"#
        );
        assert!(matches!(
            EntityTypeRegistry::from_registries_report(big.as_bytes()),
            Err(RegistryError::EntityTypeIdOutOfRange(MAX_ENTITY_TYPE_ID))
        ));

        let mut many = String::from(r#"{"minecraft:entity_type": {"entries": {"#);
        for i in 0..=MAX_ENTITY_TYPES {
            if i > 0 {
                many.push(',');
            }
            many.push_str(&format!("\"minecraft:e{i}\": {{\"protocol_id\": {i}}}"));
        }
        many.push_str("}}}");
        assert!(matches!(
            EntityTypeRegistry::from_registries_report(many.as_bytes()),
            Err(RegistryError::TooManyEntityTypes(_))
        ));

        let empty = br#"{"minecraft:dimension_type": {"entries": {}}}"#;
        let reg = EntityTypeRegistry::from_registries_report(empty).unwrap();
        assert_eq!(reg.entity_type_count(), 0);
        assert_eq!(reg.name(0), None);
    }

    const SOUND_REPORT: &[u8] = br#"{
        "minecraft:entity_type": {"protocol_id": 5, "entries": {}},
        "minecraft:sound_event": {
            "protocol_id": 34,
            "entries": {
                "minecraft:ambient.cave": {"protocol_id": 0},
                "minecraft:block.stone.break": {"protocol_id": 1291},
                "minecraft:entity.zombie.hurt": {"protocol_id": 2000}
            }
        }
    }"#;

    #[test]
    fn parses_sound_events_from_registries_report() {
        let reg = SoundEventRegistry::from_registries_report(SOUND_REPORT).unwrap();
        assert_eq!(reg.name(0), Some("minecraft:ambient.cave"));
        assert_eq!(reg.name(1291), Some("minecraft:block.stone.break"));
        assert_eq!(reg.name(2000), Some("minecraft:entity.zombie.hurt"));
        assert_eq!(reg.name(1), None);
        assert_eq!(reg.name(-1), None);
        assert_eq!(reg.name(i32::MAX), None);
        assert_eq!(reg.sound_event_count(), 2001);

        let missing = br#"{"minecraft:entity_type": {"entries": {}}}"#;
        let reg = SoundEventRegistry::from_registries_report(missing).unwrap();
        assert_eq!(reg.sound_event_count(), 0);
        assert_eq!(reg.name(0), None);
    }

    #[test]
    fn sound_events_reject_duplicates_out_of_range_and_caps() {
        let dup = br#"{"minecraft:sound_event": {"entries": {
            "minecraft:a": {"protocol_id": 3},
            "minecraft:b": {"protocol_id": 3}
        }}}"#;
        assert!(matches!(
            SoundEventRegistry::from_registries_report(dup),
            Err(RegistryError::DuplicateSoundEvent(3))
        ));

        let big = format!(
            r#"{{"minecraft:sound_event": {{"entries": {{"minecraft:a": {{"protocol_id": {MAX_SOUND_EVENT_ID}}}}}}}}}"#
        );
        assert!(matches!(
            SoundEventRegistry::from_registries_report(big.as_bytes()),
            Err(RegistryError::SoundEventIdOutOfRange(MAX_SOUND_EVENT_ID))
        ));

        let mut many = String::from(r#"{"minecraft:sound_event": {"entries": {"#);
        for i in 0..=MAX_SOUND_EVENTS {
            if i > 0 {
                many.push(',');
            }
            many.push_str(&format!("\"minecraft:e{i}\": {{\"protocol_id\": {i}}}"));
        }
        many.push_str("}}}");
        assert!(matches!(
            SoundEventRegistry::from_registries_report(many.as_bytes()),
            Err(RegistryError::TooManySoundEvents(_))
        ));

        assert!(matches!(
            SoundEventRegistry::from_registries_report(b"not json"),
            Err(RegistryError::Json(_))
        ));
    }

    fn lookups_fixture() -> RegistryLookups {
        let registries = vec![
            Registry {
                id: REGISTRY_ITEM.into(),
                entries: vec![
                    RegistryEntry {
                        id: "minecraft:air".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:stick".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:apple".into(),
                        data: None,
                    },
                ],
            },
            Registry {
                id: REGISTRY_ENTITY_TYPE.into(),
                entries: vec![
                    RegistryEntry {
                        id: "minecraft:item".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:zombie".into(),
                        data: None,
                    },
                ],
            },
            Registry {
                id: REGISTRY_BLOCK.into(),
                entries: vec![
                    RegistryEntry {
                        id: "minecraft:air".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:stone".into(),
                        data: None,
                    },
                    RegistryEntry {
                        id: "minecraft:oak_log".into(),
                        data: None,
                    },
                ],
            },
        ];
        let tags = vec![
            RegistryTags {
                registry: REGISTRY_BLOCK.into(),
                tags: vec![TagSet {
                    name: "minecraft:logs".into(),
                    entries: vec![2],
                }],
            },
            RegistryTags {
                registry: REGISTRY_ITEM.into(),
                tags: vec![TagSet {
                    name: "minecraft:foods".into(),
                    entries: vec![2],
                }],
            },
            RegistryTags {
                registry: REGISTRY_ENTITY_TYPE.into(),
                tags: vec![TagSet {
                    name: "minecraft:undead".into(),
                    entries: vec![1],
                }],
            },
        ];
        RegistryLookups::from_registries(&registries, &tags).unwrap()
    }

    #[test]
    fn lookups_resolve_ids_names_and_tags() {
        let lookups = lookups_fixture();

        assert_eq!(lookups.item_name(1), Some("minecraft:stick"));
        assert_eq!(lookups.item_name(3), None);
        assert_eq!(lookups.item_name(-1), None);
        assert_eq!(lookups.entity_type_name(1), Some("minecraft:zombie"));
        assert_eq!(lookups.block_name(2), Some("minecraft:oak_log"));
        assert_eq!(lookups.name("minecraft:missing", 0), None);

        assert_eq!(lookups.item_id("minecraft:apple"), Some(2));
        assert_eq!(lookups.item_id("apple"), Some(2));
        assert_eq!(lookups.entity_type_id("zombie"), Some(1));
        assert_eq!(lookups.block_id("minecraft:stone"), Some(1));
        assert_eq!(lookups.item_id("minecraft:missing"), None);
        assert_eq!(lookups.entries(REGISTRY_ITEM), 3);
        assert_eq!(lookups.entries("minecraft:fluid"), 0);

        assert_eq!(lookups.item_tag("minecraft:foods"), Some(&[2][..]));
        assert_eq!(lookups.item_tag("foods"), Some(&[2][..]));
        assert_eq!(lookups.block_tag("minecraft:logs"), Some(&[2][..]));
        assert_eq!(lookups.entity_type_tag("minecraft:undead"), Some(&[1][..]));
        assert_eq!(lookups.item_tag("minecraft:missing"), None);
        assert_eq!(lookups.tag("minecraft:fluid", "minecraft:x"), None);

        assert!(lookups.item_in_tag("minecraft:foods", 2));
        assert!(!lookups.item_in_tag("minecraft:foods", 1));
        assert!(lookups.block_in_tag("logs", 2));
        assert!(lookups.entity_type_in_tag("minecraft:undead", 1));
        assert!(!lookups.item_in_tag("minecraft:missing", 2));
    }

    #[test]
    fn lookups_enforce_registry_entry_and_tag_caps() {
        let registries: Vec<_> = (0..=MAX_REGISTRIES)
            .map(|i| Registry {
                id: format!("minecraft:r{i}"),
                entries: Vec::new(),
            })
            .collect();
        assert!(matches!(
            RegistryLookups::from_registries(&registries, &[]),
            Err(RegistryError::TooManyRegistries(_))
        ));

        let too_many_entries = vec![Registry {
            id: REGISTRY_ITEM.into(),
            entries: (0..=MAX_REGISTRY_ENTRIES)
                .map(|i| RegistryEntry {
                    id: format!("minecraft:i{i}"),
                    data: None,
                })
                .collect(),
        }];
        assert!(matches!(
            RegistryLookups::from_registries(&too_many_entries, &[]),
            Err(RegistryError::TooManyEntries(_))
        ));

        let too_many_tags = vec![RegistryTags {
            registry: REGISTRY_BLOCK.into(),
            tags: vec![TagSet {
                name: "minecraft:big".into(),
                entries: vec![0; MAX_TAG_ENTRIES + 1],
            }],
        }];
        assert!(matches!(
            RegistryLookups::from_registries(&[], &too_many_tags),
            Err(RegistryError::TooManyEntries(_))
        ));

        let too_many_tag_sets = vec![RegistryTags {
            registry: REGISTRY_BLOCK.into(),
            tags: (0..=MAX_REGISTRY_ENTRIES)
                .map(|i| TagSet {
                    name: format!("minecraft:t{i}"),
                    entries: Vec::new(),
                })
                .collect(),
        }];
        assert!(matches!(
            RegistryLookups::from_registries(&[], &too_many_tag_sets),
            Err(RegistryError::TooManyTags(_))
        ));
    }

    #[test]
    fn world_resolves_entity_and_item_names_through_lookups() {
        use mako_protocol::v774::entities::LpVec3;
        use mako_protocol::v774::entities::clientbound::SpawnEntity;
        use mako_protocol::v774::slot::Slot;
        use mako_protocol::v774::slot::clientbound::SetPlayerInventory;

        use crate::{Dimension, World};

        let mut world = World::new(Dimension::OVERWORLD);
        world.registries = lookups_fixture();

        world.entities.spawn(&SpawnEntity {
            entity_id: 10,
            uuid: 1,
            kind: 1,
            position: [0.0; 3],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        assert_eq!(
            world.entities.entity_name(&world.registries, 10),
            Some("minecraft:zombie")
        );
        assert_eq!(world.entity_name(10), Some("minecraft:zombie"));
        assert_eq!(world.entity_name(999), None);
        assert!(world.entity_in_tag(10, "minecraft:undead"));
        assert!(!world.entity_in_tag(10, "minecraft:arthropods"));

        assert!(world.inventory.apply_player_inventory(&SetPlayerInventory {
            slot: 0,
            item: Slot {
                count: 3,
                item_id: 2,
                added: Vec::new(),
                removed: Vec::new(),
            },
        }));
        assert_eq!(world.held_item_name(), Some("minecraft:apple"));
        assert_eq!(world.item_name(2), Some("minecraft:apple"));
        assert_eq!(world.item_name(77), None);
        assert_eq!(
            world.inventory.item_name(&world.registries, 36),
            Some("minecraft:apple")
        );
        assert_eq!(world.inventory.item_name(&world.registries, 9), None);
        assert!(world.registries.item_in_tag("minecraft:foods", 2));
    }

    #[test]
    fn jukebox_songs_keep_their_sound_and_title_by_registry_order() {
        let song = |sound: Nbt| RegistryEntry {
            id: "minecraft:x".into(),
            data: Some(Nbt::Compound(vec![
                ("sound_event".into(), sound),
                ("description".into(), Nbt::String("C418 - 13".into())),
            ])),
        };
        let lookups = RegistryLookups::from_registries(
            &[Registry {
                id: REGISTRY_JUKEBOX_SONG.into(),
                entries: vec![
                    song(Nbt::String("minecraft:music_disc.13".into())),
                    song(Nbt::Compound(vec![(
                        "sound_id".into(),
                        Nbt::String("custom:disc".into()),
                    )])),
                    RegistryEntry {
                        id: "minecraft:broken".into(),
                        data: None,
                    },
                ],
            }],
            &[],
        )
        .unwrap();
        let first = lookups.jukebox_song(0).unwrap();
        assert_eq!(first.sound_event, "music_disc.13");
        assert_eq!(first.description.plain_text(), "C418 - 13");
        assert_eq!(lookups.jukebox_song(1).unwrap().sound_event, "custom:disc");
        assert!(lookups.jukebox_song(2).unwrap().sound_event.is_empty());
        assert!(lookups.jukebox_song(3).is_none());
        assert!(lookups.jukebox_song(-1).is_none());
    }
}
