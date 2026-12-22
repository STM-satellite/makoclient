use std::collections::HashMap;

use crate::{BlockAtlas, Error, Image, Result, VersionJar, decode_png};

pub const TILE_SHEET_WIDTH: u32 = 2048;
pub const TILE_SHEET_HEIGHT: u32 = TILE_BANNER_BAND_END + TILE_GLYPH_ROWS * crate::GLYPH_CELL;
pub const TILE_PACK_HEIGHT: u32 = 512;
pub const TILE_BANNER_CELL: u32 = 64;
const TILE_BANNER_COLUMNS: u32 = TILE_SHEET_WIDTH / TILE_BANNER_CELL;
const TILE_BANNER_BAND_END: u32 = 1024;
/// The last strip of the sheet, below the banner band, holds sign glyphs from the unicode pages.
const TILE_GLYPH_ROWS: u32 = 4;
const TILE_GLYPH_COLUMNS: u32 = TILE_SHEET_WIDTH / crate::GLYPH_CELL;
const TILE_GLYPH_TOP: u32 = TILE_BANNER_BAND_END;
pub const TILE_GLYPH_SLOTS: usize = (TILE_GLYPH_COLUMNS * TILE_GLYPH_ROWS) as usize;
pub const TILE_BANNER_SLOTS: usize =
    (TILE_BANNER_COLUMNS * ((TILE_BANNER_BAND_END - TILE_PACK_HEIGHT) / TILE_BANNER_CELL)) as usize;
const GUTTER: u32 = 1;
const FONT_CELL: u32 = 8;
const TEXTURES: &str = "assets/minecraft/textures/";

pub const BANNER_PATTERNS: [&str; 39] = [
    "base",
    "border",
    "bricks",
    "circle",
    "creeper",
    "cross",
    "curly_border",
    "diagonal_left",
    "diagonal_right",
    "diagonal_up_left",
    "diagonal_up_right",
    "flower",
    "gradient",
    "gradient_up",
    "half_horizontal",
    "half_horizontal_bottom",
    "half_vertical",
    "half_vertical_right",
    "mojang",
    "rhombus",
    "skull",
    "small_stripes",
    "square_bottom_left",
    "square_bottom_right",
    "square_top_left",
    "square_top_right",
    "straight_cross",
    "stripe_bottom",
    "stripe_center",
    "stripe_downleft",
    "stripe_downright",
    "stripe_left",
    "stripe_middle",
    "stripe_right",
    "stripe_top",
    "triangles_bottom",
    "triangles_top",
    "triangle_bottom",
    "triangle_top",
];

const SINGLE: [(&str, &str); 16] = [
    ("chest/normal", "entity/chest/normal.png"),
    ("chest/trapped", "entity/chest/trapped.png"),
    ("chest/ender", "entity/chest/ender.png"),
    ("chest/normal_double", "entity/chest/normal_double.png"),
    ("chest/trapped_double", "entity/chest/trapped_double.png"),
    ("sign", "entity/sign.png"),
    ("banner_base", "entity/banner_base.png"),
    ("skull/skeleton", "entity/skeleton/skeleton.png"),
    ("skull/wither", "entity/skeleton/wither_skeleton.png"),
    ("skull/zombie", "entity/zombie/zombie.png"),
    ("skull/human", "entity/steve.png"),
    ("skull/creeper", "entity/creeper/creeper.png"),
    ("book", "entity/enchanting_table_book.png"),
    ("beam", "entity/beacon_beam.png"),
    ("end_sky", "environment/end_sky.png"),
    ("font", "font/ascii.png"),
];

const BLOCK_TILES: [&str; 3] = [
    "enchanting_table_top",
    "enchanting_table_side",
    "enchanting_table_bottom",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct TileSheet {
    pub image: Image,
    pub rects: HashMap<String, SheetRect>,
    pub font_widths: [u8; 256],
}

impl TileSheet {
    pub fn rect(&self, name: &str) -> Option<SheetRect> {
        self.rects.get(name).copied()
    }
}

pub fn tile_banner_rect(slot: usize) -> Option<SheetRect> {
    if slot >= TILE_BANNER_SLOTS {
        return None;
    }
    let slot = slot as u32;
    Some(SheetRect {
        x: slot % TILE_BANNER_COLUMNS * TILE_BANNER_CELL,
        y: TILE_PACK_HEIGHT + slot / TILE_BANNER_COLUMNS * TILE_BANNER_CELL,
        width: TILE_BANNER_CELL,
        height: TILE_BANNER_CELL,
    })
}

/// Where glyph `slot` of the sign glyph strip sits in the sheet.
pub fn tile_glyph_rect(slot: usize) -> Option<SheetRect> {
    if slot >= TILE_GLYPH_SLOTS {
        return None;
    }
    let slot = slot as u32;
    Some(SheetRect {
        x: slot % TILE_GLYPH_COLUMNS * crate::GLYPH_CELL,
        y: TILE_GLYPH_TOP + slot / TILE_GLYPH_COLUMNS * crate::GLYPH_CELL,
        width: crate::GLYPH_CELL,
        height: crate::GLYPH_CELL,
    })
}

/// Glyph widths of a lone `font/ascii.png`, the same ones the GUI font measures.
pub fn font_widths(font: &Image) -> [u8; 256] {
    if font.width < FONT_CELL * 16 || font.height < FONT_CELL * 16 {
        return [FONT_CELL as u8; 256];
    }
    crate::glyph_widths(|px, py| {
        font.rgba
            .get(((py * font.width + px) * 4 + 3) as usize)
            .copied()
            .unwrap_or(0)
    })
}

pub fn pack_sheet(mut entries: Vec<(String, Image)>) -> Option<TileSheet> {
    entries.sort_by(|a, b| b.1.height.cmp(&a.1.height).then_with(|| a.0.cmp(&b.0)));
    let mut rgba = vec![0u8; (TILE_SHEET_WIDTH * TILE_SHEET_HEIGHT * 4) as usize];
    let mut rects = HashMap::new();
    let (mut x, mut y, mut row) = (0u32, 0u32, 0u32);
    let mut font_widths_found = [8u8; 256];
    for (name, image) in &entries {
        if image.width == 0
            || image.height == 0
            || image.rgba.len() != (image.width * image.height * 4) as usize
        {
            return None;
        }
        if x + image.width > TILE_SHEET_WIDTH {
            x = 0;
            y += row + GUTTER;
            row = 0;
        }
        if y + image.height > TILE_PACK_HEIGHT || image.width > TILE_SHEET_WIDTH {
            return None;
        }
        for line in 0..image.height {
            let src = (line * image.width * 4) as usize;
            let dst = (((y + line) * TILE_SHEET_WIDTH + x) * 4) as usize;
            let len = (image.width * 4) as usize;
            rgba[dst..dst + len].copy_from_slice(&image.rgba[src..src + len]);
        }
        rects.insert(
            name.clone(),
            SheetRect {
                x,
                y,
                width: image.width,
                height: image.height,
            },
        );
        if name == "font" {
            font_widths_found = font_widths(image);
        }
        x += image.width + GUTTER;
        row = row.max(image.height);
    }
    Some(TileSheet {
        image: Image {
            width: TILE_SHEET_WIDTH,
            height: TILE_SHEET_HEIGHT,
            rgba,
        },
        rects,
        font_widths: font_widths_found,
    })
}

fn crop(atlas: &BlockAtlas, name: &str) -> Option<Image> {
    let rect = atlas.tiles.get(name)?;
    let width = atlas.image.width as f32;
    let height = atlas.image.height as f32;
    let x = (rect.u0 * width).round() as u32;
    let y = (rect.v0 * height).round() as u32;
    let w = ((rect.u1 - rect.u0) * width).round() as u32;
    let h = ((rect.v1 - rect.v0) * height).round() as u32;
    if w == 0 || h == 0 || x + w > atlas.image.width || y + h > atlas.image.height {
        return None;
    }
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for line in 0..h {
        let start = (((y + line) * atlas.image.width + x) * 4) as usize;
        rgba.extend_from_slice(atlas.image.rgba.get(start..start + (w * 4) as usize)?);
    }
    Some(Image {
        width: w,
        height: h,
        rgba,
    })
}

impl VersionJar {
    pub fn tile_sheet(&mut self, atlas: Option<&BlockAtlas>) -> Result<TileSheet> {
        let mut entries: Vec<(String, Image)> = Vec::new();
        let mut paths: Vec<(String, String)> = SINGLE
            .iter()
            .map(|(name, path)| ((*name).to_string(), format!("{TEXTURES}{path}")))
            .collect();
        for pattern in BANNER_PATTERNS {
            paths.push((
                format!("banner/{pattern}"),
                format!("{TEXTURES}entity/banner/{pattern}.png"),
            ));
        }
        for (name, path) in paths {
            match self.read(&path).and_then(|bytes| decode_png(&bytes)) {
                Ok(image) => entries.push((name, image)),
                Err(error) => log::warn!("cannot load tile entity texture {path}: {error}"),
            }
        }
        if let Some(atlas) = atlas {
            for name in BLOCK_TILES {
                match crop(atlas, name) {
                    Some(image) => entries.push((format!("block/{name}"), image)),
                    None => log::warn!("block atlas has no {name} tile"),
                }
            }
        }
        if entries.is_empty() {
            return Err(Error::MissingFile(format!("{TEXTURES}entity/chest")));
        }
        pack_sheet(entries).ok_or_else(|| {
            Error::UnsupportedImage("tile entity textures do not fit the sheet".to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, value: u8) -> Image {
        Image {
            width,
            height,
            rgba: vec![value; (width * height * 4) as usize],
        }
    }

    #[test]
    fn images_are_packed_without_overlap() {
        let sheet = pack_sheet(vec![
            ("a".into(), solid(64, 64, 10)),
            ("b".into(), solid(128, 64, 20)),
            ("c".into(), solid(64, 32, 30)),
        ])
        .unwrap();
        let a = sheet.rect("a").unwrap();
        let b = sheet.rect("b").unwrap();
        let c = sheet.rect("c").unwrap();
        let overlap = |p: SheetRect, q: SheetRect| {
            p.x < q.x + q.width
                && q.x < p.x + p.width
                && p.y < q.y + q.height
                && q.y < p.y + p.height
        };
        assert!(!overlap(a, b) && !overlap(a, c) && !overlap(b, c));
        let at = |r: SheetRect| ((r.y * TILE_SHEET_WIDTH + r.x) * 4) as usize;
        assert_eq!(sheet.image.rgba[at(a)], 10);
        assert_eq!(sheet.image.rgba[at(b)], 20);
        assert_eq!(sheet.image.rgba[at(c)], 30);
    }

    #[test]
    fn rows_wrap_and_oversize_fails() {
        let many: Vec<_> = (0..40)
            .map(|i| (format!("t{i}"), solid(64, 64, 1)))
            .collect();
        let sheet = pack_sheet(many).unwrap();
        assert!(
            sheet
                .rects
                .values()
                .all(|r| r.x + r.width <= TILE_SHEET_WIDTH)
        );
        assert!(sheet.rects.values().any(|r| r.y > 0));
        assert!(pack_sheet(vec![("big".into(), solid(4000, 8, 1))]).is_none());
        assert!(
            pack_sheet(vec![(
                "bad".into(),
                Image {
                    width: 4,
                    height: 4,
                    rgba: vec![0; 3]
                }
            )])
            .is_none()
        );
    }

    #[test]
    fn banner_slots_fill_the_band_below_the_packed_textures() {
        assert_eq!(TILE_BANNER_SLOTS, 256);
        let first = tile_banner_rect(0).unwrap();
        assert_eq!((first.x, first.y), (0, TILE_PACK_HEIGHT));
        let last = tile_banner_rect(TILE_BANNER_SLOTS - 1).unwrap();
        assert_eq!(last.x + last.width, TILE_SHEET_WIDTH);
        assert_eq!(last.y + last.height, TILE_BANNER_BAND_END);
        assert!(tile_banner_rect(TILE_BANNER_SLOTS).is_none());
        let tall: Vec<_> = (0..20)
            .map(|i| (format!("t{i}"), solid(TILE_SHEET_WIDTH, 64, 1)))
            .collect();
        let packed = pack_sheet(tall[..7].to_vec()).unwrap();
        assert!(
            packed
                .rects
                .values()
                .all(|r| r.y + r.height <= TILE_PACK_HEIGHT)
        );
        assert!(pack_sheet(tall).is_none());
    }

    #[test]
    fn glyph_slots_fill_the_strip_below_the_banners() {
        let first = tile_glyph_rect(0).unwrap();
        assert_eq!(
            (first.x, first.y, first.width),
            (0, TILE_BANNER_BAND_END, 16)
        );
        let last = tile_glyph_rect(TILE_GLYPH_SLOTS - 1).unwrap();
        assert_eq!(last.x + last.width, TILE_SHEET_WIDTH);
        assert_eq!(last.y + last.height, TILE_SHEET_HEIGHT);
        assert!(tile_glyph_rect(TILE_GLYPH_SLOTS).is_none());
    }

    #[test]
    fn font_widths_follow_the_glyph_pixels() {
        let mut font = solid(128, 128, 0);
        let set = |font: &mut Image, code: u32, x: u32| {
            let (cx, cy) = (code % 16, code / 16);
            let px = cx * 8 + x;
            let py = cy * 8 + 3;
            font.rgba[((py * 128 + px) * 4 + 3) as usize] = 255;
        };
        set(&mut font, u32::from(b'i'), 1);
        set(&mut font, u32::from(b'W'), 6);
        let widths = font_widths(&font);
        assert_eq!(widths[b'i' as usize], 2);
        assert_eq!(widths[b'W' as usize], 7);
        assert_eq!(widths[b' ' as usize], 3);
        // The extended half of the sheet is measured too.
        set(&mut font, 0xc9, 4);
        assert_eq!(font_widths(&font)[0xc9], 5);
        assert_eq!(font_widths(&solid(8, 8, 0))[b'a' as usize], 8);
    }

    #[test]
    fn block_tiles_are_cropped_from_the_atlas() {
        let mut image = solid(32, 32, 0);
        for y in 16..32 {
            for x in 0..16 {
                image.rgba[((y * 32 + x) * 4) as usize] = 99;
            }
        }
        let mut tiles = HashMap::new();
        tiles.insert(
            "enchanting_table_top".to_string(),
            crate::UvRect {
                u0: 0.0,
                v0: 0.5,
                u1: 0.5,
                v1: 1.0,
            },
        );
        let atlas = BlockAtlas {
            image,
            tiles,
            normals: None,
            specular: None,
        };
        let tile = crop(&atlas, "enchanting_table_top").unwrap();
        assert_eq!((tile.width, tile.height, tile.rgba[0]), (16, 16, 99));
        assert!(crop(&atlas, "missing").is_none());
    }
}
