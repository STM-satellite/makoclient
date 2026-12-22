//! Maps: the Map Data packet, one 128 x 128 picture per map id, and the quads that show a map
//! (held in the first-person hand or in an item frame).
//!
//! The colour byte is `base * 4 + shade`; the 61 base colours and the four shade multipliers
//! are the Minecraft Wiki's "Map item format" tables (base 0 is transparent). A map picture is
//! one cell of the 1.21.11 entity sheet (a cell is 128 x 128 texels, exactly a map), written
//! only when Map Data changed it. The paper behind a held map is `map/map_background.png`,
//! the markers come from the jar's `map/decorations/*.png` packed into one cell. Server data
//! never panics: unknown ids and out of range patches are ignored.

use glam::{Mat4, Vec3};
use mako_assets::{Image, decode_png};
use mako_protocol::v774::play::clientbound::MapItemData;
use mako_render::v774::{EntityMeshV774, MobQuad, SHEET_SLOTS};
use rustc_hash::FxHashMap;

pub const MAP_SIZE: usize = 128;
pub const MAP_PIXELS: usize = MAP_SIZE * MAP_SIZE;
/// Maps kept in memory; the oldest goes first.
pub const MAX_MAPS: usize = 4096;
/// Maps in the entity sheet at once.
pub const RING_SLOTS: usize = 20;
const MAX_ICONS: usize = 256;
const DECORATION_SIZE: u32 = 8;
const DECORATION_COLUMNS: u32 = 16;
const BACKGROUND_PATH: &str = "assets/minecraft/textures/map/map_background.png";
pub const DECORATION_DIR: &str = "assets/minecraft/textures/map/decorations/";

/// Texture names of the decoration types by their id in Map Data (Minecraft Wiki, Java Edition
/// protocol, Map Data).
pub const DECORATIONS: [&str; 35] = [
    "player",
    "frame",
    "red_marker",
    "blue_marker",
    "target_x",
    "target_point",
    "player_off_map",
    "player_off_limits",
    "woodland_mansion",
    "ocean_monument",
    "white_banner",
    "orange_banner",
    "magenta_banner",
    "light_blue_banner",
    "yellow_banner",
    "lime_banner",
    "pink_banner",
    "gray_banner",
    "light_gray_banner",
    "cyan_banner",
    "purple_banner",
    "blue_banner",
    "brown_banner",
    "green_banner",
    "red_banner",
    "black_banner",
    "red_x",
    "desert_village",
    "plains_village",
    "savanna_village",
    "snowy_village",
    "taiga_village",
    "jungle_temple",
    "swamp_hut",
    "trial_chambers",
];

/// The shade multipliers by the two low bits of a colour byte (Minecraft Wiki, Map item format).
const SHADES: [u32; 4] = [180, 220, 255, 135];

/// The base colours 1 to 61 (Minecraft Wiki, Map item format); 0 is transparent.
const BASE_COLOURS: [[u8; 3]; 62] = [
    [0, 0, 0],
    [127, 178, 56],
    [247, 233, 163],
    [199, 199, 199],
    [255, 0, 0],
    [160, 160, 255],
    [167, 167, 167],
    [0, 124, 0],
    [255, 255, 255],
    [164, 168, 184],
    [151, 109, 77],
    [112, 112, 112],
    [64, 64, 255],
    [143, 119, 72],
    [255, 252, 245],
    [216, 127, 51],
    [178, 76, 216],
    [102, 153, 216],
    [229, 229, 51],
    [127, 204, 25],
    [242, 127, 165],
    [76, 76, 76],
    [153, 153, 153],
    [76, 127, 153],
    [127, 63, 178],
    [51, 76, 178],
    [102, 76, 51],
    [102, 127, 51],
    [153, 51, 51],
    [25, 25, 25],
    [250, 238, 77],
    [92, 219, 213],
    [74, 128, 255],
    [0, 217, 58],
    [129, 86, 49],
    [112, 2, 0],
    [209, 177, 161],
    [159, 82, 36],
    [149, 87, 108],
    [112, 108, 138],
    [186, 133, 36],
    [103, 117, 53],
    [160, 77, 78],
    [57, 41, 35],
    [135, 107, 98],
    [87, 92, 92],
    [122, 73, 88],
    [76, 62, 92],
    [76, 50, 35],
    [76, 82, 42],
    [142, 60, 46],
    [37, 22, 16],
    [189, 48, 49],
    [148, 63, 97],
    [92, 25, 29],
    [22, 126, 134],
    [58, 142, 140],
    [86, 44, 62],
    [20, 180, 133],
    [100, 100, 100],
    [216, 175, 147],
    [127, 167, 150],
];

/// The colour of a map byte; transparent for base 0 and for bases the table does not have.
pub fn colour_rgba(code: u8) -> [u8; 4] {
    let base = usize::from(code >> 2);
    if base == 0 || base >= BASE_COLOURS.len() {
        return [0, 0, 0, 0];
    }
    let shade = SHADES[usize::from(code & 3)];
    let [r, g, b] = BASE_COLOURS[base];
    let scale = |c: u8| (u32::from(c) * shade / 255) as u8;
    [scale(r), scale(g), scale(b), 255]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Icon {
    pub kind: u8,
    pub x: i8,
    pub z: i8,
    pub rotation: u8,
}

#[derive(Debug)]
pub struct MapEntry {
    pub scale: i8,
    pub locked: bool,
    pub icons: Vec<Icon>,
    colours: Box<[u8; MAP_PIXELS]>,
    pub revision: u32,
    stamp: u64,
}

impl MapEntry {
    #[cfg(test)]
    fn colours(&self) -> &[u8; MAP_PIXELS] {
        &self.colours
    }

    /// The picture as a 128 x 128 image (transparent where the map has no colour), for screens
    /// that draw a map from the GUI atlas.
    pub fn image(&self) -> Image {
        let mut rgba = vec![0u8; MAP_PIXELS * 4];
        self.write_rgba(&mut rgba);
        Image {
            width: 128,
            height: 128,
            rgba,
        }
    }

    /// The picture with its markers on it, as the cartography table shows it. `markers` are
    /// the decoration sprites by type.
    pub fn preview(&self, markers: &[Option<Image>]) -> Image {
        let mut picture = self.image();
        for icon in &self.icons {
            let Some(Some(sprite)) = markers.get(usize::from(icon.kind)) else {
                continue;
            };
            stamp(&mut picture, sprite, icon);
        }
        picture
    }

    fn write_rgba(&self, out: &mut [u8]) {
        let (pixels, _) = out.as_chunks_mut::<4>();
        for (code, pixel) in self.colours.iter().zip(pixels) {
            *pixel = colour_rgba(*code);
        }
    }
}

/// Draws one marker onto a map picture, turned the way the held map turns it.
fn stamp(picture: &mut Image, sprite: &Image, icon: &Icon) {
    let side = DECORATION_SIZE as f32;
    let (sin, cos) = (f32::from(icon.rotation) * std::f32::consts::TAU / 16.0).sin_cos();
    let centre = (
        f32::from(icon.x) / 2.0 + 64.0,
        f32::from(icon.z) / 2.0 + 64.0,
    );
    // Wide enough for the sprite at any turn.
    let reach = side * std::f32::consts::FRAC_1_SQRT_2 + 1.0;
    let span = |middle: f32| {
        let from = (middle - reach).max(0.0) as usize;
        let to = (middle + reach).clamp(0.0, MAP_SIZE as f32) as usize;
        from..to
    };
    for y in span(centre.1) {
        for x in span(centre.0) {
            let (dx, dy) = (x as f32 + 0.5 - centre.0, y as f32 + 0.5 - centre.1);
            let u = dx * cos + dy * sin + side / 2.0;
            let v = dy * cos - dx * sin + side / 2.0;
            if !(0.0..side).contains(&u) || !(0.0..side).contains(&v) {
                continue;
            }
            let from = (v as usize * DECORATION_SIZE as usize + u as usize) * 4;
            let to = (y * MAP_SIZE + x) * 4;
            if let (Some(texel), Some(pixel)) = (
                sprite.rgba.get(from..from + 4),
                picture.rgba.get_mut(to..to + 4),
            ) && texel[3] > 0
            {
                pixel.copy_from_slice(texel);
            }
        }
    }
}

/// Every map the server has sent.
#[derive(Debug, Default)]
pub struct MapStore {
    maps: FxHashMap<i32, MapEntry>,
    clock: u64,
}

impl MapStore {
    pub fn get(&self, id: i32) -> Option<&MapEntry> {
        self.maps.get(&id)
    }

    pub fn clear(&mut self) {
        self.maps.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.maps.len()
    }

    /// Applies one Map Data packet: new scale and lock, new icons when the packet has some
    /// (without, they stay), and the colour rectangle when it has one that fits the map.
    pub fn apply(&mut self, packet: &MapItemData) {
        if !self.maps.contains_key(&packet.map_id) && self.maps.len() >= MAX_MAPS {
            let oldest = self
                .maps
                .iter()
                .min_by_key(|(_, map)| map.stamp)
                .map(|(&id, _)| id);
            if let Some(oldest) = oldest {
                self.maps.remove(&oldest);
            }
        }
        self.clock += 1;
        let map = self.maps.entry(packet.map_id).or_insert_with(|| MapEntry {
            scale: 0,
            locked: false,
            icons: Vec::new(),
            colours: Box::new([0; MAP_PIXELS]),
            revision: 0,
            stamp: 0,
        });
        map.stamp = self.clock;
        map.scale = packet.scale;
        map.locked = packet.locked;
        if let Some(icons) = &packet.icons {
            map.icons.clear();
            map.icons
                .extend(icons.iter().take(MAX_ICONS).filter_map(|icon| {
                    Some(Icon {
                        kind: u8::try_from(icon.kind).ok()?,
                        x: icon.x,
                        z: icon.z,
                        rotation: icon.direction & 15,
                    })
                }));
        }
        if let Some(patch) = &packet.patch {
            let (columns, rows) = (usize::from(patch.columns), usize::from(patch.rows));
            let (x, y) = (usize::from(patch.x), usize::from(patch.y));
            if columns > 0
                && x + columns <= MAP_SIZE
                && y + rows <= MAP_SIZE
                && patch.colors.len() >= columns * rows
            {
                for row in 0..rows {
                    let to = (y + row) * MAP_SIZE + x;
                    map.colours[to..to + columns]
                        .copy_from_slice(&patch.colors[row * columns..(row + 1) * columns]);
                }
            }
        }
        map.revision = map.revision.wrapping_add(1);
    }
}

/// How bright the held map is in daylight against its texture colours: the real client's
/// parchment pixel is 201 where the texture has 214, a red cell 211 where 220 is the shade
/// (about 0.94 and 0.96; `1.21.11-map-shots` run 50494032577).
pub const HELD_LIGHT: f32 = 0.94;

/// The first cell of the map pictures, after the passive mobs' cells (which reach past the
/// banners and the off hand's item cell).
pub fn map_start() -> u16 {
    super::entities::passive_end().max(super::entities::offhand_item_slot() + 1)
}

fn background_cell() -> u16 {
    map_start() + RING_SLOTS as u16
}

fn decoration_cell() -> u16 {
    background_cell() + 1
}

/// The first cell after everything the maps use.
pub fn maps_end() -> u16 {
    decoration_cell() + 1
}

/// Whether a marker shows on a map in an item frame (players and the plain markers do not).
pub fn shown_in_frames(kind: u8) -> bool {
    !matches!(kind, 0 | 2 | 3 | 6 | 7)
}

#[derive(Debug, Default)]
pub struct MapDraw {
    /// The map id, its revision and the frame it was last used, per ring cell.
    ring: [Option<(i32, u32, u64)>; RING_SLOTS],
    frame: u64,
    loaded: bool,
    uploads: Vec<(u16, Image)>,
    quads: Vec<MobQuad>,
    pixels: Vec<u8>,
}

/// How a map is placed: the hand's paper map or a map in an item frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mount {
    /// Held: the paper shows around the picture.
    Held,
    /// In an item frame: the picture alone, with only the markers a frame shows.
    Framed,
}

/// Where and how bright a map is drawn.
#[derive(Debug, Clone, Copy)]
pub struct Placement {
    /// Takes the map's own space (pixels, x right, y up, 0 to 128, z toward the viewer) to the
    /// mesh's space.
    pub matrix: Mat4,
    pub mount: Mount,
    pub brightness: f32,
}

impl MapDraw {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.uploads.drain(..)
    }

    pub fn begin_frame(&mut self) {
        self.frame += 1;
    }

    fn load_fixed(&mut self, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) {
        self.loaded = true;
        if let Some(back) = read(BACKGROUND_PATH).and_then(|b| decode_png(&b).ok())
            && back.width <= 128
            && back.height <= 128
        {
            self.uploads.push((background_cell(), back));
        }
        let side = (DECORATION_COLUMNS * DECORATION_SIZE) as usize;
        let mut sheet = vec![0u8; side * side * 4];
        for (index, name) in DECORATIONS.iter().enumerate() {
            let Some(sprite) = read(&format!("{DECORATION_DIR}{name}.png"))
                .and_then(|b| decode_png(&b).ok())
                .filter(|s| s.width == DECORATION_SIZE && s.height == DECORATION_SIZE)
            else {
                continue;
            };
            let (col, row) = (
                index % DECORATION_COLUMNS as usize,
                index / DECORATION_COLUMNS as usize,
            );
            for y in 0..DECORATION_SIZE as usize {
                let from = y * DECORATION_SIZE as usize * 4;
                let to = ((row * DECORATION_SIZE as usize + y) * side
                    + col * DECORATION_SIZE as usize)
                    * 4;
                sheet[to..to + DECORATION_SIZE as usize * 4]
                    .copy_from_slice(&sprite.rgba[from..from + DECORATION_SIZE as usize * 4]);
            }
        }
        self.uploads.push((
            decoration_cell(),
            Image {
                width: side as u32,
                height: side as u32,
                rgba: sheet,
            },
        ));
    }

    /// The cell holding map `id`'s picture, written when it is new or changed.
    fn cell(&mut self, id: i32, map: &MapEntry) -> Option<u16> {
        let frame = self.frame;
        let index = match self
            .ring
            .iter()
            .position(|e| e.is_some_and(|(held, _, _)| held == id))
        {
            Some(index) => index,
            None => (0..RING_SLOTS)
                .filter(|&i| self.ring[i].is_none_or(|(_, _, used)| used < frame))
                .min_by_key(|&i| self.ring[i].map_or(0, |(_, _, used)| used))?,
        };
        let stale = self.ring[index].is_none_or(|(held, rev, _)| held != id || rev != map.revision);
        self.ring[index] = Some((id, map.revision, frame));
        let slot = map_start() + index as u16;
        if stale {
            self.pixels.resize(MAP_PIXELS * 4, 0);
            map.write_rgba(&mut self.pixels);
            self.uploads.push((
                slot,
                Image {
                    width: MAP_SIZE as u32,
                    height: MAP_SIZE as u32,
                    rgba: self.pixels.clone(),
                },
            ));
        }
        Some(slot)
    }

    /// Adds map `id` to `mesh`.
    pub fn draw(
        &mut self,
        store: &MapStore,
        id: i32,
        placement: Placement,
        mesh: &mut EntityMeshV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let Placement {
            matrix,
            mount,
            brightness,
        } = placement;
        debug_assert!(usize::from(maps_end()) <= usize::from(SHEET_SLOTS));
        if !self.loaded {
            self.load_fixed(read);
        }
        let (paper_z, map_z, icon_z, icon_step) = match mount {
            Mount::Held => (0.0, 0.1, 0.2, 0.05),
            Mount::Framed => (0.0, 0.4, 0.8, 0.05),
        };
        // A map is not shaded by its direction: the normal is one the entity shading lights fully.
        let normal = Vec3::Y;
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32, z: f32, uv: [f32; 4]| MobQuad {
            corners: [
                matrix.transform_point3(Vec3::new(x0, y1, z)),
                matrix.transform_point3(Vec3::new(x1, y1, z)),
                matrix.transform_point3(Vec3::new(x1, y0, z)),
                matrix.transform_point3(Vec3::new(x0, y0, z)),
            ],
            uvs: [
                [uv[0], uv[1]],
                [uv[2], uv[1]],
                [uv[2], uv[3]],
                [uv[0], uv[3]],
            ],
            normal,
            part: "map",
            overlay: false,
            translucent: false,
        };
        if mount == Mount::Held {
            self.quads.clear();
            self.quads.push(rect(
                -7.0,
                -7.0,
                135.0,
                135.0,
                paper_z,
                [0.0, 0.0, 1.0, 1.0],
            ));
            mesh.push(
                &self.quads,
                false,
                background_cell(),
                [64, 64],
                brightness,
                false,
            );
        }
        let Some(map) = store.get(id) else {
            return;
        };
        let Some(slot) = self.cell(id, map) else {
            return;
        };
        self.quads.clear();
        self.quads
            .push(rect(0.0, 0.0, 128.0, 128.0, map_z, [0.0, 0.0, 1.0, 1.0]));
        mesh.push(&self.quads, false, slot, [128, 128], brightness, false);
        self.quads.clear();
        let mut shown = 0;
        for icon in &map.icons {
            let kind = usize::from(icon.kind);
            if kind >= DECORATIONS.len() || (mount == Mount::Framed && !shown_in_frames(icon.kind))
            {
                continue;
            }
            let z = icon_z + shown as f32 * icon_step;
            shown += 1;
            let centre = Vec3::new(
                f32::from(icon.x) / 2.0 + 64.0,
                64.0 - f32::from(icon.z) / 2.0,
                z,
            );
            let turn =
                Mat4::from_rotation_z(-f32::from(icon.rotation) * std::f32::consts::TAU / 16.0);
            let at = |x: f32, y: f32| {
                matrix.transform_point3(centre + turn.transform_vector3(Vec3::new(x, y, 0.0)))
            };
            let (col, row) = (
                (kind % DECORATION_COLUMNS as usize) as f32,
                (kind / DECORATION_COLUMNS as usize) as f32,
            );
            let sheet = (DECORATION_COLUMNS * DECORATION_SIZE) as f32;
            let side = DECORATION_SIZE as f32;
            let uv = [
                col * side / sheet,
                row * side / sheet,
                (col + 1.0) * side / sheet,
                (row + 1.0) * side / sheet,
            ];
            self.quads.push(MobQuad {
                corners: [at(-4.0, 4.0), at(4.0, 4.0), at(4.0, -4.0), at(-4.0, -4.0)],
                uvs: [
                    [uv[0], uv[1]],
                    [uv[2], uv[1]],
                    [uv[2], uv[3]],
                    [uv[0], uv[3]],
                ],
                normal,
                part: "map_icon",
                overlay: false,
                translucent: false,
            });
        }
        if !self.quads.is_empty() {
            mesh.push(
                &self.quads,
                false,
                decoration_cell(),
                [DECORATION_COLUMNS * DECORATION_SIZE; 2],
                brightness,
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::play::clientbound::{MapIcon, MapPatch};

    use super::*;

    fn place(mount: Mount) -> Placement {
        Placement {
            matrix: Mat4::IDENTITY,
            mount,
            brightness: 1.0,
        }
    }

    fn packet(id: i32, patch: Option<MapPatch>, icons: Option<Vec<MapIcon>>) -> MapItemData {
        MapItemData {
            map_id: id,
            scale: 2,
            locked: true,
            icons,
            patch,
        }
    }

    fn patch(x: u8, y: u8, columns: u8, rows: u8, fill: u8) -> MapPatch {
        MapPatch {
            columns,
            rows,
            x,
            y,
            colors: vec![fill; usize::from(columns) * usize::from(rows)],
        }
    }

    #[test]
    fn colours_follow_the_wiki_table() {
        // Grass base 127, 178, 56 at the four shades (180, 220, 255, 135).
        assert_eq!(colour_rgba(4 | 2), [127, 178, 56, 255]);
        assert_eq!(colour_rgba(4), [89, 125, 39, 255]);
        assert_eq!(colour_rgba(4 | 1), [109, 153, 48, 255]);
        assert_eq!(colour_rgba(4 | 3), [67, 94, 29, 255]);
        // The last base colour, glow lichen.
        assert_eq!(colour_rgba((61 * 4) | 2), [127, 167, 150, 255]);
        assert_eq!(colour_rgba(0)[3], 0);
        assert_eq!(colour_rgba(3)[3], 0);
        assert_eq!(colour_rgba(62 * 4)[3], 0);
        assert_eq!(colour_rgba(255)[3], 0);
    }

    #[test]
    fn a_patch_writes_its_rectangle_and_bad_ones_are_ignored() {
        let mut store = MapStore::default();
        store.apply(&packet(3, Some(patch(10, 20, 3, 2, 9)), None));
        let map = store.get(3).unwrap();
        assert_eq!((map.scale, map.locked, map.revision), (2, true, 1));
        assert_eq!(
            map.colours()[20 * MAP_SIZE + 10..20 * MAP_SIZE + 13],
            [9, 9, 9]
        );
        assert_eq!(map.colours()[21 * MAP_SIZE + 12], 9);
        assert_eq!(map.colours()[20 * MAP_SIZE + 13], 0);
        store.apply(&packet(4, Some(patch(126, 0, 4, 2, 7)), None));
        store.apply(&packet(4, Some(patch(0, 127, 4, 2, 7)), None));
        store.apply(&packet(4, Some(patch(255, 255, 255, 255, 7)), None));
        assert!(store.get(4).unwrap().colours().iter().all(|&c| c == 0));
    }

    #[test]
    fn icons_stay_when_a_packet_has_none() {
        let mut store = MapStore::default();
        let icon = MapIcon {
            kind: 1,
            x: -5,
            z: 7,
            direction: 0x1a,
            name: None,
        };
        store.apply(&packet(1, None, Some(vec![icon.clone(), icon])));
        assert_eq!(store.get(1).unwrap().icons.len(), 2);
        assert_eq!(store.get(1).unwrap().icons[0].rotation, 10);
        store.apply(&packet(1, None, None));
        assert_eq!(store.get(1).unwrap().icons.len(), 2);
        store.apply(&packet(1, None, Some(Vec::new())));
        assert!(store.get(1).unwrap().icons.is_empty());
    }

    #[test]
    fn the_map_count_is_bounded() {
        let mut store = MapStore::default();
        for id in 0..MAX_MAPS as i32 + 10 {
            store.apply(&packet(id, None, None));
        }
        assert_eq!(store.len(), MAX_MAPS);
        assert!(store.get(0).is_none());
        assert!(store.get(MAX_MAPS as i32 + 9).is_some());
    }

    #[test]
    fn the_map_cells_fit_the_sheet() {
        assert!(
            usize::from(maps_end()) <= usize::from(SHEET_SLOTS),
            "{}",
            maps_end()
        );
    }

    #[test]
    fn a_held_map_draws_paper_picture_and_markers() {
        let mut store = MapStore::default();
        let icon = MapIcon {
            kind: 0,
            x: 0,
            z: 0,
            direction: 4,
            name: None,
        };
        store.apply(&packet(1, Some(patch(0, 0, 128, 128, 6)), Some(vec![icon])));
        let mut draw = MapDraw::default();
        draw.begin_frame();
        let mut mesh = EntityMeshV774::default();
        draw.draw(&store, 1, place(Mount::Held), &mut mesh, &mut |_| None);
        assert_eq!(mesh.quad_count(), 3);
        // The picture is uploaded once, and again only after a change.
        assert!(draw.drain_uploads().count() >= 2);
        draw.begin_frame();
        draw.draw(&store, 1, place(Mount::Held), &mut mesh, &mut |_| None);
        assert_eq!(draw.drain_uploads().count(), 0);
        store.apply(&packet(1, Some(patch(0, 0, 1, 1, 8)), None));
        draw.begin_frame();
        draw.draw(&store, 1, place(Mount::Held), &mut mesh, &mut |_| None);
        assert_eq!(draw.drain_uploads().count(), 1);
        // In a frame the player marker and the paper are not drawn.
        let mut framed = EntityMeshV774::default();
        draw.begin_frame();
        draw.draw(&store, 1, place(Mount::Framed), &mut framed, &mut |_| None);
        assert_eq!(framed.quad_count(), 1);
        // Unknown ids draw nothing but the paper.
        let mut none = EntityMeshV774::default();
        draw.draw(&store, 99, place(Mount::Held), &mut none, &mut |_| None);
        assert_eq!(none.quad_count(), 1);
    }

    #[test]
    fn more_maps_than_cells_in_one_frame_skip_the_rest() {
        let mut store = MapStore::default();
        for id in 0..RING_SLOTS as i32 + 3 {
            store.apply(&packet(id, Some(patch(0, 0, 1, 1, 6)), None));
        }
        let mut draw = MapDraw::default();
        draw.begin_frame();
        let mut mesh = EntityMeshV774::default();
        for id in 0..RING_SLOTS as i32 + 3 {
            draw.draw(&store, id, place(Mount::Framed), &mut mesh, &mut |_| None);
        }
        assert_eq!(mesh.quad_count(), RING_SLOTS);
    }

    #[test]
    fn the_preview_picture_carries_the_markers() {
        let mut store = MapStore::default();
        store.apply(&MapItemData {
            map_id: 1,
            scale: 0,
            locked: false,
            icons: Some(vec![MapIcon {
                kind: 4,
                x: 20,
                z: -20,
                direction: 0,
                name: None,
            }]),
            patch: None,
        });
        let sprite = Image {
            width: 8,
            height: 8,
            rgba: [1, 2, 3, 255].repeat(64),
        };
        let mut markers = vec![None; DECORATIONS.len()];
        markers[4] = Some(sprite);
        let picture = store.get(1).unwrap().preview(&markers);
        let at = |x: usize, y: usize| picture.rgba[(y * MAP_SIZE + x) * 4 + 3];
        // Centred on (74, 54), 8 pixels wide.
        assert_eq!((at(70, 50), at(77, 57)), (255, 255));
        assert_eq!((at(69, 54), at(78, 54)), (0, 0));
    }
}
