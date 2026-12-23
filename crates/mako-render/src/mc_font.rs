//! The 1.21.x font: provider JSON files plus bitmaps, read at runtime from the
//! player's own game files. Nothing from the game is stored in this repository.
//!
//! The format is the public resource pack font format: `bitmap` providers
//! (a PNG cut into a grid of cells), `space` providers (fixed advances),
//! `reference` providers (another font file, with an optional filter) and
//! `unihex` providers (a zip of `.hex` files for the big Unicode fallback).
//! Providers are tried in order and the first one that has a character wins.

use std::collections::HashMap;
use std::io::Read;

/// Reads one file by its path inside the game files (`assets/minecraft/...`).
pub type ReadFn<'a> = dyn FnMut(&str) -> Option<Vec<u8>> + 'a;

const MAX_DEPTH: u32 = 8;
const MAX_PROVIDERS: usize = 512;
const MAX_HEX_BYTES: u64 = 64 * 1024 * 1024;
/// Height of a line in GUI pixels, and where the baseline sits inside it.
pub const LINE_HEIGHT: f32 = 9.0;
pub const BASELINE: f32 = 7.0;
/// Glyphs of a `unihex` file are 16 rows tall and drawn at half size.
const HEX_ROWS: usize = 16;
const HEX_SCALE: f32 = 0.5;
const MISSING_W: usize = 5;
const MISSING_H: usize = 8;

/// Options a provider `filter` is tested against: the normal font, not the
/// "force Unicode" one, and not the Japanese variant.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FilterOptions {
    pub uniform: bool,
    pub jp: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Filter {
    pub uniform: Option<bool>,
    pub jp: Option<bool>,
}

impl Filter {
    fn allows(&self, options: FilterOptions) -> bool {
        self.uniform.is_none_or(|v| v == options.uniform) && self.jp.is_none_or(|v| v == options.jp)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeOverride {
    pub from: u32,
    pub to: u32,
    pub left: u8,
    pub right: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Provider {
    Bitmap {
        file: String,
        height: f32,
        ascent: f32,
        chars: Vec<Vec<char>>,
    },
    Space {
        advances: Vec<(char, f32)>,
    },
    Reference {
        id: String,
    },
    Unihex {
        hex_file: String,
        overrides: Vec<SizeOverride>,
    },
    /// A provider type this renderer does not draw (such as `ttf`).
    Unsupported(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub filter: Filter,
    pub provider: Provider,
}

fn first_char(value: &serde_json::Value) -> Option<char> {
    value.as_str()?.chars().next()
}

/// One font file out of the same file of several resource packs, given bottom to top. The real
/// client looks for a character in the top pack's providers first and keeps the ones below
/// (`1.21.11-pack-screen`, frame `words_pause`: a pack with two letters changes only those).
pub fn merge_layers(layers: &[Vec<u8>]) -> Option<Vec<u8>> {
    if let [only] = layers {
        return Some(only.clone());
    }
    let mut providers = Vec::new();
    for layer in layers.iter().rev() {
        let mut root = match serde_json::from_slice::<serde_json::Value>(layer) {
            Ok(root) => root,
            Err(error) => {
                log::warn!("a pack's font file is not used: {error}");
                continue;
            }
        };
        if let Some(list) = root.get_mut("providers").and_then(|v| v.as_array_mut()) {
            providers.append(list);
        }
    }
    if layers.is_empty() {
        return None;
    }
    serde_json::to_vec(&serde_json::json!({ "providers": providers })).ok()
}

/// Parses the `providers` array of one font JSON file. Entries that are
/// malformed are skipped, so one bad provider does not lose the whole font.
pub fn parse_font(json: &[u8]) -> Vec<Entry> {
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let Some(list) = root.get("providers").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    list.iter()
        .take(MAX_PROVIDERS)
        .filter_map(parse_provider)
        .collect()
}

fn parse_provider(value: &serde_json::Value) -> Option<Entry> {
    let kind = value.get("type")?.as_str()?;
    let filter = value
        .get("filter")
        .map(|f| Filter {
            uniform: f.get("uniform").and_then(|v| v.as_bool()),
            jp: f.get("jp").and_then(|v| v.as_bool()),
        })
        .unwrap_or_default();
    let provider = match kind {
        "bitmap" => {
            let file = value.get("file")?.as_str()?.to_string();
            let ascent = value.get("ascent")?.as_f64()? as f32;
            let height = value.get("height").and_then(|v| v.as_f64()).unwrap_or(8.0) as f32;
            let rows = value.get("chars")?.as_array()?;
            let chars = rows
                .iter()
                .map(|row| row.as_str().map(|s| s.chars().collect::<Vec<_>>()))
                .collect::<Option<Vec<_>>>()?;
            if height <= 0.0 || chars.is_empty() {
                return None;
            }
            Provider::Bitmap {
                file,
                height,
                ascent,
                chars,
            }
        }
        "space" => {
            let table = value.get("advances")?.as_object()?;
            let mut advances = Vec::new();
            for (key, advance) in table {
                if let (Some(c), Some(a)) = (key.chars().next(), advance.as_f64()) {
                    advances.push((c, a as f32));
                }
            }
            advances.sort_by_key(|(c, _)| *c);
            Provider::Space { advances }
        }
        "reference" => Provider::Reference {
            id: value.get("id")?.as_str()?.to_string(),
        },
        "unihex" => {
            let hex_file = value.get("hex_file")?.as_str()?.to_string();
            let mut overrides = Vec::new();
            if let Some(list) = value.get("size_overrides").and_then(|v| v.as_array()) {
                for item in list {
                    let (Some(from), Some(to)) = (
                        item.get("from").and_then(first_char),
                        item.get("to").and_then(first_char),
                    ) else {
                        continue;
                    };
                    let left = item.get("left").and_then(|v| v.as_u64()).unwrap_or(0);
                    let right = item.get("right").and_then(|v| v.as_u64()).unwrap_or(0);
                    overrides.push(SizeOverride {
                        from: from as u32,
                        to: to as u32,
                        left: left.min(31) as u8,
                        right: right.min(31) as u8,
                    });
                }
            }
            Provider::Unihex {
                hex_file,
                overrides,
            }
        }
        other => Provider::Unsupported(other.to_string()),
    };
    Some(Entry { filter, provider })
}

/// `minecraft:include/space` becomes `assets/minecraft/font/include/space.json`.
pub fn font_path(id: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("assets/{namespace}/font/{path}.json")
}

/// `minecraft:font/ascii.png` becomes `assets/minecraft/textures/font/ascii.png`.
pub fn texture_path(id: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("assets/{namespace}/textures/{path}")
}

/// `minecraft:font/unifont.zip` becomes `assets/minecraft/font/unifont.zip`.
pub fn file_path(id: &str) -> String {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    format!("assets/{namespace}/{path}")
}

/// Follows `reference` providers and drops the ones a filter excludes, in the
/// order a character is searched for.
pub fn flatten(
    id: &str,
    read: &mut ReadFn<'_>,
    options: FilterOptions,
    depth: u32,
    out: &mut Vec<Entry>,
) {
    if depth > MAX_DEPTH || out.len() > MAX_PROVIDERS {
        return;
    }
    let Some(bytes) = read(&font_path(id)) else {
        log::warn!("font file {id} is missing");
        return;
    };
    for entry in parse_font(&bytes) {
        if !entry.filter.allows(options) {
            continue;
        }
        match &entry.provider {
            Provider::Reference { id } => flatten(id, read, options, depth + 1, out),
            _ => out.push(entry),
        }
    }
}

/// Alpha bitmap of one glyph, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bitmap {
    pub w: u32,
    pub h: u32,
    pub alpha: Vec<u8>,
}

/// One resolved character: how far the pen moves, and the ink to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphInfo {
    pub advance: f32,
    pub ink: Option<Ink>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ink {
    /// Size on screen in GUI pixels.
    pub width: f32,
    pub height: f32,
    /// Distance from the top of the line to the top of the ink.
    pub top: f32,
    pub bitmap: Bitmap,
}

#[derive(Debug)]
struct Sheet {
    w: u32,
    alpha: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
struct Cell {
    sheet: u32,
    x: u32,
    y: u32,
    /// Opaque width in bitmap pixels, from the rightmost non-transparent column.
    width: u32,
    cell_h: u32,
    scale: f32,
    ascent: f32,
}

#[derive(Debug, Clone, Copy)]
enum Source {
    Space(f32),
    Cell(Cell),
}

/// Rightmost non-transparent column of a cell, plus one. 0 for an empty cell.
pub fn measure_width(alpha: &[u8], sheet_w: u32, x: u32, y: u32, cw: u32, ch: u32) -> u32 {
    for col in (0..cw).rev() {
        for row in 0..ch {
            let at = ((y + row) * sheet_w + x + col) as usize;
            if alpha.get(at).is_some_and(|&a| a != 0) {
                return col + 1;
            }
        }
    }
    0
}

/// Advance of a bitmap glyph: its measured width scaled to the font height,
/// plus one pixel of spacing.
pub fn bitmap_advance(width: u32, scale: f32) -> f32 {
    (0.5 + width as f32 * scale).floor() + 1.0
}

#[derive(Debug)]
struct Hex {
    data: Vec<u8>,
    /// (code point, start, length) sorted by code point; the first file wins.
    index: Vec<(u32, u32, u16)>,
    overrides: Vec<SizeOverride>,
}

/// Pixels of one `.hex` glyph: 8, 16, 24 or 32 wide, 16 rows.
pub fn decode_hex_glyph(digits: &[u8]) -> Option<(usize, Vec<bool>)> {
    let per_row = match digits.len() {
        32 => 2,
        64 => 4,
        96 => 6,
        128 => 8,
        _ => return None,
    };
    let width = per_row * 4;
    let mut pixels = vec![false; width * HEX_ROWS];
    for (i, &d) in digits.iter().enumerate() {
        let v = (d as char).to_digit(16)? as u8;
        let row = i / per_row;
        let col = (i % per_row) * 4;
        for bit in 0..4 {
            pixels[row * width + col + bit] = v & (8 >> bit) != 0;
        }
    }
    Some((width, pixels))
}

impl Hex {
    fn from_zip(bytes: &[u8], overrides: Vec<SizeOverride>) -> Option<Self> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
        let mut names: Vec<String> = archive
            .file_names()
            .filter_map(|name| name.ok().map(|name| name.into_owned()))
            .filter(|name| name.ends_with(".hex"))
            .collect();
        names.sort();
        let mut data = Vec::new();
        for name in names {
            let Ok(file) = archive.by_name(&name) else {
                continue;
            };
            let mut limited = file.take(MAX_HEX_BYTES.saturating_sub(data.len() as u64));
            if limited.read_to_end(&mut data).is_err() {
                return None;
            }
            if data.last().is_some_and(|&b| b != b'\n') {
                data.push(b'\n');
            }
        }
        Some(Self::from_text(data, overrides))
    }

    fn from_text(data: Vec<u8>, overrides: Vec<SizeOverride>) -> Self {
        let mut index = Vec::new();
        let mut start = 0usize;
        while start < data.len() {
            let end = data[start..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(data.len(), |p| start + p);
            let line = &data[start..end];
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if let Some(colon) = line.iter().position(|&b| b == b':')
                && let Some(cp) = std::str::from_utf8(&line[..colon])
                    .ok()
                    .and_then(|s| u32::from_str_radix(s, 16).ok())
                && line.len() - colon - 1 <= 128
            {
                index.push((
                    cp,
                    (start + colon + 1) as u32,
                    (line.len() - colon - 1) as u16,
                ));
            }
            start = end + 1;
        }
        // The sort is stable, so the first file's line stays first.
        index.sort_by_key(|(cp, _, _)| *cp);
        index.dedup_by_key(|(cp, _, _)| *cp);
        Self {
            data,
            index,
            overrides,
        }
    }

    fn glyph(&self, c: char) -> Option<GlyphInfo> {
        let cp = c as u32;
        let at = self
            .index
            .binary_search_by_key(&cp, |(cp, _, _)| *cp)
            .ok()?;
        let (_, start, len) = self.index[at];
        let digits = &self.data[start as usize..start as usize + len as usize];
        let (width, pixels) = decode_hex_glyph(digits)?;
        let mut left = width;
        let mut right = 0;
        for row in 0..HEX_ROWS {
            for col in 0..width {
                if pixels[row * width + col] {
                    left = left.min(col);
                    right = right.max(col);
                }
            }
        }
        if left > right {
            left = 0;
            right = width - 1;
        }
        if let Some(o) = self
            .overrides
            .iter()
            .find(|o| (o.from..=o.to).contains(&cp))
        {
            left = (o.left as usize).min(width - 1);
            right = (o.right as usize).clamp(left, width - 1);
        }
        let columns = right - left + 1;
        let mut alpha = vec![0u8; columns * HEX_ROWS];
        for row in 0..HEX_ROWS {
            for col in 0..columns {
                if pixels[row * width + left + col] {
                    alpha[row * columns + col] = 255;
                }
            }
        }
        Some(GlyphInfo {
            advance: (columns as f32 * HEX_SCALE).floor() + 1.0,
            ink: Some(Ink {
                width: columns as f32 * HEX_SCALE,
                height: HEX_ROWS as f32 * HEX_SCALE,
                top: 0.0,
                bitmap: Bitmap {
                    w: columns as u32,
                    h: HEX_ROWS as u32,
                    alpha,
                },
            }),
        })
    }
}

enum Layer {
    Map(HashMap<char, Source>),
    Hex(Hex),
}

pub struct McFont {
    sheets: Vec<Sheet>,
    layers: Vec<Layer>,
    same_width: HashMap<i32, Vec<char>>,
    chars: Vec<char>,
}

impl std::fmt::Debug for McFont {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McFont")
            .field("layers", &self.layers.len())
            .field("chars", &self.chars.len())
            .finish()
    }
}

impl McFont {
    /// Loads `minecraft:default` from the game files. `None` when no provider
    /// could be read at all, so the caller keeps its stand-in font.
    pub fn load(read: &mut ReadFn<'_>) -> Option<Self> {
        Self::load_font("minecraft:default", read, FilterOptions::default())
    }

    pub fn load_font(id: &str, read: &mut ReadFn<'_>, options: FilterOptions) -> Option<Self> {
        let mut entries = Vec::new();
        flatten(id, read, options, 0, &mut entries);
        Self::from_entries(&entries, read)
    }

    pub fn from_entries(entries: &[Entry], read: &mut ReadFn<'_>) -> Option<Self> {
        let mut sheets: Vec<Sheet> = Vec::new();
        let mut layers: Vec<Layer> = Vec::new();
        let mut loaded = false;
        for entry in entries {
            match &entry.provider {
                Provider::Space { advances } => {
                    let map = map_layer(&mut layers);
                    for (c, a) in advances {
                        map.entry(*c).or_insert(Source::Space(*a));
                    }
                    loaded = true;
                }
                Provider::Bitmap {
                    file,
                    height,
                    ascent,
                    chars,
                } => {
                    let Some(image) = read(&texture_path(file))
                        .and_then(|bytes| mako_assets::decode_png(&bytes).ok())
                    else {
                        log::warn!("font bitmap {file} cannot be read");
                        continue;
                    };
                    let alpha: Vec<u8> =
                        image.rgba.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
                    let sheet = sheets.len() as u32;
                    let (w, h) = (image.width, image.height);
                    let cols = chars.first().map_or(0, Vec::len) as u32;
                    let rows = chars.len() as u32;
                    if cols == 0 || w % cols != 0 || h % rows != 0 {
                        log::warn!("font bitmap {file} does not fit its chars grid");
                        continue;
                    }
                    let (cw, ch) = (w / cols, h / rows);
                    let scale = height / ch as f32;
                    let map = map_layer(&mut layers);
                    for (r, row) in chars.iter().enumerate() {
                        for (cidx, &c) in row.iter().enumerate().take(cols as usize) {
                            if c == '\0' {
                                continue;
                            }
                            let (x, y) = (cidx as u32 * cw, r as u32 * ch);
                            map.entry(c).or_insert(Source::Cell(Cell {
                                sheet,
                                x,
                                y,
                                width: measure_width(&alpha, w, x, y, cw, ch),
                                cell_h: ch,
                                scale,
                                ascent: *ascent,
                            }));
                        }
                    }
                    sheets.push(Sheet { w, alpha });
                    loaded = true;
                }
                Provider::Unihex {
                    hex_file,
                    overrides,
                } => {
                    let Some(bytes) = read(&file_path(hex_file)) else {
                        log::warn!("unihex file {hex_file} is not available");
                        continue;
                    };
                    match Hex::from_zip(&bytes, overrides.clone()) {
                        Some(hex) => {
                            layers.push(Layer::Hex(hex));
                            loaded = true;
                        }
                        None => log::warn!("unihex file {hex_file} cannot be read"),
                    }
                }
                Provider::Reference { .. } => {}
                Provider::Unsupported(kind) => {
                    log::info!("font provider type {kind} is not drawn");
                }
            }
        }
        if !loaded {
            return None;
        }
        let mut font = Self {
            sheets,
            layers,
            same_width: HashMap::new(),
            chars: Vec::new(),
        };
        font.index_chars();
        Some(font)
    }

    fn index_chars(&mut self) {
        let mut chars = Vec::new();
        let mut buckets: HashMap<i32, Vec<char>> = HashMap::new();
        for layer in &self.layers {
            let Layer::Map(map) = layer else { continue };
            for (&c, source) in map {
                chars.push(c);
                if let Source::Cell(cell) = source
                    && cell.width > 0
                {
                    let advance = bitmap_advance(cell.width, cell.scale) as i32;
                    buckets.entry(advance).or_default().push(c);
                }
            }
        }
        chars.sort_unstable();
        chars.dedup();
        for list in buckets.values_mut() {
            list.sort_unstable();
            list.dedup();
        }
        self.chars = chars;
        self.same_width = buckets;
    }

    /// Characters the bitmap and space providers define, sorted.
    pub fn chars(&self) -> &[char] {
        &self.chars
    }

    /// Characters whose advance is `advance` pixels, for obfuscated text.
    pub fn same_width(&self, advance: f32) -> &[char] {
        self.same_width
            .get(&(advance as i32))
            .map_or(&[], Vec::as_slice)
    }

    /// The first provider that has `c`, in provider order.
    pub fn glyph(&self, c: char) -> Option<GlyphInfo> {
        for layer in &self.layers {
            match layer {
                Layer::Map(map) => {
                    if let Some(source) = map.get(&c) {
                        return Some(self.resolve(*source));
                    }
                }
                Layer::Hex(hex) => {
                    if let Some(glyph) = hex.glyph(c) {
                        return Some(glyph);
                    }
                }
            }
        }
        None
    }

    fn resolve(&self, source: Source) -> GlyphInfo {
        match source {
            Source::Space(advance) => GlyphInfo { advance, ink: None },
            Source::Cell(cell) => {
                let advance = bitmap_advance(cell.width, cell.scale);
                if cell.width == 0 {
                    return GlyphInfo { advance, ink: None };
                }
                let sheet = &self.sheets[cell.sheet as usize];
                let mut alpha = Vec::with_capacity((cell.width * cell.cell_h) as usize);
                for row in 0..cell.cell_h {
                    let at = ((cell.y + row) * sheet.w + cell.x) as usize;
                    alpha.extend_from_slice(&sheet.alpha[at..at + cell.width as usize]);
                }
                GlyphInfo {
                    advance,
                    ink: Some(Ink {
                        width: cell.width as f32 * cell.scale,
                        height: cell.cell_h as f32 * cell.scale,
                        top: BASELINE - cell.ascent,
                        bitmap: Bitmap {
                            w: cell.width,
                            h: cell.cell_h,
                            alpha,
                        },
                    }),
                }
            }
        }
    }

    /// The box drawn for a character no provider has.
    pub fn missing() -> GlyphInfo {
        let mut alpha = vec![0u8; MISSING_W * MISSING_H];
        for y in 0..MISSING_H {
            for x in 0..MISSING_W {
                if y == 0 || y == MISSING_H - 1 || x == 0 || x == MISSING_W - 1 {
                    alpha[y * MISSING_W + x] = 255;
                }
            }
        }
        GlyphInfo {
            advance: MISSING_W as f32 + 1.0,
            ink: Some(Ink {
                width: MISSING_W as f32,
                height: MISSING_H as f32,
                top: 0.0,
                bitmap: Bitmap {
                    w: MISSING_W as u32,
                    h: MISSING_H as u32,
                    alpha,
                },
            }),
        }
    }
}

fn map_layer(layers: &mut Vec<Layer>) -> &mut HashMap<char, Source> {
    if !matches!(layers.last(), Some(Layer::Map(_))) {
        layers.push(Layer::Map(HashMap::new()));
    }
    match layers.last_mut() {
        Some(Layer::Map(map)) => map,
        _ => unreachable!("a map layer was just pushed"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use mako_assets::{Image, encode_png};
    use std::io::Write;

    /// A PNG made here: `cols` by `rows` cells of 4x4 pixels. Cell `i`
    /// (row-major) has its leftmost `widths[i]` columns filled.
    fn sheet(cols: u32, rows: u32, widths: &[u32]) -> Vec<u8> {
        let (w, h) = (cols * 4, rows * 4);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for (i, &fill) in widths.iter().enumerate() {
            let (cx, cy) = (i as u32 % cols * 4, i as u32 / cols * 4);
            for y in 0..4 {
                for x in 0..fill {
                    let at = (((cy + y) * w + cx + x) * 4) as usize;
                    rgba[at..at + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
        encode_png(&Image {
            width: w,
            height: h,
            rgba,
        })
        .unwrap()
    }

    fn files(list: &[(&str, Vec<u8>)]) -> impl FnMut(&str) -> Option<Vec<u8>> + use<> {
        let map: HashMap<String, Vec<u8>> = list
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        move |path| map.get(path).cloned()
    }

    const DEFAULT: &str = r#"{"providers":[
        {"type":"reference","id":"test:include/space"},
        {"type":"reference","id":"test:include/main","filter":{"uniform":false}},
        {"type":"reference","id":"test:include/forced","filter":{"uniform":true}},
        {"type":"reference","id":"test:include/hex"}
    ]}"#;
    const SPACE: &str = r#"{"providers":[{"type":"space","advances":{" ":4,"|":0}}]}"#;
    const MAIN: &str = r#"{"providers":[
        {"type":"bitmap","file":"test:font/a.png","ascent":3,"height":4,"chars":["ab","c\u0000"]},
        {"type":"bitmap","file":"test:font/b.png","ascent":2,"height":8,"chars":["bd"]}
    ]}"#;
    const FORCED: &str = r#"{"providers":[{"type":"space","advances":{"z":99}}]}"#;
    const HEXJSON: &str = r#"{"providers":[
        {"type":"unihex","hex_file":"test:font/u.zip","size_overrides":[{"from":"x","to":"x","left":2,"right":5}]}
    ]}"#;

    fn hex_zip(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
            zip.start_file("a.hex", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(text.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        out
    }

    fn game_files(extra_forced: bool) -> Vec<(&'static str, Vec<u8>)> {
        let hex = "0041:00000000000000000000000000000000\n\
                   0078:FFFF0000FFFF0000FFFF0000FFFF0000FFFF0000FFFF0000FFFF0000FFFF0000\n\
                   0079:0010001000100010001000100010001000100010001000100010001000100010\n";
        let mut list = vec![
            ("assets/test/font/default.json", DEFAULT.as_bytes().to_vec()),
            (
                "assets/test/font/include/space.json",
                SPACE.as_bytes().to_vec(),
            ),
            (
                "assets/test/font/include/main.json",
                MAIN.as_bytes().to_vec(),
            ),
            (
                "assets/test/font/include/hex.json",
                HEXJSON.as_bytes().to_vec(),
            ),
            (
                "assets/test/textures/font/a.png",
                sheet(2, 2, &[2, 4, 0, 0]),
            ),
            ("assets/test/textures/font/b.png", sheet(2, 1, &[1, 3])),
            ("assets/test/font/u.zip", hex_zip(hex)),
        ];
        if extra_forced {
            list.push((
                "assets/test/font/include/forced.json",
                FORCED.as_bytes().to_vec(),
            ));
        }
        list
    }

    fn fixture() -> McFont {
        let mut read = files(&game_files(true));
        McFont::load_font("test:default", &mut read, FilterOptions::default()).unwrap()
    }

    #[test]
    fn parses_every_provider_type() {
        let entries = parse_font(
            br#"{"providers":[
            {"type":"bitmap","file":"a:b.png","ascent":7,"chars":["ab"]},
            {"type":"space","advances":{" ":4}},
            {"type":"reference","id":"a:c","filter":{"uniform":false}},
            {"type":"unihex","hex_file":"a:u.zip"},
            {"type":"ttf","file":"a:x.ttf"},
            {"type":"bitmap"}
        ]}"#,
        );
        assert_eq!(entries.len(), 5, "the malformed bitmap is skipped");
        assert_eq!(
            entries[0].provider,
            Provider::Bitmap {
                file: "a:b.png".into(),
                height: 8.0,
                ascent: 7.0,
                chars: vec![vec!['a', 'b']]
            }
        );
        assert_eq!(
            entries[1].provider,
            Provider::Space {
                advances: vec![(' ', 4.0)]
            }
        );
        assert_eq!(entries[2].filter.uniform, Some(false));
        assert!(matches!(entries[4].provider, Provider::Unsupported(_)));
        assert!(parse_font(b"not json").is_empty());
    }

    #[test]
    fn paths_follow_the_pack_layout() {
        assert_eq!(
            font_path("minecraft:include/space"),
            "assets/minecraft/font/include/space.json"
        );
        assert_eq!(
            texture_path("minecraft:font/ascii.png"),
            "assets/minecraft/textures/font/ascii.png"
        );
        assert_eq!(
            file_path("minecraft:font/unifont.zip"),
            "assets/minecraft/font/unifont.zip"
        );
        assert_eq!(font_path("default"), "assets/minecraft/font/default.json");
    }

    #[test]
    fn width_is_the_rightmost_opaque_column() {
        let font = fixture();
        let a = font.glyph('a').unwrap();
        // 2 opaque columns at scale 1 (height 4 over 4 rows) plus one spacing pixel.
        assert_eq!(a.advance, 3.0);
        let ink = a.ink.unwrap();
        assert_eq!((ink.bitmap.w, ink.bitmap.h), (2, 4));
        assert_eq!(ink.top, BASELINE - 3.0);
        let c = font.glyph('c').unwrap();
        assert_eq!(c.advance, 1.0, "an empty cell is one pixel wide");
        assert!(c.ink.is_none());
    }

    #[test]
    fn bitmap_height_scales_the_glyph() {
        let font = fixture();
        // b.png has 4 px cells drawn 8 tall: scale 2, and 'd' is 3 opaque columns.
        let d = font.glyph('d').unwrap();
        assert_eq!(d.advance, 7.0);
        let ink = d.ink.unwrap();
        assert_eq!((ink.width, ink.height), (6.0, 8.0));
        assert_eq!(ink.top, BASELINE - 2.0);
    }

    #[test]
    fn first_provider_wins_and_space_comes_first() {
        let font = fixture();
        // 'b' is in a.png (4 wide) before b.png (1 wide).
        assert_eq!(font.glyph('b').unwrap().advance, 5.0);
        assert_eq!(font.glyph(' ').unwrap().advance, 4.0);
        assert_eq!(font.glyph('|').unwrap().advance, 0.0);
    }

    #[test]
    fn filters_pick_the_normal_font() {
        let font = fixture();
        assert!(
            font.glyph('z').is_none(),
            "uniform-only provider is skipped"
        );
        let mut read = files(&game_files(true));
        let forced = McFont::load_font(
            "test:default",
            &mut read,
            FilterOptions {
                uniform: true,
                jp: false,
            },
        )
        .unwrap();
        assert_eq!(forced.glyph('z').unwrap().advance, 99.0);
        assert!(
            forced.glyph('a').is_none(),
            "the main provider needs uniform=false"
        );
    }

    #[test]
    fn unihex_is_the_last_fallback_with_overrides() {
        let font = fixture();
        // 'y' is one column in a 16 wide glyph, drawn at half size.
        let y = font.glyph('y').unwrap();
        let ink = y.ink.unwrap();
        assert_eq!(ink.bitmap.w, 1);
        assert_eq!((ink.width, ink.height), (0.5, 8.0));
        assert_eq!(y.advance, 1.0);
        // 'x' has size overrides: columns 2..=5 are kept.
        let x = font.glyph('x').unwrap();
        assert_eq!(x.ink.unwrap().bitmap.w, 4);
        assert_eq!(x.advance, 3.0);
        // An empty hex glyph keeps its whole width.
        assert!(font.glyph('A').unwrap().advance > 1.0);
        assert_eq!(font.glyph('a').unwrap().advance, 3.0);
        assert!(font.glyph('\u{4e2d}').is_none());
    }

    #[test]
    fn missing_hex_file_leaves_the_bitmaps() {
        let mut list = game_files(false);
        list.retain(|(path, _)| !path.ends_with("u.zip"));
        let mut read = files(&list);
        let font = McFont::load_font("test:default", &mut read, FilterOptions::default()).unwrap();
        assert!(font.glyph('y').is_none());
        assert_eq!(font.glyph('a').unwrap().advance, 3.0);
    }

    #[test]
    fn hex_rows_decode_in_bit_order() {
        let (w, pixels) = decode_hex_glyph(b"80000000000000000000000000000001").unwrap();
        assert_eq!(w, 8);
        assert!(pixels[0]);
        assert!(!pixels[1]);
        assert!(pixels[15 * 8 + 7]);
        assert!(decode_hex_glyph(b"12").is_none());
        assert!(decode_hex_glyph(&[b'g'; 32]).is_none());
    }

    #[test]
    fn same_width_lists_support_obfuscation() {
        let font = fixture();
        assert_eq!(font.same_width(5.0), &['b']);
        assert_eq!(font.same_width(3.0), &['a']);
        assert!(font.same_width(40.0).is_empty());
        assert!(font.chars().contains(&'d'));
    }

    #[test]
    fn missing_glyph_is_a_box() {
        let glyph = McFont::missing();
        assert_eq!(glyph.advance, 6.0);
        let ink = glyph.ink.unwrap();
        assert_eq!(ink.bitmap.alpha[0], 255);
        assert_eq!(ink.bitmap.alpha[MISSING_W + 1], 0);
    }

    #[test]
    fn nothing_readable_gives_no_font() {
        let mut read = |_: &str| -> Option<Vec<u8>> { None };
        assert!(McFont::load(&mut read).is_none());
    }

    #[test]
    fn a_packs_font_file_adds_to_the_games() {
        let game = br#"{"providers":[{"type":"space","advances":{"a":4,"b":4}}]}"#.to_vec();
        let pack = br#"{"providers":[{"type":"space","advances":{"b":9}}]}"#.to_vec();
        let merged = merge_layers(&[game.clone(), b"{".to_vec(), pack]).unwrap();
        let advances: Vec<_> = parse_font(&merged)
            .into_iter()
            .map(|entry| entry.provider)
            .collect();
        assert_eq!(
            advances,
            [
                Provider::Space {
                    advances: vec![('b', 9.0)]
                },
                Provider::Space {
                    advances: vec![('a', 4.0), ('b', 4.0)]
                },
            ]
        );
        assert_eq!(merge_layers(std::slice::from_ref(&game)), Some(game));
        assert_eq!(merge_layers(&[]), None);
    }
}
