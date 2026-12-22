use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::{BlockAtlas, Error, Image, Result, UvRect};

pub const MAX_ATLAS_SIZE: u32 = 8192;

/// The normal map colour of a flat surface, where a tile has no `_n` texture.
pub const FLAT_NORMAL: [u8; 4] = [128, 128, 255, 255];
/// The specular map value where a tile has no `_s` texture.
pub const NO_SPECULAR: [u8; 4] = [0, 0, 0, 0];

const NORMAL_SUFFIX: &str = "_n";
const SPECULAR_SUFFIX: &str = "_s";

/// Packs the tiles into one square image. `<base>_n` and `<base>_s` textures get no tile of their
/// own if `<base>` is in the list too: they go to the companion images, at the place of the base.
pub fn pack_atlas(tiles: Vec<(String, Image)>) -> Result<BlockAtlas> {
    pack_borrowed(&tiles)
}

/// `pack_atlas` for tiles that the caller keeps.
pub(crate) fn pack_borrowed(tiles: &[(String, Image)]) -> Result<BlockAtlas> {
    pack_with_limit(tiles, MAX_ATLAS_SIZE)
}

/// Whether `name` is the `_n` or `_s` texture of one of the textures that `has` knows. The opaque
/// leaves made here count as known if their leaves are.
pub(crate) fn is_companion(name: &str, has: impl Fn(&str) -> bool) -> bool {
    let Some(base) = name
        .strip_suffix(NORMAL_SUFFIX)
        .or_else(|| name.strip_suffix(SPECULAR_SUFFIX))
    else {
        return false;
    };
    has(base)
        || base
            .strip_suffix("_opaque")
            .is_some_and(|leaves| is_leaves(leaves) && has(leaves))
}

/// Whether the tile gets an opaque variant for fast graphics.
fn is_leaves(name: &str) -> bool {
    (name.starts_with("leaves_") || name.ends_with("_leaves")) && !name.ends_with("_opaque")
}

/// One place in the atlas. The image can be an animation strip, whose first frame is used.
struct Tile<'a> {
    name: Cow<'a, str>,
    image: Cow<'a, Image>,
    /// The leaves that an opaque tile was made from.
    leaves: Option<&'a str>,
}

/// Where the tiles are in the atlas.
#[derive(Clone, Copy)]
struct Grid {
    side: u32,
    cols: u32,
    tile_size: u32,
}

impl Grid {
    fn origin(self, index: usize) -> (u32, u32) {
        let index = index as u32;
        (
            (index % self.cols) * self.tile_size,
            (index / self.cols) * self.tile_size,
        )
    }
}

fn pack_with_limit(tiles: &[(String, Image)], max_size: u32) -> Result<BlockAtlas> {
    let names: HashSet<&str> = tiles.iter().map(|(name, _)| name.as_str()).collect();
    let mut bases: Vec<(&str, &Image)> = Vec::with_capacity(tiles.len());
    let mut companions: HashMap<&str, &Image> = HashMap::new();
    for (name, image) in tiles {
        let companion = is_companion(name, |base| names.contains(base));
        if !is_usable(name, image) {
            continue;
        }
        if companion {
            companions.insert(name, image);
        } else {
            bases.push((name.as_str(), image));
        }
    }
    bases.sort_by_key(|(name, _)| *name);

    let mut opaque_leaves = Vec::new();
    for &(name, image) in &bases {
        if !is_leaves(name) {
            continue;
        }
        let opaque_name = format!("{name}_opaque");
        if bases
            .binary_search_by(|(n, _)| (*n).cmp(opaque_name.as_str()))
            .is_ok()
        {
            continue;
        }
        let mut image = first_frame(image);
        // The 1.21 jar's leaf textures are black where they are clear. The real client's fast
        // leaves show those pixels as a dark leaf colour, about 0.41 of the texture's mean
        // (pale oak and oak frames of the oracle), not as black holes. 1.8.9 (`leaves_*`) keeps
        // its colour data as it is.
        let fill = name.ends_with("_leaves").then(|| clear_fill(&image));
        for pixel in image.rgba.as_chunks_mut::<4>().0 {
            if let (0, Some(fill)) = (pixel[3], fill) {
                pixel[..3].copy_from_slice(&fill);
            }
            pixel[3] = 255;
        }
        opaque_leaves.push(Tile {
            name: Cow::Owned(opaque_name),
            image: Cow::Owned(image),
            leaves: Some(name),
        });
    }
    let mut tiles: Vec<Tile<'_>> = bases
        .into_iter()
        .map(|(name, image)| Tile {
            name: Cow::Borrowed(name),
            image: Cow::Borrowed(image),
            leaves: None,
        })
        .collect();
    tiles.extend(opaque_leaves);

    let tile_size = tiles
        .iter()
        .map(|tile| tile.image.width)
        .max()
        .ok_or_else(|| Error::UnsupportedImage("no usable block textures".to_string()))?;

    let count = tiles.len() as u64;
    let mut cols = 1u64;
    while cols * cols < count {
        cols += 1;
    }
    let side = (cols * u64::from(tile_size)).next_power_of_two();
    if side > u64::from(max_size) {
        return Err(Error::UnsupportedImage(format!(
            "atlas of {side}x{side} exceeds {max_size}"
        )));
    }
    let grid = Grid {
        side: side as u32,
        cols: cols as u32,
        tile_size,
    };

    let mut rgba = vec![0u8; side as usize * side as usize * 4];
    let mut uvs = HashMap::with_capacity(tiles.len());
    let atlas_size = side as f32;

    for (index, tile) in tiles.iter().enumerate() {
        let (x0, y0) = grid.origin(index);
        blit_scaled(&mut rgba, grid.side, &tile.image, tile_size, x0, y0);
        uvs.insert(
            tile.name.to_string(),
            UvRect {
                u0: (x0 as f32 + 0.5) / atlas_size,
                v0: (y0 as f32 + 0.5) / atlas_size,
                u1: ((x0 + tile_size) as f32 - 0.5) / atlas_size,
                v1: ((y0 + tile_size) as f32 - 0.5) / atlas_size,
            },
        );
    }

    Ok(BlockAtlas {
        image: Image {
            width: grid.side,
            height: grid.side,
            rgba,
        },
        tiles: uvs,
        normals: companion_image(&tiles, &companions, NORMAL_SUFFIX, FLAT_NORMAL, grid),
        specular: companion_image(&tiles, &companions, SPECULAR_SUFFIX, NO_SPECULAR, grid),
    })
}

/// The companion textures with this suffix at the places of their base tiles, on a ground of
/// `default`. `None` if no tile has one.
fn companion_image(
    tiles: &[Tile<'_>],
    companions: &HashMap<&str, &Image>,
    suffix: &str,
    default: [u8; 4],
    grid: Grid,
) -> Option<Arc<Image>> {
    let find = |base: &str| companions.get(format!("{base}{suffix}").as_str()).copied();
    let found: Vec<(usize, &Image)> = tiles
        .iter()
        .enumerate()
        .filter_map(|(index, tile)| {
            let image = find(&tile.name).or_else(|| find(tile.leaves?))?;
            Some((index, image))
        })
        .collect();
    if found.is_empty() {
        return None;
    }
    let mut rgba = default.repeat(grid.side as usize * grid.side as usize);
    for (index, image) in found {
        let (x0, y0) = grid.origin(index);
        blit_scaled(&mut rgba, grid.side, image, grid.tile_size, x0, y0);
    }
    Some(Arc::new(Image {
        width: grid.side,
        height: grid.side,
        rgba,
    }))
}

/// Whether the image can be a tile: a square or a strip of squares, and not too large.
fn is_usable(name: &str, image: &Image) -> bool {
    let (w, h) = (image.width, image.height);
    if w == 0 || h < w || !h.is_multiple_of(w) {
        log::warn!("skipping texture {name}: not square and not an animation strip");
        return false;
    }
    if w > crate::MAX_IMAGE_SIZE {
        log::warn!(
            "skipping texture {name}: larger than {}",
            crate::MAX_IMAGE_SIZE
        );
        return false;
    }
    true
}

/// A copy of the first frame of an animation strip, or of the whole image if it is square.
fn first_frame(image: &Image) -> Image {
    let size = image.width;
    Image {
        width: size,
        height: size,
        rgba: image.rgba[..size as usize * size as usize * 4].to_vec(),
    }
}

/// Copies the first frame of `src` to a tile, scaled to the tile size.
fn blit_scaled(dst: &mut [u8], dst_width: u32, src: &Image, tile_size: u32, x0: u32, y0: u32) {
    if src.width == tile_size && src.height >= tile_size {
        let row_bytes = tile_size as usize * 4;
        let dst_stride = dst_width as usize * 4;
        let x_bytes = x0 as usize * 4;
        for y in 0..tile_size as usize {
            let s = y * row_bytes;
            let d = (y0 as usize + y) * dst_stride + x_bytes;
            dst[d..d + row_bytes].copy_from_slice(&src.rgba[s..s + row_bytes]);
        }
        return;
    }
    let sw = u64::from(src.width);
    let ts = u64::from(tile_size);
    for y in 0..tile_size {
        let sy = (u64::from(y) * sw / ts) as usize;
        for x in 0..tile_size {
            let sx = (u64::from(x) * sw / ts) as usize;
            let s = (sy * src.width as usize + sx) * 4;
            let d = ((y0 + y) as usize * dst_width as usize + (x0 + x) as usize) * 4;
            dst[d..d + 4].copy_from_slice(&src.rgba[s..s + 4]);
        }
    }
}

/// How much of the mean opaque colour fast leaves show in place of the clear pixels (measured
/// against the real 1.21.11 client's fast graphics).
const CLEAR_FILL: f32 = 0.41;

/// The colour that replaces the clear pixels of a leaf texture in its opaque variant.
fn clear_fill(image: &Image) -> [u8; 3] {
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    for pixel in image.rgba.as_chunks::<4>().0 {
        if pixel[3] > 0 {
            for (total, channel) in sum.iter_mut().zip(pixel) {
                *total += u64::from(*channel);
            }
            count += 1;
        }
    }
    if count == 0 {
        return [0; 3];
    }
    sum.map(|total| (total as f32 / count as f32 * CLEAR_FILL).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Image {
        Image {
            width: w,
            height: h,
            rgba: rgba.repeat((w * h) as usize),
        }
    }

    fn pixel(atlas: &BlockAtlas, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * atlas.image.width + x) * 4) as usize;
        [
            atlas.image.rgba[i],
            atlas.image.rgba[i + 1],
            atlas.image.rgba[i + 2],
            atlas.image.rgba[i + 3],
        ]
    }

    #[test]
    fn packs_into_power_of_two_with_inset_uvs() {
        let atlas = pack_atlas(vec![
            ("b".to_string(), solid(16, 16, [2, 0, 0, 255])),
            ("a".to_string(), solid(16, 16, [1, 0, 0, 255])),
            ("c".to_string(), solid(16, 16, [3, 0, 0, 255])),
        ])
        .unwrap();
        assert_eq!(atlas.image.width, 32);
        assert_eq!(atlas.image.height, 32);
        assert_eq!(atlas.tiles.len(), 3);
        let a = atlas.tiles["a"];
        assert_eq!(a.u0, 0.5 / 32.0);
        assert_eq!(a.v0, 0.5 / 32.0);
        assert_eq!(a.u1, 15.5 / 32.0);
        assert_eq!(a.v1, 15.5 / 32.0);
        let c = atlas.tiles["c"];
        assert_eq!(c.u0, 0.5 / 32.0);
        assert_eq!(c.v0, 16.5 / 32.0);
        assert_eq!(pixel(&atlas, 0, 0), [1, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 16, 0), [2, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 0, 16), [3, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 16, 16), [0, 0, 0, 0]);
    }

    #[test]
    fn output_is_deterministic_regardless_of_input_order() {
        let tiles = vec![
            ("x".to_string(), solid(4, 4, [9, 9, 9, 255])),
            ("y".to_string(), solid(4, 4, [8, 8, 8, 255])),
            ("z".to_string(), solid(4, 4, [7, 7, 7, 255])),
        ];
        let mut reversed = tiles.clone();
        reversed.reverse();
        let one = pack_atlas(tiles).unwrap();
        let two = pack_atlas(reversed).unwrap();
        assert_eq!(one.image, two.image);
        for (name, uv) in &one.tiles {
            assert_eq!(*uv, two.tiles[name]);
        }
    }

    #[test]
    fn animation_strip_uses_first_frame() {
        let mut strip = solid(2, 2, [10, 0, 0, 255]);
        strip.rgba.extend(solid(2, 4, [20, 0, 0, 255]).rgba);
        strip.height = 6;
        let atlas = pack_atlas(vec![("water".to_string(), strip)]).unwrap();
        assert_eq!(atlas.image.width, 2);
        assert_eq!(pixel(&atlas, 0, 0), [10, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 1, 1), [10, 0, 0, 255]);
    }

    #[test]
    fn skips_non_square_non_strip_images() {
        let atlas = pack_atlas(vec![
            ("ok".to_string(), solid(4, 4, [1, 1, 1, 255])),
            ("wide".to_string(), solid(8, 4, [1, 1, 1, 255])),
            ("odd".to_string(), solid(4, 6, [1, 1, 1, 255])),
        ])
        .unwrap();
        assert_eq!(atlas.tiles.len(), 1);
        assert!(atlas.tiles.contains_key("ok"));
    }

    #[test]
    fn smaller_tiles_are_scaled_up_nearest() {
        let small = Image {
            width: 2,
            height: 2,
            rgba: vec![
                1, 0, 0, 255, 2, 0, 0, 255, //
                3, 0, 0, 255, 4, 0, 0, 255,
            ],
        };
        let atlas = pack_atlas(vec![
            ("big".to_string(), solid(4, 4, [9, 0, 0, 255])),
            ("small".to_string(), small),
        ])
        .unwrap();
        assert_eq!(atlas.image.width, 8);
        assert_eq!(pixel(&atlas, 4, 0), [1, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 5, 1), [1, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 6, 1), [2, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 4, 3), [3, 0, 0, 255]);
        assert_eq!(pixel(&atlas, 7, 3), [4, 0, 0, 255]);
    }

    #[test]
    fn rejects_empty_and_oversized() {
        assert!(pack_atlas(Vec::new()).is_err());
        let tiles: Vec<_> = (0..5)
            .map(|i| (format!("t{i}"), solid(4, 4, [0, 0, 0, 255])))
            .collect();
        assert!(pack_with_limit(&tiles, 8).is_err());
    }

    fn tile_pixel(atlas: &BlockAtlas, name: &str, dx: u32, dy: u32) -> [u8; 4] {
        let rect = atlas.tiles[name];
        let side = atlas.image.width as f32;
        let x0 = (rect.u0 * side - 0.5).round() as u32;
        let y0 = (rect.v0 * side - 0.5).round() as u32;
        pixel(atlas, x0 + dx, y0 + dy)
    }

    #[test]
    fn synthesizes_opaque_leaves_when_missing() {
        let mut leaf = solid(4, 4, [5, 9, 5, 255]);
        for i in 0..8 {
            leaf.rgba[i * 4 + 3] = 0;
        }
        let atlas = pack_atlas(vec![("leaves_oak".to_string(), leaf)]).unwrap();
        assert!(atlas.tiles.contains_key("leaves_oak"));
        assert!(atlas.tiles.contains_key("leaves_oak_opaque"));
        assert_eq!(tile_pixel(&atlas, "leaves_oak", 0, 0)[3], 0);
        assert_eq!(tile_pixel(&atlas, "leaves_oak_opaque", 0, 0)[3], 255);
        assert_eq!(tile_pixel(&atlas, "leaves_oak_opaque", 0, 0)[0], 5);
        assert_eq!(tile_pixel(&atlas, "leaves_oak_opaque", 3, 3)[3], 255);
    }

    #[test]
    fn keeps_provided_opaque_leaves() {
        let atlas = pack_atlas(vec![
            ("leaves_oak".to_string(), solid(4, 4, [5, 9, 5, 255])),
            ("leaves_oak_opaque".to_string(), solid(4, 4, [1, 2, 3, 255])),
        ])
        .unwrap();
        assert_eq!(atlas.tiles.len(), 2);
        assert_eq!(
            tile_pixel(&atlas, "leaves_oak_opaque", 0, 0),
            [1, 2, 3, 255]
        );
    }

    #[test]
    fn non_leaf_tiles_get_no_opaque_variant() {
        let atlas = pack_atlas(vec![("stone".to_string(), solid(4, 4, [7, 7, 7, 255]))]).unwrap();
        assert_eq!(atlas.tiles.len(), 1);
        assert!(!atlas.tiles.contains_key("stone_opaque"));
    }

    #[test]
    fn synthesizes_opaque_leaves_for_modern_leaf_names() {
        let mut leaf = solid(4, 4, [3, 8, 4, 255]);
        leaf.rgba[3] = 0;
        let atlas = pack_atlas(vec![("oak_leaves".to_string(), leaf)]).unwrap();
        assert!(atlas.tiles.contains_key("oak_leaves"));
        assert!(atlas.tiles.contains_key("oak_leaves_opaque"));
        assert_eq!(tile_pixel(&atlas, "oak_leaves", 0, 0)[3], 0);
        assert_eq!(tile_pixel(&atlas, "oak_leaves_opaque", 0, 0)[3], 255);
    }

    #[test]
    fn modern_fast_leaves_fill_clear_pixels_with_a_dark_leaf_colour() {
        let mut leaf = solid(4, 4, [100, 200, 50, 255]);
        for i in 0..4 {
            leaf.rgba[i * 4..i * 4 + 4].copy_from_slice(&[0, 0, 0, 0]);
        }
        let atlas = pack_atlas(vec![("oak_leaves".to_string(), leaf.clone())]).unwrap();
        assert_eq!(tile_pixel(&atlas, "oak_leaves", 0, 0)[3], 0);
        assert_eq!(
            tile_pixel(&atlas, "oak_leaves_opaque", 0, 0),
            [41, 82, 21, 255]
        );
        assert_eq!(
            tile_pixel(&atlas, "oak_leaves_opaque", 0, 1),
            [100, 200, 50, 255]
        );
        // 1.8.9 names keep the texture's own colour in the clear pixels.
        let old = pack_atlas(vec![("leaves_oak".to_string(), leaf)]).unwrap();
        assert_eq!(tile_pixel(&old, "leaves_oak_opaque", 0, 0), [0, 0, 0, 255]);
    }

    fn named(tiles: &[(&str, Image)]) -> Vec<(String, Image)> {
        tiles
            .iter()
            .map(|(name, image)| (name.to_string(), image.clone()))
            .collect()
    }

    /// The pixel of a companion image at the place of a base tile.
    fn companion_pixel(
        atlas: &BlockAtlas,
        image: &Option<Arc<Image>>,
        name: &str,
        dx: u32,
        dy: u32,
    ) -> [u8; 4] {
        let companion = BlockAtlas {
            image: image.as_deref().unwrap().clone(),
            tiles: atlas.tiles.clone(),
            normals: None,
            specular: None,
        };
        tile_pixel(&companion, name, dx, dy)
    }

    fn assert_same_base(atlas: &BlockAtlas, plain: &BlockAtlas) {
        assert_eq!(atlas.image, plain.image);
        assert_eq!(atlas.tiles, plain.tiles);
    }

    #[test]
    fn companions_line_up_with_their_base_tiles() {
        let bases = [
            ("dirt", solid(4, 4, [1, 0, 0, 255])),
            ("sand", solid(4, 4, [2, 0, 0, 255])),
            ("stone", solid(4, 4, [3, 0, 0, 255])),
        ];
        let mut all = bases.to_vec();
        all.push(("stone_n", solid(4, 4, [10, 20, 30, 40])));
        all.push(("dirt_s", solid(4, 4, [50, 60, 70, 80])));
        all.push(("stone_s", solid(4, 4, [51, 61, 71, 81])));
        let atlas = pack_atlas(named(&all)).unwrap();
        assert_same_base(&atlas, &pack_atlas(named(&bases)).unwrap());
        assert_eq!(atlas.tiles.len(), 3);

        for image in [&atlas.normals, &atlas.specular] {
            let image = image.as_deref().unwrap();
            assert_eq!(
                (image.width, image.height),
                (atlas.image.width, atlas.image.height)
            );
            assert_eq!(image.rgba.len(), atlas.image.rgba.len());
        }
        for (dx, dy) in [(0, 0), (3, 3)] {
            let normal = |name| companion_pixel(&atlas, &atlas.normals, name, dx, dy);
            let specular = |name| companion_pixel(&atlas, &atlas.specular, name, dx, dy);
            assert_eq!(normal("stone"), [10, 20, 30, 40]);
            assert_eq!(normal("dirt"), FLAT_NORMAL);
            assert_eq!(normal("sand"), FLAT_NORMAL);
            assert_eq!(specular("dirt"), [50, 60, 70, 80]);
            assert_eq!(specular("stone"), [51, 61, 71, 81]);
            assert_eq!(specular("sand"), NO_SPECULAR);
        }
        // The fourth place of the atlas is not used.
        assert_eq!(atlas.normals.unwrap().rgba[7 * 8 * 4 + 28..], FLAT_NORMAL);
        assert_eq!(atlas.specular.unwrap().rgba[7 * 8 * 4 + 28..], NO_SPECULAR);
    }

    #[test]
    fn companion_images_are_only_made_when_needed() {
        let stone = ("stone", solid(4, 4, [3, 0, 0, 255]));
        let atlas = pack_atlas(named(std::slice::from_ref(&stone))).unwrap();
        assert!(atlas.normals.is_none());
        assert!(atlas.specular.is_none());
        let atlas = pack_atlas(named(&[stone, ("stone_n", solid(4, 4, [1; 4]))])).unwrap();
        assert!(atlas.normals.is_some());
        assert!(atlas.specular.is_none());
    }

    #[test]
    fn companions_are_scaled_to_the_tile_size() {
        let large = Image {
            width: 4,
            height: 4,
            rgba: (0..16).flat_map(|i| [i, 0, 0, 255]).collect(),
        };
        let small = Image {
            width: 1,
            height: 1,
            rgba: vec![7, 8, 9, 10],
        };
        let stone = ("stone", solid(2, 2, [3, 0, 0, 255]));
        let tiles = [stone.clone(), ("stone_n", large), ("stone_s", small)];
        let atlas = pack_atlas(named(&tiles)).unwrap();
        assert_same_base(&atlas, &pack_atlas(named(&[stone])).unwrap());
        assert_eq!(atlas.image.width, 2);
        let normal = |dx, dy| companion_pixel(&atlas, &atlas.normals, "stone", dx, dy)[0];
        assert_eq!(
            [normal(0, 0), normal(1, 0), normal(0, 1), normal(1, 1)],
            [0, 2, 8, 10]
        );
        assert_eq!(
            companion_pixel(&atlas, &atlas.specular, "stone", 1, 1),
            [7, 8, 9, 10]
        );
    }

    #[test]
    fn a_companion_strip_uses_the_first_frame() {
        let mut strip = solid(2, 2, [10, 0, 0, 255]);
        strip.rgba.extend(solid(2, 2, [20, 0, 0, 255]).rgba);
        strip.height = 4;
        for size in [2, 4] {
            let atlas = pack_atlas(named(&[
                ("water", solid(size, size, [1, 1, 1, 255])),
                ("water_n", strip.clone()),
            ]))
            .unwrap();
            assert_eq!(atlas.image.width, size);
            assert_eq!(
                companion_pixel(&atlas, &atlas.normals, "water", size - 1, size - 1),
                [10, 0, 0, 255]
            );
        }
    }

    #[test]
    fn unusable_companions_leave_the_default() {
        let large = crate::MAX_IMAGE_SIZE + 1;
        let atlas = pack_atlas(named(&[
            ("dirt", solid(4, 4, [1, 0, 0, 255])),
            ("dirt_n", solid(4, 4, [9; 4])),
            ("dirt_s", solid(4, 6, [9; 4])),
            ("stone", solid(4, 4, [3, 0, 0, 255])),
            ("stone_n", solid(8, 4, [9; 4])),
            (
                "stone_s",
                Image {
                    width: large,
                    height: large,
                    rgba: Vec::new(),
                },
            ),
        ]))
        .unwrap();
        assert_eq!(atlas.tiles.len(), 2);
        assert_eq!(
            companion_pixel(&atlas, &atlas.normals, "stone", 0, 0),
            FLAT_NORMAL
        );
        assert!(atlas.specular.is_none());
    }

    #[test]
    fn a_companion_name_without_a_base_stays_a_tile() {
        let atlas = pack_atlas(named(&[
            ("rail_n", solid(4, 4, [1, 0, 0, 255])),
            ("rail_n_s", solid(4, 4, [2, 0, 0, 255])),
        ]))
        .unwrap();
        assert_eq!(atlas.tiles.len(), 1);
        assert_eq!(tile_pixel(&atlas, "rail_n", 0, 0), [1, 0, 0, 255]);
        assert!(atlas.normals.is_none());
        assert_eq!(
            companion_pixel(&atlas, &atlas.specular, "rail_n", 0, 0),
            [2, 0, 0, 255]
        );
    }

    #[test]
    fn companions_of_skipped_bases_and_of_companions_are_dropped() {
        let stone = ("stone", solid(4, 4, [3, 0, 0, 255]));
        let atlas = pack_atlas(named(&[
            stone.clone(),
            ("stone_n", solid(4, 4, [1; 4])),
            ("stone_n_s", solid(8, 8, [2; 4])),
            ("wide", solid(8, 4, [4; 4])),
            ("wide_s", solid(8, 8, [5; 4])),
        ]))
        .unwrap();
        assert_same_base(&atlas, &pack_atlas(named(&[stone])).unwrap());
        assert!(atlas.normals.is_some());
        assert!(atlas.specular.is_none());
    }

    #[test]
    fn opaque_leaves_share_the_companions_of_their_leaves() {
        for leaves in ["leaves_oak", "oak_leaves"] {
            let opaque = format!("{leaves}_opaque");
            let normal = format!("{leaves}_n");
            let specular = format!("{leaves}_s");
            let own = format!("{leaves}_opaque_s");
            let atlas = pack_atlas(named(&[
                (leaves, solid(4, 4, [5, 9, 5, 255])),
                (&normal, solid(4, 4, [1; 4])),
                (&specular, solid(4, 4, [2; 4])),
                (&own, solid(4, 4, [3; 4])),
            ]))
            .unwrap();
            assert_eq!(atlas.tiles.len(), 2);
            for name in [leaves, &opaque] {
                assert_eq!(
                    companion_pixel(&atlas, &atlas.normals, name, 0, 0),
                    [1; 4],
                    "{name}"
                );
            }
            let specular = |name| companion_pixel(&atlas, &atlas.specular, name, 0, 0);
            assert_eq!(specular(leaves), [2; 4]);
            assert_eq!(specular(&opaque), [3; 4]);
        }
    }
}
