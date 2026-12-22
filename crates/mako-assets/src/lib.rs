#![cfg_attr(test, allow(clippy::unwrap_used))]

mod animation;
mod atlas;
mod block_models;
mod font_glyphs;
mod install;
mod items;
mod lang;
mod mobs;
mod pack;
mod skin;
mod store;
mod tile_items;
mod tiles;
mod unicode_font;
mod unicode_pages;

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufReader, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

pub use animation::{Animator, TileAnimation, TileUpdate};
pub use atlas::{FLAT_NORMAL, MAX_ATLAS_SIZE, NO_SPECULAR, pack_atlas};
pub use block_models::{
    BakedModel, BakedQuad, Blockstate, Dir, ModelJsonCache, MultipartCase, Variant, When, bake,
    bake_cached, bake_variants, bake_variants_cached, blockstate_path,
};
pub use font_glyphs::{
    Glyph, SHEET_CELL, SHEET_HIGH, SHEET_LEAD, SPACE_WIDTH, bold_offset, glyph_advance, glyph_for,
    glyph_widths, sheet_code,
};
pub use install::{ASSET_INDEX, GAME_VERSION, MISSING_FILES_EXIT_CODE};
pub use items::{
    ContextDisplays, GuiQuad, HELD_ATLAS, HeldModel, HeldQuad, HeldSprite, ICON, ItemDisplay,
    ItemModel, ItemModels, Layer, SpecialItem, TINT_NONE, frame_key,
};
pub use lang::{LanguageInfo, languages, read_language, read_language_json};
pub use mobs::{
    GLINT_SIZE, MOB_AREA_HEIGHT, MOB_AREA_WIDTH, MOB_ORIGINS, MOB_TEXTURE_COUNT, MOB_TEXTURES,
    MobTexture, MobTextureSpec,
};
pub use pack::ResourcePack;
pub use skin::{
    CAPE_HEIGHT, CAPE_WIDTH, LEGACY_SKIN_HEIGHT, MAX_TEXTURE_BYTES, convert_skin, player_cape,
    player_skin,
};
pub use store::AssetStore;
pub use tile_items::{BANNER_TEXTURE_AT, SIGN_TEXTURE_AT, SKULL_TEXTURE_AT};
pub use tiles::{
    BANNER_PATTERNS, SheetRect, TILE_BANNER_SLOTS, TILE_GLYPH_SLOTS, TILE_SHEET_HEIGHT,
    TILE_SHEET_WIDTH, TileSheet, font_widths, pack_sheet, tile_banner_rect, tile_glyph_rect,
};
pub use unicode_font::{
    GLYPH_CELL, GLYPH_CELL_BYTES, GLYPH_COUNT, GLYPH_SIZES_PATH, GlyphSizes, glyph_cell,
    glyph_location, glyph_page_path, page_alpha,
};
pub use unicode_pages::UnicodeFont;

const PARTICLE_TEXTURE: &str = "assets/minecraft/textures/particle/particles.png";
const FOOTPRINT_TEXTURE: &str = "assets/minecraft/textures/particle/footprint.png";
pub const MAX_IMAGE_SIZE: u32 = 4096;
const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_VERSION_META_BYTES: u64 = 4 * 1024 * 1024;
/// Entity texture folders whose files join the 1.21.11 block atlas.
const ENTITY_TILE_DIRS: [&str; 10] = [
    "entity/chest/",
    "entity/bed/",
    "entity/shulker/",
    "entity/signs/",
    "entity/signs/hanging/",
    "entity/skeleton/",
    "entity/zombie/",
    "entity/creeper/",
    "entity/piglin/",
    "entity/player/wide/",
];

/// An entity texture twice as wide as it is tall (signs, skulls) gets transparent rows added
/// below so it packs as a square tile; its pixels keep their place.
fn square_entity_tile(image: Image) -> Image {
    if image.width <= image.height
        || image.width as usize * image.height as usize * 4 != image.rgba.len()
    {
        return image;
    }
    let mut rgba = image.rgba;
    rgba.resize(image.width as usize * image.width as usize * 4, 0);
    Image {
        width: image.width,
        height: image.width,
        rgba,
    }
}

const BLOCK_TEXTURE_DIRS: [&str; 2] = [
    "assets/minecraft/textures/blocks/",
    "assets/minecraft/textures/block/",
];

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Minecraft directory not found; set MAKO_MINECRAFT_DIR")]
    MinecraftDirNotFound,
    #[error("Minecraft version {0} is not installed")]
    VersionNotInstalled(String),
    #[error("asset not found: {0}")]
    MissingFile(String),
    #[error("invalid resource pack: {0}")]
    InvalidResourcePack(&'static str),
    #[error("glyph_sizes.bin has {0} bytes, expected 65536")]
    InvalidGlyphSizes(usize),
    #[error("asset {0} is too large")]
    AssetTooLarge(String),
    #[error("pack.mcmeta: {0}")]
    PackMetadata(#[from] serde_json::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("png: {0}")]
    Png(#[from] png::DecodingError),
    #[error("png encoding: {0}")]
    PngEncode(#[from] png::EncodingError),
    #[error("unsupported image: {0}")]
    UnsupportedImage(String),
    #[error("invalid metadata: {0}")]
    InvalidMetadata(String),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UvRect {
    pub u0: f32,
    pub v0: f32,
    pub u1: f32,
    pub v1: f32,
}

#[derive(Debug, Clone)]
pub struct BlockAtlas {
    pub image: Image,
    pub tiles: HashMap<String, UvRect>,
    /// The `_n` textures, in the same places as in `image`. `None` if there are none.
    pub normals: Option<Arc<Image>>,
    /// The same for the `_s` textures.
    pub specular: Option<Arc<Image>>,
}

#[derive(Debug, Clone)]
pub struct MinecraftDir {
    root: PathBuf,
}

pub struct DecodedBlocks {
    pub(crate) dir: &'static str,
    pub(crate) tiles: Vec<(String, Image)>,
}

pub struct VersionJar {
    archive: zip::ZipArchive<BufReader<std::fs::File>>,
    packs: Vec<ResourcePack>,
    cached_names: Option<Vec<String>>,
}

impl MinecraftDir {
    pub fn default_root() -> Option<PathBuf> {
        Self::default_root_with(|key| std::env::var_os(key))
    }

    fn default_root_with(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
        match env("MAKO_MINECRAFT_DIR").filter(|v| !v.is_empty()) {
            Some(dir) => Some(PathBuf::from(dir)),
            None => default_dir(&env),
        }
    }

    pub fn locate() -> Result<Self> {
        Self::locate_with(|key| std::env::var_os(key))
    }

    fn locate_with(env: impl Fn(&str) -> Option<OsString>) -> Result<Self> {
        let root = Self::default_root_with(env).ok_or(Error::MinecraftDirNotFound)?;
        if root.is_dir() {
            Ok(Self { root })
        } else {
            Err(Error::MinecraftDirNotFound)
        }
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn version_jar_path(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(Error::VersionNotInstalled(id.to_string()));
        }
        Ok(self
            .root
            .join("versions")
            .join(id)
            .join(format!("{id}.jar")))
    }

    pub fn version_json_path(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(Error::VersionNotInstalled(id.to_string()));
        }
        Ok(self
            .root
            .join("versions")
            .join(id)
            .join(format!("{id}.json")))
    }

    pub fn has_version(&self, id: &str) -> bool {
        self.version_jar_path(id).is_ok_and(|path| path.is_file())
    }

    pub fn asset_index_for_version(&self, id: &str) -> Result<String> {
        let path = self.version_json_path(id)?;
        if !path.is_file() {
            return Err(Error::VersionNotInstalled(id.to_string()));
        }
        let file = std::fs::File::open(path)?;
        let mut bytes = Vec::new();
        file.take(MAX_VERSION_META_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_VERSION_META_BYTES {
            return Err(Error::AssetTooLarge(format!("{id}.json")));
        }

        #[derive(serde::Deserialize)]
        struct VersionIndexRef {
            #[serde(rename = "assetIndex")]
            asset_index: Option<AssetIndexId>,
            assets: Option<String>,
        }

        #[derive(serde::Deserialize)]
        struct AssetIndexId {
            id: String,
        }

        let raw: VersionIndexRef = serde_json::from_slice(&bytes)
            .map_err(|e| Error::InvalidMetadata(format!("{id}.json: {e}")))?;
        raw.asset_index
            .map(|a| a.id)
            .or(raw.assets)
            .filter(|idx| valid_id(idx))
            .ok_or_else(|| Error::InvalidMetadata(format!("{id}.json missing valid asset index")))
    }

    pub fn blocks_report_path(&self, id: &str) -> Option<PathBuf> {
        self.report_path(id, "blocks.json")
    }

    pub fn items_report_path(&self, id: &str) -> Option<PathBuf> {
        self.report_path(id, "items.json")
    }

    fn report_path(&self, id: &str, name: &str) -> Option<PathBuf> {
        if !valid_id(id) {
            return None;
        }
        let versioned = self
            .root
            .join("versions")
            .join(id)
            .join(format!("reports/{name}"));
        if versioned.is_file() {
            return Some(versioned);
        }
        let shared = self.root.join(format!("reports/{name}"));
        shared.is_file().then_some(shared)
    }

    pub fn registries_report_path(&self, id: &str) -> Option<PathBuf> {
        if !valid_id(id) {
            return None;
        }
        let versioned = self
            .root
            .join("versions")
            .join(id)
            .join("reports/registries.json");
        if versioned.is_file() {
            return Some(versioned);
        }
        let shared = self.root.join("reports/registries.json");
        shared.is_file().then_some(shared)
    }

    pub fn version(&self, id: &str) -> Result<VersionJar> {
        let path = self.version_jar_path(id)?;
        if !path.is_file() {
            return Err(Error::VersionNotInstalled(id.to_string()));
        }
        let file = std::fs::File::open(path)?;
        let archive = zip::ZipArchive::new(BufReader::with_capacity(64 * 1024, file))?;
        Ok(VersionJar {
            archive,
            packs: Vec::new(),
            cached_names: None,
        })
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id != ".." && id != "." && !id.contains(['/', '\\', '\0'])
}

fn default_dir(env: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if cfg!(windows) {
        env("APPDATA").map(|p| PathBuf::from(p).join(".minecraft"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|p| {
            PathBuf::from(p)
                .join("Library")
                .join("Application Support")
                .join("minecraft")
        })
    } else {
        env("HOME").map(|p| PathBuf::from(p).join(".minecraft"))
    }
}

impl VersionJar {
    pub fn with_packs(mut self, packs: Vec<ResourcePack>) -> Self {
        self.packs = packs;
        self.cached_names = None;
        self
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        for pack in self.packs.iter().rev().filter(|pack| pack.contains(path)) {
            match pack.read(path) {
                Err(Error::MissingFile(_)) => {}
                layer => return layer,
            }
        }
        self.read_base(path)
    }

    pub fn read_layers(&mut self, path: &str) -> Result<Vec<Vec<u8>>> {
        let mut layers = Vec::new();
        pack::append_layer(&mut layers, self.read_base(path))?;
        for pack in self.packs.iter().filter(|pack| pack.contains(path)) {
            pack::append_layer(&mut layers, pack.read(path))?;
        }
        Ok(layers)
    }

    /// Sorted entry names that start with `prefix` and end with `suffix`.
    pub fn names_with(&mut self, prefix: &str, suffix: &str) -> Vec<String> {
        let mut names: Vec<String> = self
            .entry_names()
            .iter()
            .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
            .cloned()
            .collect();
        names.sort_unstable();
        names
    }

    fn entry_names(&mut self) -> &[String] {
        if self.cached_names.is_none() {
            let names: FxHashSet<String> = self
                .archive
                .file_names()
                .filter_map(|name| name.ok().map(|name| name.into_owned()))
                .chain(
                    self.packs
                        .iter()
                        .flat_map(ResourcePack::names)
                        .map(str::to_owned),
                )
                .collect();
            self.cached_names = Some(names.into_iter().collect());
        }
        self.cached_names.as_deref().unwrap_or(&[])
    }

    fn read_base(&mut self, path: &str) -> Result<Vec<u8>> {
        let entry = match self.archive.by_name(path) {
            Ok(entry) => entry,
            Err(zip::result::ZipError::FileNotFound) => {
                return Err(Error::MissingFile(path.to_string()));
            }
            Err(e) => return Err(e.into()),
        };
        let size = entry.size();
        pack::read_entry(entry, size, MAX_ENTRY_BYTES, path)
    }

    pub fn decode_block_textures(&mut self) -> Result<DecodedBlocks> {
        let names = self.entry_names().to_vec();
        let dir = BLOCK_TEXTURE_DIRS
            .iter()
            .copied()
            .find(|dir| names.iter().any(|n| texture_stem(n, dir).is_some()))
            .ok_or_else(|| Error::MissingFile(BLOCK_TEXTURE_DIRS[0].to_string()))?;

        let textures = names
            .iter()
            .filter_map(|name| Some((name.as_str(), texture_stem(name, dir)?)))
            .collect();
        let (bases, companions) = split_companions(textures);
        let files = bases.into_iter().map(|(name, stem)| {
            self.read(name)
                .map(|bytes| (name.to_string(), stem.to_string(), bytes))
        });
        let mut tiles = decode_textures(files, TEXTURE_BUDGET, DECODE_BATCH_COST)?;
        let companions = self.read_companions(companions, &tiles)?;
        tiles.extend(companions);
        Ok(DecodedBlocks { dir, tiles })
    }

    /// Reads the `_n` and `_s` textures whose base is one of the decoded `tiles`.
    fn read_companions(
        &mut self,
        mut companions: Vec<(&str, &str)>,
        tiles: &[(String, Image)],
    ) -> Result<Vec<(String, Image)>> {
        let bases: FxHashSet<&str> = tiles.iter().map(|(stem, _)| stem.as_str()).collect();
        companions.retain(|(_, stem)| atlas::is_companion(stem, |base| bases.contains(base)));
        // The same ones are left out every time if they do not all fit the budget.
        companions.sort_unstable();
        let files = companions.into_iter().map(|(name, stem)| {
            self.read(name)
                .map(|bytes| (name.to_string(), stem.to_string(), bytes))
        });
        decode_companions(files, TEXTURE_BUDGET, DECODE_BATCH_COST)
    }

    pub fn block_atlas_from(&self, decoded: &DecodedBlocks) -> Result<BlockAtlas> {
        atlas::pack_borrowed(&decoded.tiles)
    }

    pub fn block_atlas(&mut self) -> Result<BlockAtlas> {
        let decoded = self.decode_block_textures()?;
        self.block_atlas_from(&decoded)
    }

    /// The block atlas with the chest and bed entity textures added as tiles
    /// named `entity/chest/normal`, `entity/bed/red` and so on: 1.21.11
    /// draws those blocks from entity models, which the client rebuilds as
    /// block quads.
    pub fn block_atlas_with_entities(&mut self) -> Result<BlockAtlas> {
        let decoded = self.decode_block_textures()?;
        let mut tiles: Vec<(String, Image)> = decoded.tiles;
        let names = self.entry_names().to_vec();
        let textures = names
            .iter()
            .filter_map(|name| Some((name.as_str(), entity_tile_name(name)?)))
            .collect();
        let (bases, companions) = split_companions(textures);
        let mut entities = Vec::with_capacity(bases.len());
        for (name, tile) in bases {
            match decode_png(&self.read(name)?) {
                Ok(image) => entities.push((tile.to_string(), image)),
                Err(e) => log::warn!("skipping texture {name}: {e}"),
            }
        }
        let companions = self.read_companions(companions, &entities)?;
        tiles.extend(
            entities
                .into_iter()
                .chain(companions)
                .map(|(tile, image)| (tile, square_entity_tile(image))),
        );
        pack_atlas(tiles)
    }

    pub fn block_animations_from(
        &mut self,
        atlas: &BlockAtlas,
        decoded: Option<&DecodedBlocks>,
    ) -> Vec<TileAnimation> {
        let by_stem: FxHashMap<&str, &Image> = decoded
            .map(|d| d.tiles.iter().map(|(s, img)| (s.as_str(), img)).collect())
            .unwrap_or_default();
        let decoded_dir = decoded.map(|d| d.dir);
        let names: Vec<String> = self
            .archive
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect();
        let mut animations = Vec::new();
        for dir in BLOCK_TEXTURE_DIRS {
            for name in &names {
                let Some(stem) = name
                    .strip_prefix(dir)
                    .and_then(|n| n.strip_suffix(".png.mcmeta"))
                    .filter(|stem| !stem.is_empty() && !stem.contains('/'))
                else {
                    continue;
                };
                let Ok(meta) = self.read(name) else {
                    continue;
                };
                if decoded_dir == Some(dir)
                    && let Some(&strip) = by_stem.get(stem)
                {
                    if let Some(animation) = animation::build(atlas, stem, strip, &meta) {
                        animations.push(animation);
                    }
                    continue;
                }
                let Ok(bytes) = self.read(&format!("{dir}{stem}.png")) else {
                    continue;
                };
                let Ok(strip) = decode_png(&bytes) else {
                    continue;
                };
                if let Some(animation) = animation::build(atlas, stem, &strip, &meta) {
                    animations.push(animation);
                }
            }
        }
        animations.sort_by(|a, b| a.name.cmp(&b.name));
        animations
    }

    pub fn block_animations(&mut self, atlas: &BlockAtlas) -> Vec<TileAnimation> {
        self.block_animations_from(atlas, None)
    }
}

pub const GUI_ATLAS_SIZE: u32 = 1024;
pub const GUI_WINDOWS_TOP: u32 = 1792;
pub const GUI_GLYPH_TOP: u32 = GUI_WINDOWS_TOP + 256;
pub const GUI_GLYPH_ROWS: u32 = 64;
pub const GUI_SKULL_TOP: u32 = GUI_GLYPH_TOP + GUI_GLYPH_ROWS * 16;
pub const GUI_ICONS_EXTRA_TOP: u32 = GUI_SKULL_TOP + 256;
pub const GUI_ICONS_EXTRA_HEIGHT: u32 = 1792;
pub const GUI_ATLAS_HEIGHT: u32 = GUI_ICONS_EXTRA_TOP + GUI_ICONS_EXTRA_HEIGHT;
pub const GUI_ICONS_TOP: u32 = 768;
pub const BANNER_CELL: u32 = 64;
pub const BANNER_SLOTS: usize = 60;

pub fn banner_slot_origin(slot: usize) -> Option<(u32, u32)> {
    let cell = BANNER_CELL;
    let first = (1024 - GUI_GALACTIC.size) / cell;
    let full = 1024 / cell;
    let (column, row) = match slot {
        s if s < 2 * first as usize => (
            GUI_GALACTIC.size / cell + (s as u32 % first),
            s as u32 / first,
        ),
        s if s < BANNER_SLOTS => {
            let rest = s as u32 - 2 * first;
            (rest % full, 2 + rest / full)
        }
        _ => return None,
    };
    Some((column * cell, GUI_GALACTIC.y + row * cell))
}
const GRASS_COLORMAP: &str = "assets/minecraft/textures/colormap/grass.png";
const FOLIAGE_COLORMAP: &str = "assets/minecraft/textures/colormap/foliage.png";

#[derive(Debug, Clone)]
pub struct GuiAtlas {
    pub image: Image,
    pub icons: HashMap<String, [f32; 3]>,
    pub grass: u32,
    pub foliage: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuiSheet {
    pub path: &'static str,
    pub x: u32,
    pub y: u32,
    pub size: u32,
}

pub const GUI_WIDGETS: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/widgets.png",
    x: 0,
    y: 0,
    size: 256,
};
pub const GUI_ICONS: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/icons.png",
    x: 256,
    y: 0,
    size: 256,
};
pub const GUI_FONT: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/font/ascii.png",
    x: 0,
    y: 256,
    size: 128,
};
pub const GUI_GALACTIC: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/font/ascii_sga.png",
    x: 0,
    y: 1536,
    size: 128,
};
pub const GUI_BACKGROUND: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/options_background.png",
    x: 128,
    y: 256,
    size: 16,
};
pub const GUI_INVENTORY: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/container/inventory.png",
    x: 512,
    y: 0,
    size: 256,
};
const fn container_sheet(path: &'static str, x: u32, y: u32) -> GuiSheet {
    GuiSheet {
        path,
        x,
        y,
        size: 256,
    }
}

pub const GUI_CHEST: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/generic_54.png",
    768,
    0,
);
pub const GUI_FURNACE: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/furnace.png",
    256,
    256,
);
pub const GUI_DISPENSER: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/dispenser.png",
    512,
    256,
);
pub const GUI_CRAFTING: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/crafting_table.png",
    768,
    256,
);
pub const GUI_ANVIL: GuiSheet =
    container_sheet("assets/minecraft/textures/gui/container/anvil.png", 0, 512);
pub const GUI_ENCHANTING: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/enchanting_table.png",
    256,
    512,
);
pub const GUI_BREWING: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/brewing_stand.png",
    512,
    512,
);
pub const GUI_HOPPER: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/hopper.png",
    768,
    512,
);
pub const GUI_ACHIEVEMENT_MAP: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/achievement/achievement_background.png",
    0,
    1024,
);
pub const GUI_STATS: GuiSheet = GuiSheet {
    path: "assets/minecraft/textures/gui/container/stats_icons.png",
    x: 256,
    y: 1024,
    size: 128,
};

pub const GUI_BOOK: GuiSheet = container_sheet("assets/minecraft/textures/gui/book.png", 640, 1024);

pub const GUI_CREATIVE_ITEMS: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/creative_inventory/tab_items.png",
    0,
    1280,
);
pub const GUI_CREATIVE_SEARCH: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/creative_inventory/tab_item_search.png",
    256,
    1280,
);
pub const GUI_CREATIVE_INVENTORY: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/creative_inventory/tab_inventory.png",
    512,
    1280,
);
pub const GUI_CREATIVE_TABS: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/creative_inventory/tabs.png",
    768,
    1280,
);

pub const GUI_VILLAGER: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/villager.png",
    0,
    GUI_WINDOWS_TOP,
);
pub const GUI_BEACON: GuiSheet = container_sheet(
    "assets/minecraft/textures/gui/container/beacon.png",
    256,
    GUI_WINDOWS_TOP,
);

const fn tile_sheet(path: &'static str, x: u32, y: u32) -> GuiSheet {
    GuiSheet {
        path,
        x,
        y,
        size: 16,
    }
}

/// Block textures behind the Achievements map, in the free row next to the font sheet (the last one under the statistics icons).
pub const GUI_TILE_STONE: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/stone.png", 144, 256);
pub const GUI_TILE_DIRT: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/dirt.png", 160, 256);
pub const GUI_TILE_SAND: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/sand.png", 176, 256);
pub const GUI_TILE_BEDROCK: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/bedrock.png", 192, 256);
pub const GUI_TILE_IRON_ORE: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/iron_ore.png", 208, 256);
pub const GUI_TILE_COAL_ORE: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/coal_ore.png", 224, 256);
pub const GUI_TILE_DIAMOND_ORE: GuiSheet =
    tile_sheet("assets/minecraft/textures/blocks/diamond_ore.png", 240, 256);
pub const GUI_TILE_REDSTONE_ORE: GuiSheet = tile_sheet(
    "assets/minecraft/textures/blocks/redstone_ore.png",
    256,
    1152,
);

pub const GUI_SHEETS: [GuiSheet; 31] = [
    GUI_TILE_STONE,
    GUI_TILE_DIRT,
    GUI_TILE_SAND,
    GUI_TILE_BEDROCK,
    GUI_TILE_IRON_ORE,
    GUI_TILE_COAL_ORE,
    GUI_TILE_DIAMOND_ORE,
    GUI_TILE_REDSTONE_ORE,
    GUI_WIDGETS,
    GUI_ICONS,
    GUI_FONT,
    GUI_BACKGROUND,
    GUI_INVENTORY,
    GUI_CHEST,
    GUI_FURNACE,
    GUI_DISPENSER,
    GUI_CRAFTING,
    GUI_ANVIL,
    GUI_ENCHANTING,
    GUI_BREWING,
    GUI_HOPPER,
    GUI_ACHIEVEMENT_MAP,
    GUI_STATS,
    GUI_BOOK,
    GUI_CREATIVE_ITEMS,
    GUI_CREATIVE_SEARCH,
    GUI_CREATIVE_INVENTORY,
    GUI_CREATIVE_TABS,
    GUI_GALACTIC,
    GUI_VILLAGER,
    GUI_BEACON,
];

fn colormap_center_of(image: &Image, fallback: u32) -> u32 {
    let (x, y) = (127 * image.width / 256, 127 * image.height / 256);
    let i = ((y * image.width + x) * 4) as usize;
    match image.rgba.get(i..i + 3) {
        Some(&[r, g, b]) => (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
        _ => fallback,
    }
}

fn colormap_center(jar: &mut VersionJar, path: &str, fallback: u32) -> u32 {
    let image = match jar.read(path).and_then(|bytes| decode_png(&bytes)) {
        Ok(image) => image,
        Err(e) => {
            log::warn!("cannot read {path}: {e}");
            return fallback;
        }
    };
    colormap_center_of(&image, fallback)
}

impl VersionJar {
    pub fn biome_colormaps(&mut self) -> Result<(Image, Image)> {
        let grass = decode_png(&self.read(GRASS_COLORMAP)?)?;
        let foliage = decode_png(&self.read(FOLIAGE_COLORMAP)?)?;
        Ok((grass, foliage))
    }

    pub fn gui_atlas(&mut self) -> Result<GuiAtlas> {
        self.gui_atlas_with(None, None, None)
    }

    pub fn gui_atlas_with(
        &mut self,
        decoded_blocks: Option<&DecodedBlocks>,
        grass_map: Option<&Image>,
        foliage_map: Option<&Image>,
    ) -> Result<GuiAtlas> {
        let mut image = self.gui_sheets()?;
        let icons = items::place_icons_with_blocks(
            self,
            &mut image.rgba,
            GUI_ATLAS_SIZE,
            GUI_ICONS_TOP,
            decoded_blocks,
        )?;
        let grass = grass_map.map_or_else(
            || colormap_center(self, GRASS_COLORMAP, 0x79c05a),
            |img| colormap_center_of(img, 0x79c05a),
        );
        let foliage = foliage_map.map_or_else(
            || colormap_center(self, FOLIAGE_COLORMAP, 0x59ae30),
            |img| colormap_center_of(img, 0x59ae30),
        );
        Ok(GuiAtlas {
            image,
            icons,
            grass,
            foliage,
        })
    }

    fn gui_sheets(&mut self) -> Result<Image> {
        let size = GUI_ATLAS_SIZE as usize;
        let mut rgba = vec![0u8; size * GUI_ATLAS_HEIGHT as usize * 4];
        let mut raw = Vec::with_capacity(GUI_SHEETS.len());
        for sheet in GUI_SHEETS {
            raw.push((sheet, self.read(sheet.path)?));
        }
        let decoded: Vec<(GuiSheet, Result<Image>)> = raw
            .into_par_iter()
            .map(|(sheet, bytes)| (sheet, decode_png(&bytes)))
            .collect();
        for (sheet, image) in decoded {
            let image = image?;
            let scale = image.width / sheet.size;
            if scale == 0 || image.width != image.height || image.width % sheet.size != 0 {
                return Err(Error::MissingFile(sheet.path.to_string()));
            }
            if scale == 1 {
                let row_bytes = sheet.size as usize * 4;
                for y in 0..sheet.size as usize {
                    let src = y * row_bytes;
                    let dst = (((sheet.y as usize + y) * size) + sheet.x as usize) * 4;
                    rgba[dst..dst + row_bytes].copy_from_slice(&image.rgba[src..src + row_bytes]);
                }
            } else {
                for y in 0..sheet.size {
                    for x in 0..sheet.size {
                        let src = (((y * scale) * image.width + x * scale) * 4) as usize;
                        let dst = (((sheet.y + y) as usize) * size + (sheet.x + x) as usize) * 4;
                        rgba[dst..dst + 4].copy_from_slice(&image.rgba[src..src + 4]);
                    }
                }
            }
        }
        Ok(Image {
            width: GUI_ATLAS_SIZE,
            height: GUI_ATLAS_HEIGHT,
            rgba,
        })
    }
}

pub const STEVE_SKIN: &str = "assets/minecraft/textures/entity/steve.png";
pub const ALEX_SKIN: &str = "assets/minecraft/textures/entity/alex.png";
pub const SKIN_SIZE: u32 = 64;

fn fit_texture(image: Image, width: u32, height: u32) -> Option<Image> {
    if width == image.width && height == image.height {
        return Some(image);
    }
    let scale = image.width / width;
    if scale == 0 || image.width != width * scale || image.height != height * scale {
        return None;
    }
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let offset = ((y * image.width + x) * scale * 4) as usize;
            rgba.extend_from_slice(&image.rgba[offset..offset + 4]);
        }
    }
    Some(Image {
        width,
        height,
        rgba,
    })
}

impl VersionJar {
    pub fn default_skins(&mut self) -> Result<(Image, Image)> {
        let mut load = |path: &str| -> Result<Image> {
            let image = decode_png(&self.read(path)?)?;
            fit_texture(image, SKIN_SIZE, SKIN_SIZE)
                .ok_or_else(|| Error::UnsupportedImage(path.to_string()))
        };
        Ok((load(STEVE_SKIN)?, load(ALEX_SKIN)?))
    }
}

pub const SUN_TEXTURE: &str = "assets/minecraft/textures/environment/sun.png";
pub const MOON_PHASES_TEXTURE: &str = "assets/minecraft/textures/environment/moon_phases.png";
pub const RAIN_TEXTURE: &str = "assets/minecraft/textures/environment/rain.png";
pub const SNOW_TEXTURE: &str = "assets/minecraft/textures/environment/snow.png";
pub const SHADOW_TEXTURE: &str = "assets/minecraft/textures/misc/shadow.png";

impl VersionJar {
    pub fn sky_textures(&mut self) -> Result<(Image, Image)> {
        let sun = decode_png(&self.read(SUN_TEXTURE)?)?;
        let moon = decode_png(&self.read(MOON_PHASES_TEXTURE)?)?;
        Ok((sun, moon))
    }

    pub fn weather_textures(&mut self) -> Result<(Image, Image)> {
        let rain = decode_png(&self.read(RAIN_TEXTURE)?)?;
        let snow = decode_png(&self.read(SNOW_TEXTURE)?)?;
        Ok((rain, snow))
    }

    pub fn particle_sheet(&mut self) -> Result<Image> {
        decode_png(&self.read(PARTICLE_TEXTURE)?)
    }

    pub fn footprint_texture(&mut self) -> Result<Image> {
        decode_png(&self.read(FOOTPRINT_TEXTURE)?)
    }

    /// Builds a 16 x 16 cell sheet from single particle textures
    /// (`textures/particle/<name>.png`), each scaled to its cell. A missing
    /// texture leaves its cell empty.
    pub fn particle_sprite_sheet(&mut self, cells: &[(usize, String)]) -> Image {
        self.particle_sprite_sheet_rows(cells, 16)
    }

    /// Like `particle_sprite_sheet` for a sheet `rows` cells tall (16 wide).
    pub fn particle_sprite_sheet_rows(&mut self, cells: &[(usize, String)], rows: usize) -> Image {
        const CELL: usize = 32;
        const SIDE: usize = CELL * 16;
        let height_px = CELL * rows;
        let mut rgba = vec![0u8; SIDE * height_px * 4];
        for (cell, name) in cells {
            let Ok(bytes) = self.read(&format!("assets/minecraft/textures/particle/{name}.png"))
            else {
                continue;
            };
            let Ok(image) = decode_png(&bytes) else {
                continue;
            };
            let (width, height) = (image.width as usize, image.height as usize);
            if *cell >= 16 * rows || image.rgba.len() != width * height * 4 {
                continue;
            }
            let (left, top) = (cell % 16 * CELL, cell / 16 * CELL);
            for y in 0..CELL {
                for x in 0..CELL {
                    let from = ((y * height / CELL) * width + x * width / CELL) * 4;
                    let to = ((top + y) * SIDE + left + x) * 4;
                    rgba[to..to + 4].copy_from_slice(&image.rgba[from..from + 4]);
                }
            }
        }
        Image {
            width: SIDE as u32,
            height: height_px as u32,
            rgba,
        }
    }
}

pub const CLOUDS_TEXTURE: &str = "assets/minecraft/textures/environment/clouds.png";
pub const UNDERWATER_TEXTURE: &str = "assets/minecraft/textures/misc/underwater.png";

fn parse_frame_ticks(meta: &[u8]) -> Option<u64> {
    let meta: serde_json::Value = serde_json::from_slice(meta).ok()?;
    let ticks = meta.get("animation")?.get("frametime")?.as_u64()?;
    Some(ticks.max(1))
}

/// The `frames` list of an animation, when every entry is a frame number (or `{"index": n}`).
fn parse_frame_order(meta: &[u8]) -> Option<Vec<usize>> {
    let meta: serde_json::Value = serde_json::from_slice(meta).ok()?;
    let frames = meta.get("animation")?.get("frames")?.as_array()?;
    let order: Option<Vec<usize>> = frames
        .iter()
        .map(|frame| {
            frame
                .as_u64()
                .or_else(|| frame.get("index").and_then(serde_json::Value::as_u64))
                .map(|n| n as usize)
        })
        .collect();
    order.filter(|order| !order.is_empty())
}

/// `image` (a stack of square frames) with its frames in `order`; `None` if one is missing.
fn reorder_frames(image: &Image, order: &[usize]) -> Option<Image> {
    let side = image.width as usize;
    if side == 0 || !(image.height as usize).is_multiple_of(side) {
        return None;
    }
    let frames = image.height as usize / side;
    let bytes = side * side * 4;
    let mut rgba = Vec::with_capacity(order.len() * bytes);
    for &n in order {
        if n >= frames {
            return None;
        }
        rgba.extend_from_slice(image.rgba.get(n * bytes..(n + 1) * bytes)?);
    }
    Some(Image {
        width: image.width,
        height: (order.len() * side) as u32,
        rgba,
    })
}

impl VersionJar {
    pub fn cloud_texture(&mut self) -> Result<Image> {
        decode_png(&self.read(CLOUDS_TEXTURE)?)
    }

    pub fn underwater_texture(&mut self) -> Result<Image> {
        decode_png(&self.read(UNDERWATER_TEXTURE)?)
    }

    pub fn screen_overlay_textures(&mut self) -> [Option<Image>; 4] {
        [
            "assets/minecraft/textures/blocks/fire_layer_1.png",
            "assets/minecraft/textures/misc/pumpkinblur.png",
            "assets/minecraft/textures/blocks/portal.png",
            "assets/minecraft/textures/misc/vignette.png",
        ]
        .map(|path| {
            self.read(path)
                .and_then(|bytes| decode_png(&bytes))
                .map_err(|e| log::warn!("cannot load {path}: {e}"))
                .ok()
        })
    }

    /// One of the two animated fire strips of 1.21.x (`0` or `1`) and how many ticks each
    /// frame lasts.
    pub fn fire_texture(&mut self, index: u8) -> Option<(Image, u64)> {
        let path = format!("assets/minecraft/textures/block/fire_{index}.png");
        let image = self
            .read(&path)
            .and_then(|bytes| decode_png(&bytes))
            .map_err(|e| log::warn!("cannot load {path}: {e}"))
            .ok()?;
        let frame_ticks = self
            .read(&format!("{path}.mcmeta"))
            .ok()
            .and_then(|bytes| parse_frame_ticks(&bytes))
            .unwrap_or(1);
        // `frames` lists the order the frames play in (fire_0 starts at frame 16, so its flames
        // are half a cycle ahead of fire_1's): put them in that order.
        let image = self
            .read(&format!("{path}.mcmeta"))
            .ok()
            .and_then(|bytes| parse_frame_order(&bytes))
            .and_then(|order| reorder_frames(&image, &order))
            .unwrap_or(image);
        Some((image, frame_ticks))
    }

    pub fn shadow_texture(&mut self) -> Result<Image> {
        decode_png(&self.read(SHADOW_TEXTURE)?)
    }

    pub fn panorama_textures(&mut self) -> Result<[Image; 6]> {
        let mut raw = Vec::with_capacity(6);
        for index in 0..6 {
            let path =
                format!("assets/minecraft/textures/gui/title/background/panorama_{index}.png");
            raw.push(self.read(&path)?);
        }
        let images: Result<Vec<Image>> = raw.into_par_iter().map(|b| decode_png(&b)).collect();
        images?
            .try_into()
            .map_err(|_| Error::UnsupportedImage("panorama face count mismatch".to_string()))
    }
}

pub const ARMOUR_MATERIALS: [&str; 5] = ["leather", "chainmail", "iron", "diamond", "gold"];
pub const ARMOUR_WIDTH: u32 = 64;
pub const ARMOUR_HEIGHT: u32 = 32;
pub const ARMOUR_TEXTURES: usize = ARMOUR_MATERIALS.len() * 2 + 2;

impl VersionJar {
    pub fn armour_textures(&mut self) -> Vec<Option<Image>> {
        let mut paths = Vec::with_capacity(ARMOUR_TEXTURES);
        for material in ARMOUR_MATERIALS {
            for layer in 1..=2 {
                paths.push(format!(
                    "assets/minecraft/textures/models/armor/{material}_layer_{layer}.png"
                ));
            }
        }
        for layer in 1..=2 {
            paths.push(format!(
                "assets/minecraft/textures/models/armor/leather_layer_{layer}_overlay.png"
            ));
        }
        paths
            .iter()
            .map(|path| {
                let image = match self.read(path).and_then(|bytes| decode_png(&bytes)) {
                    Ok(image) => image,
                    Err(e) => {
                        log::warn!("cannot load armour texture {path}: {e}");
                        return None;
                    }
                };
                fit_texture(image, ARMOUR_WIDTH, ARMOUR_HEIGHT)
            })
            .collect()
    }
}

fn texture_stem<'a>(name: &'a str, dir: &str) -> Option<&'a str> {
    let stem = name.strip_prefix(dir)?.strip_suffix(".png")?;
    (!stem.is_empty() && !stem.contains('/')).then_some(stem)
}

/// The atlas tile name of an entity texture file, like `entity/chest/normal`.
fn entity_tile_name(name: &str) -> Option<&str> {
    let tile = name
        .strip_prefix("assets/minecraft/textures/")?
        .strip_suffix(".png")?;
    ENTITY_TILE_DIRS
        .iter()
        .filter_map(|dir| tile.strip_prefix(dir))
        .any(|stem| !stem.is_empty() && !stem.contains('/'))
        .then_some(tile)
}

/// Texture files as their path and tile name.
type TexturePaths<'a> = Vec<(&'a str, &'a str)>;

/// Splits the textures into the ones that get a tile and their `_n` and `_s` companions.
fn split_companions(textures: TexturePaths<'_>) -> (TexturePaths<'_>, TexturePaths<'_>) {
    let stems: FxHashSet<&str> = textures.iter().map(|(_, stem)| *stem).collect();
    textures
        .into_iter()
        .partition(|(_, stem)| !atlas::is_companion(stem, |base| stems.contains(base)))
}

pub fn encode_png(image: &Image) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&image.rgba)?;
    writer.finish()?;
    Ok(out)
}

pub fn decode_png(bytes: &[u8]) -> Result<Image> {
    decode_png_limited(bytes, MAX_IMAGE_SIZE)
}

fn decode_png_limited(bytes: &[u8], max_edge: u32) -> Result<Image> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if width == 0 || height == 0 || width > max_edge || height > max_edge {
        return Err(Error::UnsupportedImage(format!(
            "dimensions {width}x{height} out of range"
        )));
    }
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| Error::UnsupportedImage("image too large".to_string()))?;
    let mut buf = vec![0u8; size];
    let frame = reader.next_frame(&mut buf)?;
    let len = frame.buffer_size();
    let pixels = width as usize * height as usize;

    let rgba = match (frame.color_type, frame.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => {
            buf.truncate(len);
            buf
        }
        (png::ColorType::Rgb, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(pixels * 4);
            for &[r, g, b] in buf[..len].as_chunks::<3>().0 {
                out.extend_from_slice(&[r, g, b, 255]);
            }
            out
        }
        (png::ColorType::Grayscale, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(pixels * 4);
            for &g in &buf[..len] {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(pixels * 4);
            for &[g, a] in buf[..len].as_chunks::<2>().0 {
                out.extend_from_slice(&[g, g, g, a]);
            }
            out
        }
        (color, depth) => {
            return Err(Error::UnsupportedImage(format!(
                "unexpected decoded format {color:?} {depth:?}"
            )));
        }
    };
    if rgba.len() != pixels * 4 {
        return Err(Error::UnsupportedImage(
            "pixel data size mismatch".to_string(),
        ));
    }
    Ok(Image {
        width,
        height,
        rgba,
    })
}

const TEXTURE_BUDGET: usize = 256 * 1024 * 1024;
const DECODE_BATCH_COST: u64 = 128 * 1024 * 1024;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

type TextureFile = (String, String, Vec<u8>);

fn png_decode_cost(bytes: &[u8]) -> u64 {
    let be = |at: usize| {
        bytes
            .get(at..at + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map(u32::from_be_bytes)
    };
    if !bytes.starts_with(&PNG_SIGNATURE) {
        return 0;
    }
    match (be(16), be(20)) {
        (Some(w), Some(h)) if w <= MAX_IMAGE_SIZE && h <= MAX_IMAGE_SIZE => {
            u64::from(w) * u64::from(h) * 8
        }
        _ => 0,
    }
}

fn decode_textures(
    files: impl Iterator<Item = Result<TextureFile>>,
    budget: usize,
    batch_limit: u64,
) -> Result<Vec<(String, Image)>> {
    let mut tiles = Vec::new();
    let mut used = 0;
    let mut batch = Vec::new();
    let mut batch_cost: u64 = 0;
    for file in files {
        let file = file?;
        let cost = png_decode_cost(&file.2).saturating_add(file.2.len() as u64);
        if !batch.is_empty() && batch_cost.saturating_add(cost) > batch_limit {
            decode_batch(std::mem::take(&mut batch), &mut tiles, &mut used, budget)?;
            batch_cost = 0;
        }
        batch_cost = batch_cost.saturating_add(cost);
        batch.push(file);
    }
    decode_batch(batch, &mut tiles, &mut used, budget)?;
    Ok(tiles)
}

/// `decode_textures` for `_n` and `_s` textures. The game can do without them, so the ones that
/// cannot be read or do not fit the budget are skipped.
fn decode_companions(
    files: impl Iterator<Item = Result<TextureFile>>,
    budget: usize,
    batch_limit: u64,
) -> Result<Vec<(String, Image)>> {
    let mut used = 0u64;
    let files = files.filter_map(|file| match file {
        Ok(file) => {
            // The decode cost counts every pixel twice.
            let size = png_decode_cost(&file.2) / 2;
            if used + size > budget as u64 {
                log::warn!("skipping texture {}: over the texture budget", file.0);
                return None;
            }
            used += size;
            Some(Ok(file))
        }
        Err(e) => {
            log::warn!("skipping a normal or specular texture: {e}");
            None
        }
    });
    decode_textures(files, budget, batch_limit)
}

fn decode_batch(
    batch: Vec<TextureFile>,
    tiles: &mut Vec<(String, Image)>,
    used: &mut usize,
    budget: usize,
) -> Result<()> {
    let decoded: Vec<(String, String, Result<Image>)> = batch
        .into_par_iter()
        .map(|(name, stem, bytes)| (name, stem, decode_png(&bytes)))
        .collect();
    for (name, stem, result) in decoded {
        match result {
            Ok(image) => {
                *used += image.rgba.len();
                if *used > budget {
                    return Err(Error::InvalidResourcePack(
                        "terrain texture budget exceeded",
                    ));
                }
                tiles.push((stem, image));
            }
            Err(e) => log::warn!("skipping texture {name}: {e}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    #[test]
    fn the_fire_frame_time_comes_from_the_animation_file() {
        assert_eq!(
            parse_frame_ticks(br#"{"animation":{"frametime":2}}"#),
            Some(2)
        );
        assert_eq!(
            parse_frame_ticks(br#"{"animation":{"frametime":0}}"#),
            Some(1)
        );
        assert_eq!(parse_frame_ticks(br#"{"animation":{}}"#), None);
        assert_eq!(parse_frame_ticks(b"not json"), None);
    }

    #[test]
    fn a_frame_list_reorders_the_strip() {
        let order = parse_frame_order(br#"{"animation":{"frames":[1,{"index":0}]}}"#).unwrap();
        assert_eq!(order, vec![1, 0]);
        assert_eq!(parse_frame_order(br#"{"animation":{}}"#), None);
        let mut rgba = vec![1u8; 4];
        rgba.extend_from_slice(&[2u8; 4]);
        let image = Image {
            width: 1,
            height: 2,
            rgba,
        };
        let flipped = reorder_frames(&image, &order).unwrap();
        assert_eq!(flipped.rgba, [2, 2, 2, 2, 1, 1, 1, 1]);
        assert!(reorder_frames(&image, &[2]).is_none());
    }

    fn encode(
        w: u32,
        h: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        palette: Option<(&[u8], &[u8])>,
        data: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(depth);
        if let Some((pal, trns)) = palette {
            enc.set_palette(pal.to_vec());
            enc.set_trns(trns.to_vec());
        }
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(data).unwrap();
        writer.finish().unwrap();
        out
    }

    pub(super) struct TempDir(pub(super) PathBuf);

    impl TempDir {
        pub(super) fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!(
                "mako-assets-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn write_jar(root: &Path, id: &str, entries: &[(&str, Vec<u8>)]) {
        let dir = root.join("versions").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let file = std::fs::File::create(dir.join(format!("{id}.jar"))).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn decodes_rgba() {
        let data = [1, 2, 3, 4, 5, 6, 7, 8];
        let png = encode(
            2,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &data,
        );
        let img = decode_png(&png).unwrap();
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.rgba, data);
    }

    #[test]
    fn encoded_png_decodes_to_the_same_pixels() {
        let image = Image {
            width: 3,
            height: 2,
            rgba: (0..24).collect(),
        };
        assert_eq!(decode_png(&encode_png(&image).unwrap()).unwrap(), image);
    }

    #[test]
    fn decodes_rgb() {
        let png = encode(
            2,
            1,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            &[1, 2, 3, 4, 5, 6],
        );
        assert_eq!(decode_png(&png).unwrap().rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn decodes_gray_and_gray_alpha() {
        let gray = encode(
            2,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &[10, 20],
        );
        assert_eq!(
            decode_png(&gray).unwrap().rgba,
            [10, 10, 10, 255, 20, 20, 20, 255]
        );
        let ga = encode(
            1,
            1,
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Eight,
            None,
            &[30, 128],
        );
        assert_eq!(decode_png(&ga).unwrap().rgba, [30, 30, 30, 128]);
    }

    #[test]
    fn decodes_palette_with_transparency() {
        let png = encode(
            2,
            1,
            png::ColorType::Indexed,
            png::BitDepth::Eight,
            Some((&[255, 0, 0, 0, 255, 0], &[100])),
            &[0, 1],
        );
        assert_eq!(
            decode_png(&png).unwrap().rgba,
            [255, 0, 0, 100, 0, 255, 0, 255]
        );
    }

    #[test]
    fn decodes_sixteen_bit() {
        let png = encode(
            1,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Sixteen,
            None,
            &[0xFF, 0x00, 0x80, 0x00, 0x00, 0x00, 0xFF, 0xFF],
        );
        let img = decode_png(&png).unwrap();
        assert_eq!(img.rgba.len(), 4);
        assert_eq!(img.rgba[0], 0xFF);
        assert_eq!(img.rgba[3], 0xFF);
    }

    #[test]
    fn rejects_garbage_and_oversized() {
        assert!(decode_png(b"not a png").is_err());
        let big = encode(
            4097,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &vec![0; 4097],
        );
        assert!(matches!(decode_png(&big), Err(Error::UnsupportedImage(_))));
    }

    fn tile(edge: u32) -> Vec<u8> {
        encode(
            edge,
            edge,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            &vec![9; (edge * edge * 4) as usize],
        )
    }

    fn files(count: usize, edge: u32) -> impl Iterator<Item = Result<TextureFile>> {
        (0..count).map(move |i| Ok((format!("t{i}.png"), format!("t{i}"), tile(edge))))
    }

    fn stems(tiles: &[(String, Image)]) -> Vec<&str> {
        tiles.iter().map(|(stem, _)| stem.as_str()).collect()
    }

    #[test]
    fn textures_decode_in_order_across_batches_and_skip_broken_files() {
        let mut list: Vec<TextureFile> = files(5, 4).map(|file| file.unwrap()).collect();
        list.insert(2, ("bad.png".into(), "bad".into(), b"not a png".to_vec()));
        for batch_limit in [1, 4 * 4 * 8 * 2, u64::MAX] {
            let tiles =
                decode_textures(list.iter().cloned().map(Ok), usize::MAX, batch_limit).unwrap();
            assert_eq!(stems(&tiles), ["t0", "t1", "t2", "t3", "t4"]);
        }
    }

    #[test]
    fn the_texture_budget_counts_decoded_bytes() {
        let each = 4 * 4 * 4;
        assert_eq!(decode_textures(files(3, 4), each * 3, 1).unwrap().len(), 3);
        assert!(matches!(
            decode_textures(files(3, 4), each * 3 - 1, 1),
            Err(Error::InvalidResourcePack(_))
        ));
        assert!(matches!(
            decode_textures(files(3, 4), each * 3 - 1, u64::MAX),
            Err(Error::InvalidResourcePack(_))
        ));
    }

    #[test]
    fn companions_over_the_budget_or_unreadable_are_skipped() {
        let each = 4 * 4 * 4;
        let missing = std::iter::once_with(|| Err(Error::MissingFile("x_n.png".into())));
        let list = missing.chain(files(3, 4));
        let tiles = decode_companions(list, each * 3 - 1, u64::MAX).unwrap();
        assert_eq!(stems(&tiles), ["t0", "t1"]);
    }

    #[test]
    fn entity_textures_bring_their_companions() {
        let image = |w: u32, h: u32, v: u8| {
            encode(
                w,
                h,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                None,
                &vec![v; (w * h * 4) as usize],
            )
        };
        let dir = "assets/minecraft/textures/";
        let tmp = TempDir::new();
        write_jar(
            &tmp.0,
            "v",
            &[
                (&format!("{dir}block/stone.png"), image(4, 4, 1)),
                (&format!("{dir}block/stone_s.png"), image(4, 4, 2)),
                (&format!("{dir}block/bad.png"), b"not a png".to_vec()),
                (&format!("{dir}block/bad_n.png"), image(4, 4, 3)),
                (&format!("{dir}entity/chest/normal.png"), image(4, 4, 4)),
                (&format!("{dir}entity/chest/normal_n.png"), image(4, 4, 5)),
                (&format!("{dir}entity/signs/oak.png"), image(4, 2, 6)),
                (&format!("{dir}entity/signs/oak_n.png"), image(8, 4, 7)),
            ],
        );
        let atlas = MinecraftDir::at(&tmp.0)
            .version("v")
            .unwrap()
            .block_atlas_with_entities()
            .unwrap();
        let mut keys: Vec<_> = atlas.tiles.keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["entity/chest/normal", "entity/signs/oak", "stone"]);
        let first_pixel = |image: &Image, name: &str| {
            let rect = atlas.tiles[name];
            let x = (rect.u0 * image.width as f32 - 0.5).round() as usize;
            let y = (rect.v0 * image.height as f32 - 0.5).round() as usize;
            image.rgba[(y * image.width as usize + x) * 4]
        };
        let normals = atlas.normals.as_deref().unwrap();
        assert_eq!(first_pixel(normals, "entity/chest/normal"), 5);
        assert_eq!(first_pixel(normals, "entity/signs/oak"), 7);
        assert_eq!(first_pixel(normals, "stone"), FLAT_NORMAL[0]);
        let specular = atlas.specular.as_deref().unwrap();
        assert_eq!(first_pixel(specular, "stone"), 2);
    }

    #[test]
    fn decoding_stops_reading_once_the_budget_is_exceeded() {
        let read = std::cell::Cell::new(0);
        let counted = files(50, 4).inspect(|_| read.set(read.get() + 1));
        let result = decode_textures(counted, 4 * 4 * 4 * 2, 1);
        assert!(matches!(result, Err(Error::InvalidResourcePack(_))));
        assert_eq!(read.get(), 4);
    }

    #[test]
    fn broken_files_count_toward_the_batch_limit() {
        let broken = (0..10).map(|i| -> Result<TextureFile> {
            Ok((format!("bad{i}.png"), format!("bad{i}"), vec![0u8; 1 << 20]))
        });
        let read = std::cell::Cell::new(0);
        let counted = files(3, 4)
            .chain(broken)
            .inspect(|_| read.set(read.get() + 1));
        let result = decode_textures(counted, 4 * 4 * 4 * 2, 4 << 20);
        assert!(matches!(result, Err(Error::InvalidResourcePack(_))));
        assert_eq!(read.get(), 7);
    }

    #[test]
    fn a_batch_is_limited_by_the_size_in_the_png_header() {
        assert_eq!(png_decode_cost(&tile(4)), 4 * 4 * 8);
        assert_eq!(png_decode_cost(b"not a png"), 0);
        let big = encode(
            4097,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            &vec![0; 4097],
        );
        assert_eq!(png_decode_cost(&big), 0);
    }

    #[test]
    fn locate_prefers_env_override() {
        let tmp = TempDir::new();
        let dir = tmp.0.clone();
        let found = MinecraftDir::locate_with(|k| {
            (k == "MAKO_MINECRAFT_DIR").then(|| dir.clone().into_os_string())
        })
        .unwrap();
        assert_eq!(found.root(), tmp.0);
    }

    #[test]
    fn locate_fails_when_missing() {
        let missing = std::env::temp_dir().join("mako-assets-does-not-exist-xyz");
        let result = MinecraftDir::locate_with(|k| {
            (k == "MAKO_MINECRAFT_DIR").then(|| missing.clone().into_os_string())
        });
        assert!(matches!(result, Err(Error::MinecraftDirNotFound)));
        assert!(matches!(
            MinecraftDir::locate_with(|_| None),
            Err(Error::MinecraftDirNotFound)
        ));
    }

    #[test]
    fn locate_uses_platform_default() {
        let tmp = TempDir::new();
        let base = tmp.0.clone();
        let expected = if cfg!(windows) {
            base.join(".minecraft")
        } else if cfg!(target_os = "macos") {
            base.join("Library")
                .join("Application Support")
                .join("minecraft")
        } else {
            base.join(".minecraft")
        };
        std::fs::create_dir_all(&expected).unwrap();
        let found = MinecraftDir::locate_with(|k| {
            (k == "APPDATA" || k == "HOME").then(|| base.clone().into_os_string())
        })
        .unwrap();
        assert_eq!(found.root(), expected);
    }

    #[test]
    fn version_and_read() {
        let tmp = TempDir::new();
        write_jar(&tmp.0, "1.8.9", &[("a/b.txt", b"hello".to_vec())]);
        let dir = MinecraftDir::at(&tmp.0);
        let mut jar = dir.version("1.8.9").unwrap();
        assert_eq!(jar.read("a/b.txt").unwrap(), b"hello");
        assert!(matches!(jar.read("nope"), Err(Error::MissingFile(_))));
        assert!(matches!(
            dir.version("9.9.9"),
            Err(Error::VersionNotInstalled(_))
        ));
        assert!(matches!(
            dir.version("../1.8.9"),
            Err(Error::VersionNotInstalled(_))
        ));
    }

    #[test]
    fn metadata_helpers_locate_jar_asset_index_and_reports() {
        let tmp = TempDir::new();
        let dir = MinecraftDir::at(&tmp.0);
        assert!(!dir.has_version("1.21.11"));
        assert!(!dir.has_version("../1.21.11"));

        write_jar(&tmp.0, "1.21.11", &[("pack.mcmeta", b"{}".to_vec())]);
        assert!(dir.has_version("1.21.11"));
        assert!(matches!(
            dir.asset_index_for_version("1.21.11"),
            Err(Error::VersionNotInstalled(_))
        ));

        let json_path = dir.version_json_path("1.21.11").unwrap();
        std::fs::write(&json_path, br#"{"assetIndex":{"id":"29"},"assets":"29"}"#).unwrap();
        assert_eq!(dir.asset_index_for_version("1.21.11").unwrap(), "29");

        std::fs::write(&json_path, br#"{"assets":"legacy"}"#).unwrap();
        assert_eq!(dir.asset_index_for_version("1.21.11").unwrap(), "legacy");

        std::fs::write(&json_path, br#"{"assetIndex":{"id":"../bad"}}"#).unwrap();
        assert!(matches!(
            dir.asset_index_for_version("1.21.11"),
            Err(Error::InvalidMetadata(_))
        ));

        assert_eq!(dir.blocks_report_path("1.21.11"), None);
        assert_eq!(dir.blocks_report_path("../1.21.11"), None);
        let shared = tmp.0.join("reports/blocks.json");
        std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
        std::fs::write(&shared, b"{}").unwrap();
        assert_eq!(dir.blocks_report_path("1.21.11"), Some(shared));

        let versioned = tmp.0.join("versions/1.21.11/reports/blocks.json");
        std::fs::create_dir_all(versioned.parent().unwrap()).unwrap();
        std::fs::write(&versioned, b"{}").unwrap();
        assert_eq!(dir.blocks_report_path("1.21.11"), Some(versioned));

        assert_eq!(dir.registries_report_path("1.21.11"), None);
        assert_eq!(dir.registries_report_path("../1.21.11"), None);
        let registries = tmp.0.join("versions/1.21.11/reports/registries.json");
        std::fs::write(&registries, b"{}").unwrap();
        assert_eq!(dir.registries_report_path("1.21.11"), Some(registries));
    }

    #[test]
    fn block_atlas_from_jar_supports_both_dirs() {
        let tile = |v: u8| {
            encode(
                2,
                2,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                None,
                &[v; 16],
            )
        };
        for sub in ["blocks", "block"] {
            let tmp = TempDir::new();
            let prefix = format!("assets/minecraft/textures/{sub}/");
            write_jar(
                &tmp.0,
                "v",
                &[
                    (&format!("{prefix}dirt.png"), tile(1)),
                    (&format!("{prefix}stone.png"), tile(2)),
                    (&format!("{prefix}stone.png.mcmeta"), b"{}".to_vec()),
                    (&format!("{prefix}sub/ignored.png"), tile(3)),
                    ("assets/minecraft/textures/items/apple.png", tile(4)),
                ],
            );
            let atlas = MinecraftDir::at(&tmp.0)
                .version("v")
                .unwrap()
                .block_atlas()
                .unwrap();
            let mut keys: Vec<_> = atlas.tiles.keys().cloned().collect();
            keys.sort();
            assert_eq!(keys, ["dirt", "stone"]);
        }
    }

    #[test]
    fn default_skins_must_be_64_square() {
        let skin = |w: u32, h: u32| {
            encode(
                w,
                h,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                None,
                &vec![7; (w * h * 4) as usize],
            )
        };
        let tmp = TempDir::new();
        write_jar(
            &tmp.0,
            "ok",
            &[(STEVE_SKIN, skin(64, 64)), (ALEX_SKIN, skin(64, 64))],
        );
        let (steve, alex) = MinecraftDir::at(&tmp.0)
            .version("ok")
            .unwrap()
            .default_skins()
            .unwrap();
        assert_eq!((steve.width, alex.height), (64, 64));
        write_jar(
            &tmp.0,
            "old",
            &[(STEVE_SKIN, skin(64, 32)), (ALEX_SKIN, skin(64, 64))],
        );
        let mut jar = MinecraftDir::at(&tmp.0).version("old").unwrap();
        assert!(matches!(
            jar.default_skins(),
            Err(Error::UnsupportedImage(_))
        ));
        write_jar(&tmp.0, "none", &[(STEVE_SKIN, skin(64, 64))]);
        let mut jar = MinecraftDir::at(&tmp.0).version("none").unwrap();
        assert!(matches!(jar.default_skins(), Err(Error::MissingFile(_))));
    }

    #[test]
    fn armour_textures_load_by_material_and_skip_bad_sizes() {
        let image = |w: u32, h: u32| {
            encode(
                w,
                h,
                png::ColorType::Rgba,
                png::BitDepth::Eight,
                None,
                &vec![9; (w * h * 4) as usize],
            )
        };
        let dir = "assets/minecraft/textures/models/armor/";
        let tmp = TempDir::new();
        write_jar(
            &tmp.0,
            "armour",
            &[
                (&format!("{dir}iron_layer_1.png"), image(64, 32)),
                (&format!("{dir}iron_layer_2.png"), image(64, 64)),
                (&format!("{dir}leather_layer_2_overlay.png"), image(64, 32)),
            ],
        );
        let textures = MinecraftDir::at(&tmp.0)
            .version("armour")
            .unwrap()
            .armour_textures();
        assert_eq!(textures.len(), ARMOUR_TEXTURES);
        assert!(textures[4].is_some());
        assert!(textures[5].is_none());
        assert!(textures[ARMOUR_TEXTURES - 1].is_some());
        assert_eq!(textures.iter().flatten().count(), 2);
    }

    #[test]
    fn banner_slots_stay_inside_the_atlas_and_clear_the_galactic_font() {
        let font_right = GUI_GALACTIC.x + GUI_GALACTIC.size;
        let font_bottom = GUI_GALACTIC.y + GUI_GALACTIC.size;
        let mut seen = std::collections::HashSet::new();
        for slot in 0..BANNER_SLOTS {
            let (x, y) = banner_slot_origin(slot).unwrap();
            assert!(x + BANNER_CELL <= GUI_ATLAS_SIZE);
            assert!(y + BANNER_CELL <= GUI_WINDOWS_TOP);
            assert!(y >= GUI_GALACTIC.y);
            assert!(x >= font_right || y >= font_bottom);
            assert!(seen.insert((x, y)));
        }
        assert!(banner_slot_origin(BANNER_SLOTS).is_none());
    }
    #[test]
    #[ignore]
    fn real_jar_block_atlas() {
        let dir = MinecraftDir::locate().unwrap();
        let mut jar = dir.version("1.8.9").unwrap();
        let atlas = jar.block_atlas().unwrap();
        for name in [
            "grass_top",
            "grass_side",
            "grass_side_overlay",
            "dirt",
            "stone",
        ] {
            assert!(atlas.tiles.contains_key(name), "missing {name}");
        }
        println!(
            "tiles={} atlas={}x{}",
            atlas.tiles.len(),
            atlas.image.width,
            atlas.image.height
        );
    }
}

#[cfg(test)]
mod pack_tests;
