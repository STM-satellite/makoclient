use mako_world::blocks::{RenderKind, RenderTables, StateRender, render_tables, tint};
use mako_world::flow;
use mako_world::light::{MAX_LIGHT, light_tables};
use mako_world::model_state;
use mako_world::{BlockState, ColumnPos, SECTION_SIZE, Section, SectionPos, World};
use rayon::prelude::*;

use crate::biome_colors::{self, BiomeColors, ColumnNoise, Kind};
use crate::block_models::{self, Model, ModelSet};
use crate::occlusion::Connectivity;
use crate::vertex::{FACE_CROSS, MODEL_BIAS, ModelVertexFields, PackedVertex, VertexFields};
use crate::visibility::PASS_SLOT_ORDER;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerrainSettings {
    pub smooth_lighting: u8,
    pub fancy: bool,
    pub mipmap_levels: u8,
    pub alternate_blocks: bool,
}

impl Default for TerrainSettings {
    fn default() -> Self {
        Self {
            smooth_lighting: 2,
            fancy: true,
            mipmap_levels: 4,
            alternate_blocks: true,
        }
    }
}

const PAD: usize = SECTION_SIZE + 2;
const PAD_LAYER: usize = PAD * PAD;
const PAD_VOLUME: usize = PAD * PAD * PAD;
const FULL: u32 = 16;
const MODEL_UNITS: u32 = 128;

const FACE_OFFSETS: [isize; 6] = [
    PAD_LAYER as isize,
    -(PAD_LAYER as isize),
    -(PAD as isize),
    PAD as isize,
    1,
    -1,
];

/// Up, south (+z) and east (+x): the face a block shows towards its neighbour with the higher coordinate.
const POSITIVE_FACES: [bool; 6] = [true, false, false, true, true, false];

const FACE_CORNERS: [[[u32; 3]; 4]; 6] = [
    [[0, 1, 1], [1, 1, 1], [1, 1, 0], [0, 1, 0]],
    [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]],
    [[1, 1, 0], [1, 0, 0], [0, 0, 0], [0, 1, 0]],
    [[0, 1, 1], [0, 0, 1], [1, 0, 1], [1, 1, 1]],
    [[1, 1, 1], [1, 0, 1], [1, 0, 0], [1, 1, 0]],
    [[0, 1, 0], [0, 0, 0], [0, 0, 1], [0, 1, 1]],
];

const CROSS_QUADS: [[[u32; 3]; 4]; 2] = [
    [[1, 1, 1], [1, 0, 1], [15, 0, 15], [15, 1, 15]],
    [[15, 1, 1], [15, 0, 1], [1, 0, 15], [1, 1, 15]],
];

const FACE_TANGENTS: [[isize; 2]; 6] = [
    [1, PAD as isize],
    [1, PAD as isize],
    [1, PAD_LAYER as isize],
    [1, PAD_LAYER as isize],
    [PAD_LAYER as isize, PAD as isize],
    [PAD_LAYER as isize, PAD as isize],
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

const FLAG_OCCLUDES: u32 = 1;
const FLAG_NEIGHBOUR_LIGHT: u32 = 2;
const FLAG_LEAVES: u32 = 4;
const FLAG_ROTATE_TOP: u32 = 8;
const GROUP_SHIFT: u32 = 4;

fn neighbour_flags() -> &'static [u32] {
    static FLAGS: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    FLAGS.get_or_init(|| {
        let tables = render_tables();
        let light = light_tables();
        (0..=u16::MAX)
            .map(|id| {
                let state = BlockState(id);
                let info = tables.state(state);
                let neighbour_light = !info.occludes && light.opacity(state) >= MAX_LIGHT;
                let leaves = matches!(state.id(), 18 | 161);
                let rotate_top = matches!(state.id(), 2 | 3 | 12);
                (u32::from(info.occludes) * FLAG_OCCLUDES)
                    | (u32::from(neighbour_light) * FLAG_NEIGHBOUR_LIGHT)
                    | (u32::from(leaves) * FLAG_LEAVES)
                    | (u32::from(rotate_top) * FLAG_ROTATE_TOP)
                    | (u32::from(info.group) << GROUP_SHIFT)
            })
            .collect()
    })
}

fn position_random(x: i32, y: i32, z: i32) -> i64 {
    let h =
        i64::from(x.wrapping_mul(3129871)) ^ i64::from(z).wrapping_mul(116129781) ^ i64::from(y);
    h.wrapping_mul(h)
        .wrapping_mul(42317861)
        .wrapping_add(h.wrapping_mul(11))
}

pub(crate) fn variant_rotation(x: i32, y: i32, z: i32) -> u32 {
    ((position_random(x, y, z) >> 16) as i32).unsigned_abs() % 4
}

#[derive(Clone, Copy)]
struct VertexLight {
    sky: u32,
    block: u32,
    ao: u32,
}

impl VertexLight {
    const fn flat(level: u8) -> Self {
        Self {
            sky: (level >> 4) as u32 * 16,
            block: (level & 15) as u32 * 16,
            ao: 0,
        }
    }
}

fn max_light(a: u8, b: u8) -> u8 {
    ((a >> 4).max(b >> 4) << 4) | (a & 15).max(b & 15)
}

struct Cells<'a> {
    padded: &'a [BlockState; PAD_VOLUME],
    light: &'a [u8; PAD_VOLUME],
    flags: &'a [u32],
}

impl Cells<'_> {
    /// A cell's light and whether it shades the corners beside it. Leaves do, Fancy or Fast
    /// (real 1.8.9 frames with smooth lighting max, run 51073332905).
    fn cell(&self, i: usize) -> (u8, bool) {
        let flags = self.flags[usize::from(self.padded[i].0)];
        let own = self.light[i];
        let shades = flags & (FLAG_OCCLUDES | FLAG_LEAVES) != 0;
        if flags & FLAG_NEIGHBOUR_LIGHT == 0 {
            return (own, shades);
        }
        let light = FACE_OFFSETS.iter().fold(own, |best, offset| {
            self.light
                .get(i.wrapping_add_signed(*offset))
                .map_or(best, |l| max_light(best, *l))
        });
        (light, shades)
    }

    fn cell_light(&self, i: usize) -> u8 {
        self.cell(i).0
    }

    fn face_lights(&self, n: usize, face: usize, smooth: u8) -> [VertexLight; 4] {
        if smooth == 0 {
            return [VertexLight::flat(self.cell_light(n)); 4];
        }
        let [t1, t2] = FACE_TANGENTS[face];
        let mut light = [[0u8; 3]; 3];
        let mut solid = [[false; 3]; 3];
        let mut any_solid = false;
        for (a, (light_row, solid_row)) in light.iter_mut().zip(&mut solid).enumerate() {
            for b in 0..3 {
                let i = n.wrapping_add_signed((a as isize - 1) * t1 + (b as isize - 1) * t2);
                (light_row[b], solid_row[b]) = self.cell(i);
                any_solid |= solid_row[b];
            }
        }
        let center = light[1][1];
        if !any_solid && light.iter().flatten().all(|&l| l == center) {
            return [VertexLight::flat(center); 4];
        }
        FACE_CORNER_SLOTS[face].map(|[a, b]| {
            let solid1 = solid[a][1];
            let solid2 = solid[1][b];
            let (corner_light, corner_solid) = if solid1 && solid2 {
                (light[a][1], solid1)
            } else {
                (light[a][b], solid[a][b])
            };
            let mut sky = u32::from(center >> 4);
            let mut block = u32::from(center & 15);
            for l in [light[a][1], light[1][b], corner_light] {
                let l = if l == 0 { center } else { l };
                sky += u32::from(l >> 4);
                block += u32::from(l & 15);
            }
            let ao = if smooth >= 2 {
                u32::from(solid[1][1])
                    + u32::from(solid1)
                    + u32::from(solid2)
                    + u32::from(corner_solid)
            } else {
                0
            };
            VertexLight {
                sky: sky * 4,
                block: block * 4,
                ao,
            }
        })
    }
}

pub const PALETTE_SIZE: usize = crate::vertex::TINT_SLOTS;
const WHITE_TINT: u32 = 0xFF_FFFF;
const LOOKUP_BITS: u32 = 9;
const LOOKUP_SIZE: usize = 1 << LOOKUP_BITS;

fn lookup_start(color: u32) -> usize {
    (color.wrapping_mul(0x9E37_79B1) >> (32 - LOOKUP_BITS)) as usize
}
const BIOME_PAD: usize = SECTION_SIZE + 2;
const COLUMNS: usize = SECTION_SIZE * SECTION_SIZE;

fn pack_rgb([r, g, b]: [u8; 3]) -> u32 {
    u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)
}

fn rgb_distance(a: u32, b: u32) -> u32 {
    (0..3)
        .map(|i| {
            let d = ((a >> (i * 8)) & 255) as i32 - ((b >> (i * 8)) & 255) as i32;
            (d * d) as u32
        })
        .sum()
}

const FLAT_LAYER: usize = SECTION_SIZE;
const COOLING_START: i32 = 64;

struct Tinter {
    biomes: Box<[u8; BIOME_PAD * BIOME_PAD]>,
    noise: Box<[ColumnNoise; BIOME_PAD * BIOME_PAD]>,
    layers: Box<[[[u32; COLUMNS]; 3]; SECTION_SIZE + 1]>,
    ready: [u32; 3],
    swamp_ready: bool,
    temp_ready: bool,
    uniform_biome: Option<u8>,
    has_swamp: bool,
    origin: [i32; 3],
    colors: Option<&'static BiomeColors>,
    palette: [u32; PALETTE_SIZE],
    lookup: [u8; LOOKUP_SIZE],
    len: usize,
}

impl Tinter {
    fn new() -> Self {
        Self {
            biomes: Box::new([mako_world::biome::PLAINS; BIOME_PAD * BIOME_PAD]),
            noise: Box::new(
                [ColumnNoise {
                    swamp: 0.0,
                    temperature: 0.0,
                }; BIOME_PAD * BIOME_PAD],
            ),
            layers: Box::new([[[WHITE_TINT; COLUMNS]; 3]; SECTION_SIZE + 1]),
            ready: [0; 3],
            swamp_ready: false,
            temp_ready: false,
            uniform_biome: None,
            has_swamp: false,
            origin: [0; 3],
            colors: None,
            palette: [WHITE_TINT; PALETTE_SIZE],
            lookup: Self::empty_lookup(),
            len: 1,
        }
    }

    fn empty_lookup() -> [u8; LOOKUP_SIZE] {
        let mut lookup = [0; LOOKUP_SIZE];
        lookup[lookup_start(WHITE_TINT)] = 1;
        lookup
    }

    fn begin(&mut self, biomes: &[u8; BIOME_PAD * BIOME_PAD], pos: SectionPos) {
        self.biomes.copy_from_slice(biomes);
        let first = biomes[0];
        let mut uniform = true;
        let mut has_swamp = false;
        for &b in biomes {
            uniform &= b == first;
            has_swamp |= BiomeColors::is_swamp(b);
        }
        self.uniform_biome = uniform.then_some(first);
        self.has_swamp = has_swamp;
        self.origin = [
            pos.x * SECTION_SIZE as i32,
            pos.y * SECTION_SIZE as i32,
            pos.z * SECTION_SIZE as i32,
        ];
        self.ready = [0; 3];
        self.swamp_ready = false;
        self.temp_ready = false;
        self.palette = [WHITE_TINT; PALETTE_SIZE];
        self.lookup = Self::empty_lookup();
        self.len = 1;
    }

    fn layer(&self, y: u32) -> usize {
        if self.origin[1] + y as i32 <= COOLING_START {
            FLAT_LAYER
        } else {
            (y as usize).min(SECTION_SIZE - 1)
        }
    }

    fn average(&mut self, colors: &BiomeColors, layer: usize, kind: Kind) {
        let kind_index = kind as usize;
        if let Some(biome) = self.uniform_biome
            && (!self.has_swamp
                && (layer == FLAT_LAYER || kind == Kind::Water || BiomeColors::is_mesa(biome)))
        {
            self.layers[layer][kind_index].fill(pack_rgb(colors.color(kind, biome)));
            self.ready[kind_index] |= 1 << layer;
            return;
        }
        if self.has_swamp && kind == Kind::Grass && !self.swamp_ready {
            for pz in 0..BIOME_PAD {
                for px in 0..BIOME_PAD {
                    let cell = pz * BIOME_PAD + px;
                    if BiomeColors::is_swamp(self.biomes[cell]) {
                        self.noise[cell].swamp = colors.swamp_noise(
                            self.origin[0] + px as i32 - 1,
                            self.origin[2] + pz as i32 - 1,
                        );
                    }
                }
            }
            self.swamp_ready = true;
        }
        if layer != FLAT_LAYER && kind != Kind::Water && !self.temp_ready {
            for pz in 0..BIOME_PAD {
                for px in 0..BIOME_PAD {
                    let cell = pz * BIOME_PAD + px;
                    let biome = self.biomes[cell];
                    if !BiomeColors::is_swamp(biome) && !BiomeColors::is_mesa(biome) {
                        self.noise[cell].temperature = colors.temperature_noise_at(
                            self.origin[0] + px as i32 - 1,
                            self.origin[2] + pz as i32 - 1,
                        );
                    }
                }
            }
            self.temp_ready = true;
        }
        let y = if layer == FLAT_LAYER {
            COOLING_START
        } else {
            self.origin[1] + layer as i32
        };
        let mut raw = [[0u8; 3]; BIOME_PAD * BIOME_PAD];
        for (cell, out) in raw.iter_mut().enumerate() {
            *out = colors.color_at(kind, self.biomes[cell], y, self.noise[cell]);
        }
        let mut row_sums = [[0u16; 3]; SECTION_SIZE * BIOME_PAD];
        for z in 0..BIOME_PAD {
            let row = &raw[z * BIOME_PAD..(z + 1) * BIOME_PAD];
            for x in 0..SECTION_SIZE {
                let (a, b, c) = (row[x], row[x + 1], row[x + 2]);
                row_sums[z * SECTION_SIZE + x] = [
                    u16::from(a[0]) + u16::from(b[0]) + u16::from(c[0]),
                    u16::from(a[1]) + u16::from(b[1]) + u16::from(c[1]),
                    u16::from(a[2]) + u16::from(b[2]) + u16::from(c[2]),
                ];
            }
        }
        let dst = &mut self.layers[layer][kind_index];
        for z in 0..SECTION_SIZE {
            let r0 = &row_sums[z * SECTION_SIZE..(z + 1) * SECTION_SIZE];
            let r1 = &row_sums[(z + 1) * SECTION_SIZE..(z + 2) * SECTION_SIZE];
            let r2 = &row_sums[(z + 2) * SECTION_SIZE..(z + 3) * SECTION_SIZE];
            for x in 0..SECTION_SIZE {
                let sum = [
                    u32::from(r0[x][0]) + u32::from(r1[x][0]) + u32::from(r2[x][0]),
                    u32::from(r0[x][1]) + u32::from(r1[x][1]) + u32::from(r2[x][1]),
                    u32::from(r0[x][2]) + u32::from(r1[x][2]) + u32::from(r2[x][2]),
                ];
                dst[z * SECTION_SIZE + x] = pack_rgb(sum.map(|s| (s / 9) as u8));
            }
        }
        self.ready[kind_index] |= 1 << layer;
    }
    fn intern(&mut self, color: u32) -> u32 {
        let mut probe = lookup_start(color);
        while let Some(slot) = self.lookup[probe].checked_sub(1) {
            if self.palette[usize::from(slot)] == color {
                return u32::from(slot);
            }
            probe = (probe + 1) & (LOOKUP_SIZE - 1);
        }
        if self.len < PALETTE_SIZE {
            self.palette[self.len] = color;
            self.lookup[probe] = (self.len + 1) as u8;
            self.len += 1;
            return (self.len - 1) as u32;
        }
        (1..PALETTE_SIZE)
            .min_by_key(|slot| rgb_distance(self.palette[*slot], color))
            .map_or(0, |slot| slot as u32)
    }

    fn slot(&mut self, kind: u8, [x, y, z]: [u32; 3]) -> u32 {
        let biome_kind = match kind {
            tint::NONE => return 0,
            tint::GRASS => Kind::Grass,
            tint::FOLIAGE => Kind::Foliage,
            tint::WATER => Kind::Water,
            fixed => return self.intern(pack_rgb(tint::color(fixed))),
        };
        let Some(colors) = self.colors.or_else(biome_colors::installed) else {
            return self.intern(pack_rgb(tint::color(kind)));
        };
        let layer = self.layer(y);
        if self.ready[biome_kind as usize] & (1 << layer) == 0 {
            self.average(colors, layer, biome_kind);
        }
        let color = self.layers[layer][biome_kind as usize][z as usize * SECTION_SIZE + x as usize];
        self.intern(color)
    }
}

pub const FACE_SLOTS: usize = 7;
pub const PASS_OPAQUE: usize = 0;
pub const PASS_CUTOUT: usize = 1;
pub const PASS_TRANSLUCENT: usize = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionMesh {
    pub vertices: Vec<PackedVertex>,
    pub counts: [u32; 3],
    pub face_counts: [[u32; FACE_SLOTS]; 3],
    pub connectivity: Connectivity,
    pub tints: [u32; PALETTE_SIZE],
    pub bounds: [[i8; 3]; 2],
    /// The 1.8.9 block state (`(id << 4) | meta`) of each quad. Empty unless
    /// requested via [`Mesher::set_block_ids`], and always empty for 1.21.11.
    pub blocks: Vec<u16>,
}

pub const SECTION_BOUNDS: [[i8; 3]; 2] = [[0; 3], [16; 3]];

impl Default for SectionMesh {
    fn default() -> Self {
        Self {
            vertices: Vec::new(),
            counts: [0; 3],
            face_counts: [[0; FACE_SLOTS]; 3],
            connectivity: Connectivity::OPEN,
            tints: [WHITE_TINT; PALETTE_SIZE],
            bounds: SECTION_BOUNDS,
            blocks: Vec::new(),
        }
    }
}

impl SectionMesh {
    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    pub fn pass(&self, pass: usize) -> &[PackedVertex] {
        let start: u32 = self.counts[..pass].iter().sum();
        &self.vertices[start as usize..(start + self.counts[pass]) as usize]
    }

    pub fn opaque(&self) -> &[PackedVertex] {
        self.pass(PASS_OPAQUE)
    }

    pub fn cutout(&self) -> &[PackedVertex] {
        self.pass(PASS_CUTOUT)
    }

    pub fn translucent(&self) -> &[PackedVertex] {
        self.pass(PASS_TRANSLUCENT)
    }

    pub fn quad_count(&self) -> usize {
        self.vertices.len() / 4
    }

    pub fn used_tints(&self) -> &[u32] {
        let len = self
            .tints
            .iter()
            .rposition(|&tint| tint != WHITE_TINT)
            .map_or(1, |last| last + 1);
        &self.tints[..len]
    }
}

const fn pad_index(x: usize, y: usize, z: usize) -> usize {
    (y + 1) * PAD_LAYER + (z + 1) * PAD + (x + 1)
}

#[derive(Clone)]
pub struct SectionSnapshot {
    pub pos: SectionPos,
    around: [Option<Section>; 27],
    outside: u8,
    /// Light of the border cells that lie in sections that were never sent, when a block
    /// above them shades them (see `World::absent_section_sky`).
    shaded: Option<Box<[u8; PAD_VOLUME]>>,
    biomes: Box<[u8; BIOME_PAD * BIOME_PAD]>,
    pots: Vec<(u16, u8)>,
}

fn load_pots(out: &mut Vec<(u16, u8)>, world: &World, pos: SectionPos) {
    let size = SECTION_SIZE as i32;
    for (at, contents) in world.tiles.flower_pots() {
        let local = [
            at[0] - pos.x * size,
            at[1] - pos.y * size,
            at[2] - pos.z * size,
        ];
        if local.iter().all(|c| (0..size).contains(c)) {
            let cell = pad_index(local[0] as usize, local[1] as usize, local[2] as usize);
            out.push((cell as u16, contents));
        }
    }
}

pub fn snapshot_section(world: &World, pos: SectionPos) -> Option<SectionSnapshot> {
    world.section(pos).filter(|s| !s.is_empty())?;
    let around = std::array::from_fn(|slot| {
        let slot = slot as i32;
        world
            .section(SectionPos {
                x: pos.x + slot % 3 - 1,
                y: pos.y + slot / 9 - 1,
                z: pos.z + slot / 3 % 3 - 1,
            })
            .cloned()
    });
    let mut biomes = Box::new([mako_world::biome::PLAINS; BIOME_PAD * BIOME_PAD]);
    load_biomes(&mut biomes, world, pos);
    let mut pots = Vec::new();
    load_pots(&mut pots, world, pos);
    let shaded = shaded_border(world, pos, &around);
    Some(SectionSnapshot {
        pos,
        around,
        outside: world.default_sky_light() << 4,
        shaded,
        biomes,
        pots,
    })
}

/// The border cells inside absent sections, lit like the real client lights them. `None` when
/// every absent neighbour is open to the sky (the common case: the air above the terrain).
fn shaded_border(
    world: &World,
    pos: SectionPos,
    around: &[Option<Section>; 27],
) -> Option<Box<[u8; PAD_VOLUME]>> {
    if !world.has_sky_light() {
        return None;
    }
    let side = |a: usize| match a {
        0 => (0usize, SECTION_SIZE - 1),
        a if a > SECTION_SIZE => (2, 0),
        a => (1, a - 1),
    };
    let size = SECTION_SIZE as i32;
    let mut map: Option<Box<[u8; PAD_VOLUME]>> = None;
    for py in 0..PAD {
        for pz in 0..PAD {
            let border_row = py == 0 || py == PAD - 1 || pz == 0 || pz == PAD - 1;
            let step = if border_row { 1 } else { PAD - 1 };
            let (sy, _) = side(py);
            let (sz, _) = side(pz);
            for px in (0..PAD).step_by(step) {
                let (sx, _) = side(px);
                if around[sy * 9 + sz * 3 + sx].is_some() {
                    continue;
                }
                let at = [
                    pos.x * size + px as i32 - 1,
                    pos.y * size + py as i32 - 1,
                    pos.z * size + pz as i32 - 1,
                ];
                if let Some(level) = world.absent_section_sky(at[0], at[1], at[2])
                    && level != world.default_sky_light()
                {
                    let map = map.get_or_insert_with(|| {
                        Box::new([world.default_sky_light() << 4; PAD_VOLUME])
                    });
                    map[py * PAD_LAYER + pz * PAD + px] = level << 4;
                }
            }
        }
    }
    map
}

fn load_biomes(out: &mut [u8; BIOME_PAD * BIOME_PAD], world: &World, pos: SectionPos) {
    let mut around: [Option<&[u8; 256]>; 9] = [None; 9];
    for dz in -1..=1i32 {
        for dx in -1..=1i32 {
            around[((dz + 1) * 3 + dx + 1) as usize] = world
                .column(ColumnPos {
                    x: pos.x + dx,
                    z: pos.z + dz,
                })
                .and_then(|column| column.biomes.as_deref());
        }
    }
    let side = |a: usize| match a {
        0 => (0usize, SECTION_SIZE - 1),
        a if a > SECTION_SIZE => (2, 0),
        a => (1, a - 1),
    };
    for pz in 0..BIOME_PAD {
        let (cz, lz) = side(pz);
        for px in 0..BIOME_PAD {
            let (cx, lx) = side(px);
            if let Some(biomes) = around[cz * 3 + cx] {
                out[pz * BIOME_PAD + px] = biomes[lz * SECTION_SIZE + lx];
            }
        }
    }
}

fn load_padded(
    padded: &mut [BlockState; PAD_VOLUME],
    light: &mut [u8; PAD_VOLUME],
    around: &[Option<Section>; 27],
    outside: u8,
    shaded: Option<&[u8; PAD_VOLUME]>,
) {
    let Some(section) = &around[13] else {
        padded.fill(BlockState::AIR);
        light.fill(outside);
        return;
    };
    let blocks = section.blocks();
    for y in 0..SECTION_SIZE {
        for z in 0..SECTION_SIZE {
            let src = Section::index(0, y, z);
            let dst = pad_index(0, y, z);
            padded[dst..dst + SECTION_SIZE].copy_from_slice(&blocks[src..src + SECTION_SIZE]);
            let sky = section.sky_light().row(src);
            let block = section.block_light().row(src);
            for x in 0..SECTION_SIZE {
                light[dst + x] = sky[x] << 4 | block[x];
            }
        }
    }

    let side = |a: usize| match a {
        0 => (0usize, SECTION_SIZE - 1),
        a if a > SECTION_SIZE => (2, 0),
        a => (1, a - 1),
    };
    for py in 0..PAD {
        for pz in 0..PAD {
            let border_row = py == 0 || py == PAD - 1 || pz == 0 || pz == PAD - 1;
            let step = if border_row { 1 } else { PAD - 1 };
            let (sy, ly) = side(py);
            let (sz, lz) = side(pz);
            for px in (0..PAD).step_by(step) {
                let (sx, lx) = side(px);
                let i = py * PAD_LAYER + pz * PAD + px;
                match &around[sy * 9 + sz * 3 + sx] {
                    Some(sec) => {
                        let cell = Section::index(lx, ly, lz);
                        padded[i] = sec.blocks()[cell];
                        light[i] = sec.sky_light().get(cell) << 4 | sec.block_light().get(cell);
                    }
                    None => {
                        padded[i] = BlockState::AIR;
                        light[i] = shaded.map_or(outside, |map| map[i]);
                    }
                }
            }
        }
    }
}

pub struct Mesher {
    padded: Box<[BlockState; PAD_VOLUME]>,
    light: Box<[u8; PAD_VOLUME]>,
    lists: [[Vec<PackedVertex>; FACE_SLOTS]; 3],
    /// The block state of each quad in `lists`.
    blocks: Option<Box<[[Vec<u16>; FACE_SLOTS]; 3]>>,
    tables: &'static RenderTables,
    flags: &'static [u32],
    flood_stack: Vec<u16>,
    tinter: Tinter,
    settings: TerrainSettings,
    models: Option<&'static ModelSet>,
    pots: Vec<(u16, u8)>,
}

impl Default for Mesher {
    fn default() -> Self {
        Self::new()
    }
}

impl Mesher {
    pub fn new() -> Self {
        Self::with_settings(TerrainSettings::default())
    }

    pub fn with_settings(settings: TerrainSettings) -> Self {
        Self {
            padded: Box::new([BlockState::AIR; PAD_VOLUME]),
            light: Box::new([0; PAD_VOLUME]),
            lists: Default::default(),
            blocks: None,
            tables: render_tables(),
            flags: neighbour_flags(),
            flood_stack: Vec::new(),
            tinter: Tinter::new(),
            models: None,
            pots: Vec::new(),
            settings,
        }
    }

    pub fn with_biome_colors(mut self, colors: &'static BiomeColors) -> Self {
        self.tinter.colors = Some(colors);
        self
    }

    pub fn with_models(mut self, models: &'static ModelSet) -> Self {
        self.models = Some(models);
        self
    }

    /// Only packs reading the terrain block attribute need per-quad states.
    pub fn set_block_ids(&mut self, enabled: bool) {
        if enabled {
            self.blocks.get_or_insert_with(Box::default);
        } else {
            self.blocks = None;
        }
    }

    pub fn set_settings(&mut self, settings: TerrainSettings) {
        self.settings = settings;
    }

    pub fn mesh_section(&mut self, world: &World, pos: SectionPos) -> SectionMesh {
        match snapshot_section(world, pos) {
            Some(snap) => self.mesh_snapshot(&snap),
            None => SectionMesh::default(),
        }
    }

    pub fn mesh_snapshot(&mut self, snap: &SectionSnapshot) -> SectionMesh {
        load_padded(
            &mut self.padded,
            &mut self.light,
            &snap.around,
            snap.outside,
            snap.shaded.as_deref(),
        );
        self.tinter.begin(&snap.biomes, snap.pos);
        self.pots.clear();
        self.pots.extend_from_slice(&snap.pots);
        for list in self.lists.iter_mut().flatten() {
            list.clear();
        }
        let connectivity = self.connectivity();
        // Dispatch once per section, never per block or face. Temporarily split
        // off the scratch so the stock loop needs no dummy lists.
        if let Some(mut blocks) = self.blocks.take() {
            for list in blocks.iter_mut().flatten() {
                list.clear();
            }
            self.build::<true>(snap.pos, &mut blocks[..]);
            self.blocks = Some(blocks);
        } else {
            self.build::<false>(snap.pos, &mut []);
        }
        self.finish(connectivity)
    }

    fn connectivity(&mut self) -> Connectivity {
        let flags = self.flags;
        let fancy = self.settings.fancy;
        let mut rows = [0u16; 256];
        let mut open_cells = 0;
        for y in 0..SECTION_SIZE {
            for z in 0..SECTION_SIZE {
                let base = pad_index(0, y, z);
                let mut row = 0u16;
                for (x, state) in self.padded[base..base + SECTION_SIZE].iter().enumerate() {
                    let f = flags[usize::from(state.0)];
                    let occludes = f & FLAG_OCCLUDES != 0 || (!fancy && f & FLAG_LEAVES != 0);
                    if state.0 < 16 || !occludes {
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

    fn build<const BLOCK_IDS: bool>(
        &mut self,
        section: SectionPos,
        blocks: &mut [[Vec<u16>; FACE_SLOTS]],
    ) {
        let tables = self.tables;
        let flags = self.flags;
        let settings = self.settings;
        let cells = Cells {
            padded: &self.padded,
            light: &self.light,
            flags,
        };
        let padded = cells.padded;
        let models = self.models.or_else(block_models::installed);
        let lists = &mut self.lists;
        let pots = &self.pots;
        let tinter = &mut self.tinter;
        for y in 0..SECTION_SIZE {
            for z in 0..SECTION_SIZE {
                let row = pad_index(0, y, z);
                for x in 0..SECTION_SIZE {
                    let i = row + x;
                    let state = padded[i];
                    if state.0 < 16 {
                        continue;
                    }
                    let info = tables.state(state);
                    if info.kind == RenderKind::Unsupported {
                        if let Some(set) = models {
                            let neighbour = |dx: i32, dy: i32, dz: i32| {
                                padded[i.wrapping_add_signed(cell_offset(dx, dy, dz))]
                            };
                            let world_pos = [
                                section.x * SECTION_SIZE as i32 + x as i32,
                                section.y * SECTION_SIZE as i32 + y as i32,
                                section.z * SECTION_SIZE as i32 + z as i32,
                            ];
                            let model = set.resolve(state, world_pos, neighbour, || {
                                pots.iter()
                                    .find(|(cell, _)| usize::from(*cell) == i)
                                    .map_or(0, |(_, contents)| *contents)
                            });
                            if let Some(model) = model {
                                let pass = if model.translucent {
                                    PASS_TRANSLUCENT
                                } else {
                                    PASS_CUTOUT
                                };
                                let ctx = ModelContext {
                                    cells: &cells,
                                    flags,
                                    fancy: settings.fancy,
                                    // Light sources take the flat light path in vanilla.
                                    smooth: if light_tables().emission(state) == 0 {
                                        settings.smooth_lighting
                                    } else {
                                        0
                                    },
                                };
                                let origin = [x as u32, y as u32, z as u32];
                                emit_model(
                                    &mut lists[pass][FACE_CROSS as usize],
                                    set,
                                    model,
                                    &ctx,
                                    i,
                                    origin,
                                    (tinter, model_state::dynamic_tint(state)),
                                );
                                if BLOCK_IDS {
                                    name_quads(&mut blocks[pass], &lists[pass], FACE_CROSS, state);
                                }
                            }
                        }
                        continue;
                    }
                    let state_flags = flags[usize::from(state.0)];
                    let fast_leaves = !settings.fancy && state_flags & FLAG_LEAVES != 0;
                    let pass = match info.kind {
                        RenderKind::Solid => PASS_OPAQUE,
                        RenderKind::Cutout if fast_leaves => PASS_OPAQUE,
                        RenderKind::Cutout | RenderKind::Cross => PASS_CUTOUT,
                        RenderKind::Translucent => PASS_TRANSLUCENT,
                        RenderKind::Air | RenderKind::Unsupported => continue,
                    };
                    let origin = [x as u32, y as u32, z as u32];
                    let lists = &mut lists[pass];
                    if info.kind == RenderKind::Cross {
                        let (tile, kind) = cross_look(tables, padded, i, info);
                        let tint = tinter.slot(kind, origin);
                        let offset = if has_plant_offset(state.0 >> 4) {
                            plant_offset(
                                section.x * SECTION_SIZE as i32 + x as i32,
                                section.z * SECTION_SIZE as i32 + z as i32,
                            )
                        } else {
                            [0, 0]
                        };
                        emit_cross(
                            (tile, tint),
                            origin,
                            offset,
                            VertexLight::flat(cells.cell_light(i)),
                            &mut lists[FACE_CROSS as usize],
                        );
                        if BLOCK_IDS {
                            name_quads(&mut blocks[pass], lists, FACE_CROSS, state);
                        }
                        continue;
                    }
                    let top_rotation =
                        if settings.alternate_blocks && state_flags & FLAG_ROTATE_TOP != 0 {
                            let wx = section.x * SECTION_SIZE as i32 + x as i32;
                            let wy = section.y * SECTION_SIZE as i32 + y as i32;
                            let wz = section.z * SECTION_SIZE as i32 + z as i32;
                            variant_rotation(wx, wy, wz)
                        } else {
                            0
                        };
                    let (tops, flow) = if info.liquid {
                        (
                            liquid_heights(tables, padded, i, info.group),
                            flow::flow_vector(|dx, dy, dz| {
                                padded[i.wrapping_add_signed(cell_offset(dx, dy, dz))]
                            }),
                        )
                    } else {
                        ([[FULL; 2]; 2], (0, 0))
                    };
                    let liquid_top_visible =
                        info.liquid && tops.iter().flatten().any(|&height| height < FULL);
                    for (face, offset) in FACE_OFFSETS.iter().enumerate() {
                        let n = i.wrapping_add_signed(*offset);
                        let neighbour = padded[n];
                        let mut shared_leaf_face = false;
                        if neighbour.0 >= 16 {
                            let nf = flags[usize::from(neighbour.0)];
                            let neighbour_occludes = nf & FLAG_OCCLUDES != 0
                                || (!settings.fancy && nf & FLAG_LEAVES != 0);
                            if (neighbour_occludes && !(face == 0 && liquid_top_visible))
                                || (info.group != 0 && u32::from(info.group) == nf >> GROUP_SHIFT)
                            {
                                continue;
                            }
                            // Fancy leaves keep the faces between two leaf blocks, but both blocks
                            // would draw one on the same plane. The cutout pass draws both sides,
                            // so the two copies fight over depth and flicker as the camera moves.
                            // Draw the shared face once (from the lower block) and always draw it.
                            if state_flags & FLAG_LEAVES != 0 && nf & FLAG_LEAVES != 0 {
                                if !POSITIVE_FACES[face] {
                                    continue;
                                }
                                shared_leaf_face = true;
                            }
                        }
                        let lights = cells.face_lights(n, face, settings.smooth_lighting);
                        let rotation = if face == 0 { top_rotation } else { 0 };
                        let tint = tinter.slot(info.tint[face], origin);
                        if face == 0 && flow != (0, 0) {
                            emit_flowing_top(
                                &mut lists[FACE_CROSS as usize],
                                info,
                                origin,
                                &tops,
                                &lights,
                                (tint, flow::flow_angle(flow)),
                            );
                            if BLOCK_IDS {
                                name_quads(&mut blocks[pass], lists, FACE_CROSS, state);
                            }
                            continue;
                        }
                        let slot = if shared_leaf_face {
                            FACE_CROSS as usize
                        } else {
                            face_slot(face, &tops)
                        };
                        emit_face(
                            &mut lists[slot],
                            info,
                            face,
                            origin,
                            &tops,
                            &lights,
                            (rotation, tint),
                        );
                        if BLOCK_IDS {
                            name_quads(&mut blocks[pass], lists, slot as u32, state);
                        }
                    }
                }
            }
        }
    }

    fn finish(&self, connectivity: Connectivity) -> SectionMesh {
        let Some((vertices, counts, face_counts)) = pack_lists(&self.lists) else {
            return SectionMesh {
                connectivity,
                ..SectionMesh::default()
            };
        };
        SectionMesh {
            bounds: vertex_bounds(&vertices),
            vertices,
            counts,
            face_counts,
            connectivity,
            tints: self.tinter.palette,
            blocks: self.blocks.as_deref().map_or_else(Vec::new, pack_blocks),
        }
    }
}

/// Notes that the quads added to a list since the last call are from `state`.
fn name_quads(
    blocks: &mut [Vec<u16>; FACE_SLOTS],
    lists: &[Vec<PackedVertex>; FACE_SLOTS],
    slot: u32,
    state: BlockState,
) {
    let slot = slot as usize;
    blocks[slot].resize(lists[slot].len() / 4, state.0);
}

/// In the order of [`pack_lists`].
fn pack_blocks(blocks: &[[Vec<u16>; FACE_SLOTS]; 3]) -> Vec<u16> {
    let mut packed = Vec::with_capacity(blocks.iter().flatten().map(Vec::len).sum());
    for (blocks, order) in blocks.iter().zip(PASS_SLOT_ORDER) {
        for slot in order {
            packed.extend_from_slice(&blocks[slot]);
        }
    }
    packed
}

pub(crate) type PackedLists = (Vec<PackedVertex>, [u32; 3], [[u32; FACE_SLOTS]; 3]);

pub(crate) fn pack_lists(lists: &[[Vec<PackedVertex>; FACE_SLOTS]; 3]) -> Option<PackedLists> {
    let mut counts = [0u32; 3];
    let mut face_counts = [[0u32; FACE_SLOTS]; 3];
    let mut total = 0;
    for (pass, lists) in lists.iter().enumerate() {
        for (position, &slot) in PASS_SLOT_ORDER[pass].iter().enumerate() {
            let len = lists[slot].len();
            face_counts[pass][position] = len as u32;
            counts[pass] += len as u32;
            total += len;
        }
    }
    if total == 0 {
        return None;
    }
    let mut vertices = Vec::with_capacity(total);
    for (lists, order) in lists.iter().zip(PASS_SLOT_ORDER) {
        for slot in order {
            vertices.extend_from_slice(&lists[slot]);
        }
    }
    Some((vertices, counts, face_counts))
}

pub(crate) fn vertex_bounds(vertices: &[PackedVertex]) -> [[i8; 3]; 2] {
    if vertices.is_empty() {
        return SECTION_BOUNDS;
    }
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    for v in vertices {
        let p = if v.is_model() {
            v.model_position()
        } else {
            v.local_position()
        };
        for ((lo, hi), p) in lo.iter_mut().zip(&mut hi).zip(p) {
            *lo = lo.min(p);
            *hi = hi.max(p);
        }
    }
    [lo.map(|v| v.floor() as i8), hi.map(|v| v.ceil() as i8)]
}

fn face_slot(face: usize, tops: &[[u32; 2]; 2]) -> usize {
    if face == 0 && tops.iter().flatten().any(|h| *h != tops[0][0]) {
        FACE_CROSS as usize
    } else {
        face
    }
}

fn emit_face(
    list: &mut Vec<PackedVertex>,
    info: &StateRender,
    face: usize,
    origin: [u32; 3],
    tops: &[[u32; 2]; 2],
    lights: &[VertexLight; 4],
    (rotation, tint): (u32, u32),
) {
    let tile = u32::from(info.tex[face]);
    let overlay = u32::from(info.overlay[face]);
    for (corner, c) in FACE_CORNERS[face].iter().enumerate() {
        let light = lights[corner];
        list.push(PackedVertex::pack(VertexFields {
            x: (origin[0] + c[0]) * FULL,
            y: origin[1] * FULL + c[1] * tops[c[0] as usize][c[2] as usize],
            z: (origin[2] + c[2]) * FULL,
            corner: corner as u32,
            face: face as u32,
            tile,
            overlay,
            tint,
            rotation,
            sky: light.sky,
            block: light.block,
            ao: light.ao,
        }));
    }
}

fn cell_offset(dx: i32, dy: i32, dz: i32) -> isize {
    dx as isize + dz as isize * PAD as isize + dy as isize * PAD_LAYER as isize
}

fn emit_flowing_top(
    list: &mut Vec<PackedVertex>,
    info: &StateRender,
    origin: [u32; 3],
    tops: &[[u32; 2]; 2],
    lights: &[VertexLight; 4],
    (tint, angle): (u32, f32),
) {
    let (sin, cos) = angle.sin_cos();
    for (corner, c) in FACE_CORNERS[0].iter().enumerate() {
        let ox = if c[0] == 0 { -1.0 } else { 1.0 };
        let oz = if c[2] == 0 { -1.0 } else { 1.0 };
        let light = lights[corner];
        list.push(PackedVertex::pack_model(ModelVertexFields {
            x: (origin[0] + c[0]) * MODEL_UNITS + MODEL_BIAS,
            y: origin[1] * MODEL_UNITS
                + tops[c[0] as usize][c[2] as usize] * (MODEL_UNITS / FULL)
                + MODEL_BIAS,
            z: (origin[2] + c[2]) * MODEL_UNITS + MODEL_BIAS,
            u: u32::from(block_models::quantise_uv(8.0 + 4.0 * (ox * cos + oz * sin))),
            v: u32::from(block_models::quantise_uv(8.0 + 4.0 * (oz * cos - ox * sin))),
            tile: u32::from(info.tex[2]),
            tint,
            shade: 0,
            sky: light.sky,
            block: light.block,
            ao: light.ao,
        }));
    }
}

const LIQUID_WEIGHT: f32 = 10.0;

fn liquid_depth(meta: u8) -> f32 {
    let level = if meta >= 8 { 0 } else { meta };
    f32::from(level + 1) / 9.0
}

fn liquid_corner(
    tables: &RenderTables,
    padded: &[BlockState; PAD_VOLUME],
    cells: [usize; 4],
    group: u16,
) -> u32 {
    let mut depth = 0.0;
    let mut weight = 0.0;
    for cell in cells {
        let state = padded[cell];
        let info = tables.state(state);
        if info.group == group {
            if tables.state(padded[cell + PAD_LAYER]).group == group {
                return FULL;
            }
            let meta = state.meta();
            let w = if meta == 0 || meta >= 8 {
                LIQUID_WEIGHT
            } else {
                1.0
            };
            depth += liquid_depth(meta) * w;
            weight += w;
        } else if !info.occludes {
            depth += 1.0;
            weight += 1.0;
        }
    }
    if weight == 0.0 {
        return FULL;
    }
    ((1.0 - depth / weight) * FULL as f32).round() as u32
}

fn liquid_heights(
    tables: &RenderTables,
    padded: &[BlockState; PAD_VOLUME],
    i: usize,
    group: u16,
) -> [[u32; 2]; 2] {
    let at = |dx: isize, dz: isize| i.wrapping_add_signed(dx + dz * PAD as isize);
    let mut out = [[FULL; 2]; 2];
    for (cx, column) in out.iter_mut().enumerate() {
        for (cz, height) in column.iter_mut().enumerate() {
            let x = if cx == 0 { -1 } else { 1 };
            let z = if cz == 0 { -1 } else { 1 };
            *height = liquid_corner(
                tables,
                padded,
                [at(0, 0), at(x, 0), at(0, z), at(x, z)],
                group,
            );
        }
    }
    out
}

/// True when all four corners of the quad lie on the block boundary the face looks at.
fn quad_flush(corners: &[[u16; 3]; 4], face: usize) -> bool {
    let axis = FACE_NORMAL_AXIS[face];
    let edge = if POSITIVE_FACES[face] {
        MODEL_BIAS + MODEL_UNITS
    } else {
        MODEL_BIAS
    };
    corners.iter().all(|c| u32::from(c[axis]) == edge)
}

const FACE_NORMAL_AXIS: [usize; 6] = [1, 1, 2, 2, 0, 0];

/// Bilinear mix of the four corner lights of a face at the position of a model vertex inside the block
/// face. Ambient occlusion comes out in tenths (the shader scales model vertices by 0.1 per step).
fn interpolate_light(lights: &[VertexLight; 4], face: usize, corner: &[u16; 3]) -> VertexLight {
    let [t1, t2] = FACE_AXES[face];
    let unit = |axis: usize| {
        ((i32::from(corner[axis]) - MODEL_BIAS as i32) as f32 / MODEL_UNITS as f32).clamp(0.0, 1.0)
    };
    let (u, v) = (unit(t1), unit(t2));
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
        ao: ((ao * 2.0).round() as u32).min(7),
    }
}

struct ModelContext<'a> {
    cells: &'a Cells<'a>,
    flags: &'a [u32],
    fancy: bool,
    smooth: u8,
}

const FACE_AXES: [[usize; 2]; 6] = [[0, 2], [0, 2], [0, 1], [0, 1], [1, 2], [1, 2]];

fn emit_model(
    list: &mut Vec<PackedVertex>,
    set: &ModelSet,
    model: &Model,
    ctx: &ModelContext,
    i: usize,
    origin: [u32; 3],
    (tinter, dynamic): (&mut Tinter, Option<[u8; 3]>),
) {
    let mut tints = [None; tint::COUNT];
    let mut cached: [Option<[VertexLight; 4]>; 12] = [None; 12];
    let smooth_on = model.ambient_occlusion && ctx.smooth > 0;
    let base = origin.map(|o| o * MODEL_UNITS);
    for quad in set.quads(model) {
        let cull = usize::from(quad.cull);
        if cull < 6 {
            let n = i.wrapping_add_signed(FACE_OFFSETS[cull]);
            let state = ctx.cells.padded[n];
            if state.0 >= 16 {
                let nf = ctx.flags[usize::from(state.0)];
                if nf & FLAG_OCCLUDES != 0 || (!ctx.fancy && nf & FLAG_LEAVES != 0) {
                    continue;
                }
            }
        }
        // Light like the vanilla block model renderer: a quad that lies on the block boundary takes the
        // cell it faces, every other quad the cell of its own block.
        let face = usize::from(quad.normal).min(5);
        let flush = quad_flush(&quad.corners, face);
        let light_cell = if flush {
            i.wrapping_add_signed(FACE_OFFSETS[face])
        } else {
            i
        };
        let smooth = smooth_on.then(|| {
            *cached[face * 2 + usize::from(flush)]
                .get_or_insert_with(|| ctx.cells.face_lights(light_cell, face, ctx.smooth))
        });
        let flat = VertexLight::flat(ctx.cells.cell_light(light_cell));
        let kind = usize::from(quad.tint) & (tint::COUNT - 1);
        let slot = *tints[kind].get_or_insert_with(|| match dynamic {
            Some(color) if kind == usize::from(tint::DYNAMIC) => tinter.intern(pack_rgb(color)),
            _ => tinter.slot(kind as u8, origin),
        });
        for (corner, uv) in quad.corners.iter().zip(&quad.uvs) {
            let light = match smooth {
                Some(lights) => interpolate_light(&lights, face, corner),
                None => flat,
            };
            list.push(PackedVertex::pack_model(ModelVertexFields {
                x: base[0] + u32::from(corner[0]),
                y: base[1] + u32::from(corner[1]),
                z: base[2] + u32::from(corner[2]),
                u: u32::from(uv[0]),
                v: u32::from(uv[1]),
                tile: u32::from(quad.tile),
                tint: slot,
                shade: u32::from(quad.shade),
                sky: light.sky,
                block: light.block,
                ao: light.ao,
            }));
        }
    }
}

fn cross_look(
    tables: &RenderTables,
    padded: &[BlockState; PAD_VOLUME],
    i: usize,
    info: &StateRender,
) -> (u16, u8) {
    if info.top_half {
        tables.double_plant_top(padded[i - PAD_LAYER].meta() & 7)
    } else {
        (info.tex[0], info.tint[0])
    }
}

/// Flowers, tall grass, ferns and double plants sit at a random sideways spot inside their block
/// column in 1.8.9 (measured side by side on red and yellow flowers; vertical Y jitter is not
/// modelled).
fn has_plant_offset(id: u16) -> bool {
    matches!(id, 31 | 37 | 38 | 175)
}

/// The sideways shift of a plant at a block column in 1/16 blocks: two 4 bit values of a hash of the column,
/// each spread over -1/4 to +1/4 block. Fitted to the positions the real client draws (96 flowers at two
/// heights agree with it to 0.04 block, and the height plays no part).
fn plant_offset(x: i32, z: i32) -> [i32; 2] {
    let mut h = i64::from(x.wrapping_mul(3_129_871)) ^ i64::from(z).wrapping_mul(116_129_781);
    h = h
        .wrapping_mul(h)
        .wrapping_mul(42_317_861)
        .wrapping_add(h.wrapping_mul(11));
    let spread = |bits: i64| (((bits & 15) as f32 / 15.0 - 0.5) * 8.0).round() as i32;
    [spread(h >> 16), spread(h >> 24)]
}

fn emit_cross(
    (tile, tint): (u16, u32),
    origin: [u32; 3],
    offset: [i32; 2],
    light: VertexLight,
    list: &mut Vec<PackedVertex>,
) {
    // The shader takes one block (16 units) off the cross positions, so an offset block at the section edge
    // never goes below zero.
    for quad in &CROSS_QUADS {
        for (corner, c) in quad.iter().enumerate() {
            list.push(PackedVertex::pack(VertexFields {
                x: (origin[0] * FULL + FULL + c[0]).saturating_add_signed(offset[0]),
                y: origin[1] * FULL + c[1] * FULL,
                z: (origin[2] * FULL + FULL + c[2]).saturating_add_signed(offset[1]),
                corner: corner as u32,
                face: FACE_CROSS,
                tile: u32::from(tile),
                overlay: 0,
                tint,
                rotation: 0,
                sky: light.sky,
                block: light.block,
                ao: light.ao,
            }));
        }
    }
}

pub fn mesh_sections(world: &World, positions: &[SectionPos]) -> Vec<(SectionPos, SectionMesh)> {
    mesh_sections_with(world, positions, TerrainSettings::default())
}

/// Like [`mesh_sections`] with the player's terrain settings: a section rebuilt on the spot
/// after a block change must look like the ones the mesh queue builds, or the edited area
/// jumps between two looks.
pub fn mesh_sections_with(
    world: &World,
    positions: &[SectionPos],
    settings: TerrainSettings,
) -> Vec<(SectionPos, SectionMesh)> {
    mesh_sections_with_block_ids(world, positions, settings, false)
}

/// Like [`mesh_sections_with`], optionally providing the pack's terrain attribute.
pub fn mesh_sections_with_block_ids(
    world: &World,
    positions: &[SectionPos],
    settings: TerrainSettings,
    block_ids: bool,
) -> Vec<(SectionPos, SectionMesh)> {
    positions
        .par_iter()
        .map_init(
            || {
                let mut mesher = Mesher::with_settings(settings);
                mesher.set_block_ids(block_ids);
                mesher
            },
            |mesher, &pos| (pos, mesher.mesh_section(world, pos)),
        )
        .collect()
}

pub fn sections_affected_by(x: i32, y: i32, z: i32, out: &mut Vec<SectionPos>) {
    mako_world::light::affected_sections(x, y, z, out);
}

#[cfg(test)]
mod tests {
    use mako_world::{Column, ColumnPos};

    use super::*;
    use crate::vertex::{VertexFields, corner_uv};
    use crate::visibility::layout_position;

    const STONE: BlockState = BlockState::new(1, 0);
    const LAVA: BlockState = BlockState::new(10, 0);
    const GLASS: BlockState = BlockState::new(20, 0);
    const LEAVES: BlockState = BlockState::new(18, 0);
    const WATER: BlockState = BlockState::new(9, 0);
    const GRASS: BlockState = BlockState::new(2, 0);
    const POPPY: BlockState = BlockState::new(38, 0);

    fn world() -> World {
        let mut w = World::new();
        for x in -1..=1 {
            for z in -1..=1 {
                w.insert_column(ColumnPos { x, z }, Column::empty());
            }
        }
        w
    }

    fn mesh(w: &World, x: i32, y: i32, z: i32) -> SectionMesh {
        Mesher::new().mesh_section(w, SectionPos { x, y, z })
    }

    fn mesh_with(w: &World, x: i32, y: i32, z: i32, settings: TerrainSettings) -> SectionMesh {
        Mesher::with_settings(settings).mesh_section(w, SectionPos { x, y, z })
    }

    fn fields(m: &SectionMesh) -> Vec<VertexFields> {
        m.vertices.iter().map(|v| v.unpack()).collect()
    }

    #[test]
    fn empty_and_missing_sections_give_empty_mesh() {
        let w = world();
        assert!(mesh(&w, 0, 0, 0).is_empty());
        assert!(mesh(&w, 5, 5, 5).is_empty());
    }

    #[test]
    fn every_quad_knows_its_block() {
        let mut w = world();
        let stone = BlockState::new(1, 0);
        let water = BlockState::new(9, 0);
        let flower = BlockState::new(37, 0);
        w.set_block(1, 1, 1, stone);
        w.set_block(5, 1, 5, water);
        w.set_block(9, 1, 9, flower);
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let mut mesher = Mesher::new();
        let stock = mesher.mesh_section(&w, pos);
        assert_eq!(stock.blocks.capacity(), 0);
        assert!(mesher.blocks.is_none());
        mesher.set_block_ids(true);
        let mut m = mesher.mesh_section(&w, pos);
        assert_eq!(m.blocks.len(), m.quad_count());
        let [opaque, cutout, _] = m.counts.map(|count| count as usize / 4);
        assert!(m.blocks[..opaque].iter().all(|b| *b == stone.0));
        assert!(
            m.blocks[opaque..opaque + cutout]
                .iter()
                .all(|b| *b == flower.0)
        );
        assert!(m.blocks[opaque + cutout..].iter().all(|b| *b == water.0));
        assert_eq!((opaque, cutout, m.blocks.len()), (6, 2, 14));
        assert_eq!(
            mesh_sections_with_block_ids(&w, &[pos], TerrainSettings::default(), true)[0].1,
            m
        );
        m.blocks.clear();
        assert_eq!(stock, m);
        mesher.set_block_ids(false);
        assert!(mesher.blocks.is_none());
        assert_eq!(stock, mesher.mesh_section(&w, pos));
    }

    #[test]
    fn lone_block_has_six_faces() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.quad_count(), 6);
        assert_eq!(m.counts, [24, 0, 0]);
        assert_eq!(m.bounds, [[3, 3, 3], [4, 4, 4]]);
    }

    #[test]
    fn bounds_hold_every_vertex_including_models() {
        let mut w = world();
        w.set_block(2, 5, 9, STONE);
        w.set_block(12, 1, 4, POPPY);
        w.set_block(7, 14, 0, BlockState::new(50, 5));
        let m = mesh(&w, 0, 0, 0);
        assert!(m.bounds[0].iter().zip(&m.bounds[1]).all(|(lo, hi)| lo < hi));
        for v in &m.vertices {
            let p = if v.is_model() {
                v.model_position()
            } else {
                v.local_position()
            };
            for ((lo, hi), p) in m.bounds[0].iter().zip(&m.bounds[1]).zip(p) {
                assert!(f32::from(*lo) <= p && p <= f32::from(*hi));
            }
        }
        assert_eq!(mesh(&world(), 0, 0, 0).bounds, SECTION_BOUNDS);
    }

    #[test]
    fn plant_bounds_follow_the_drawn_position() {
        let mut w = world();
        w.set_block(0, 0, 0, BlockState::new(32, 0));
        w.set_block(15, 0, 15, BlockState::new(32, 0));
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.counts, [0, 16, 0]);
        assert_eq!(m.bounds, [[0, 0, 0], [16, 1, 16]]);

        let mut w = world();
        for x in 0..16 {
            for z in 0..16 {
                w.set_block(x, 0, z, POPPY);
            }
        }
        assert_eq!(mesh(&w, 0, 0, 0).bounds, [[-1, 0, -1], [17, 1, 17]]);
    }

    #[test]
    fn two_solid_blocks_share_no_inner_faces() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.set_block(4, 3, 3, STONE);
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.quad_count(), 10);
        for f in fields(&m) {
            if f.face == 4 {
                assert_eq!(f.x, 5 * 16);
            }
            if f.face == 5 {
                assert_eq!(f.x, 3 * 16);
            }
        }
    }

    #[test]
    fn glass_glass_is_culled_but_leaves_share_one_face() {
        let mut w = world();
        w.set_block(3, 3, 3, GLASS);
        w.set_block(4, 3, 3, GLASS);
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.quad_count(), 10);
        assert_eq!(m.counts, [0, 40, 0]);

        let mut w = world();
        w.set_block(3, 3, 3, LEAVES);
        w.set_block(4, 3, 3, LEAVES);
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 11);
    }

    #[test]
    fn different_stained_glass_is_not_culled() {
        let mut w = world();
        w.set_block(3, 3, 3, BlockState::new(95, 1));
        w.set_block(4, 3, 3, BlockState::new(95, 2));
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 12);
        w.set_block(4, 3, 3, BlockState::new(95, 1));
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 10);
    }

    #[test]
    fn solid_next_to_glass_still_draws_its_face() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.set_block(4, 3, 3, GLASS);
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.counts, [24, 20, 0]);
    }

    #[test]
    fn faces_are_culled_across_section_borders() {
        let mut w = world();
        w.set_block(15, 3, 3, STONE);
        w.set_block(16, 3, 3, STONE);
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 5);
        assert_eq!(mesh(&w, 1, 0, 0).quad_count(), 5);

        w.set_block(5, 15, 5, STONE);
        w.set_block(5, 16, 5, STONE);
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 5 + 5);
        assert_eq!(mesh(&w, 0, 1, 0).quad_count(), 5);

        w.set_block(7, 7, 0, STONE);
        w.set_block(7, 7, -1, STONE);
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 5 + 5 + 5);
        assert_eq!(mesh(&w, 0, 0, -1).quad_count(), 5);
    }

    #[test]
    fn border_without_neighbour_section_is_open() {
        let mut w = world();
        w.set_block(0, 0, 0, STONE);
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 6);
    }

    #[test]
    fn mesher_reuse_does_not_leak_state() {
        let mut w = world();
        w.set_block(15, 3, 3, STONE);
        w.set_block(16, 3, 3, STONE);
        let mut m = Mesher::new();
        let a = m.mesh_section(&w, SectionPos { x: 0, y: 0, z: 0 });
        let b = m.mesh_section(&w, SectionPos { x: 1, y: 0, z: 0 });
        let c = m.mesh_section(&w, SectionPos { x: 0, y: 0, z: 0 });
        assert_eq!(a, c);
        assert_eq!(b.quad_count(), 5);
    }

    #[test]
    fn passes_are_separated() {
        let mut w = world();
        w.set_block(1, 1, 1, STONE);
        w.set_block(3, 1, 1, LEAVES);
        w.set_block(5, 1, 1, WATER);
        w.set_block(7, 1, 1, POPPY);
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.counts, [24, 24 + 8, 24]);
        assert_eq!(m.opaque().len(), 24);
        assert_eq!(m.cutout().len(), 32);
        assert_eq!(m.translucent().len(), 24);
    }

    #[test]
    fn cross_block_is_two_crossed_quads() {
        let mut w = world();
        w.set_block(2, 2, 2, POPPY);
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.counts, [0, 8, 0]);
        let f = fields(&m);
        assert!(f.iter().all(|v| v.face == FACE_CROSS));
        let xs: Vec<u32> = f.iter().map(|v| v.x).collect();
        assert!(
            xs.iter()
                .all(|&x| (3 * 16 + 1 - 4..=3 * 16 + 15 + 4).contains(&x))
        );
        assert_ne!(f[0].x, f[2].x);
        assert_eq!(f[0].z, f[1].z);
    }

    #[test]
    fn flowers_sit_at_a_column_dependent_spot_within_a_quarter_block() {
        let mut spots = std::collections::HashSet::new();
        for x in -20..20 {
            for z in -20..20 {
                let [dx, dz] = plant_offset(x, z);
                assert!((-4..=4).contains(&dx) && (-4..=4).contains(&dz));
                spots.insert((dx, dz));
            }
        }
        assert!(spots.len() > 60);
        assert_eq!(plant_offset(5, 7), plant_offset(5, 7));
        assert!(
            has_plant_offset(31)
                && has_plant_offset(37)
                && has_plant_offset(38)
                && has_plant_offset(175)
                && !has_plant_offset(1)
        );
    }

    #[test]
    fn cross_does_not_hide_neighbours() {
        let mut w = world();
        w.set_block(2, 2, 2, STONE);
        w.set_block(2, 3, 2, POPPY);
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.counts, [24, 8, 0]);
    }

    #[test]
    fn water_top_height_follows_the_level_and_the_neighbours() {
        let mut w = world();
        for x in 1..=3 {
            for z in 1..=3 {
                w.set_block(x, 2, z, WATER);
            }
        }
        let m = mesh(&w, 0, 0, 0);
        let max_y = fields(&m).iter().map(|f| f.y).max().unwrap();
        assert_eq!(max_y, 2 * 16 + 14);
        let tops: Vec<_> = fields(&m).into_iter().filter(|f| f.face == 0).collect();
        assert_eq!(tops.len(), 9 * 4);
        let (flat, uneven): (Vec<_>, Vec<_>) = tops
            .chunks(4)
            .partition(|quad| quad.iter().all(|f| f.y == quad[0].y));
        assert_eq!(flat.len(), 1);
        assert!(flat[0].iter().all(|f| f.y == 2 * 16 + 14));
        assert_eq!(uneven.len(), 8);
        assert!(
            uneven
                .iter()
                .all(|quad| quad.iter().any(|f| f.y < 2 * 16 + 14))
        );
        assert_eq!(
            m.face_counts[PASS_TRANSLUCENT][layout_position(PASS_TRANSLUCENT, FACE_CROSS as usize)],
            8 * 4
        );

        let mut lone = world();
        lone.set_block(2, 2, 2, WATER);
        let corner_y: Vec<_> = fields(&mesh(&lone, 0, 0, 0))
            .into_iter()
            .filter(|f| f.face == 0)
            .map(|f| f.y)
            .collect();
        assert_eq!(corner_y.len(), 4);
        assert!(corner_y.iter().all(|y| *y < 2 * 16 + 14 && *y > 2 * 16 + 8));

        let mut flowing = world();
        flowing.set_block(2, 2, 2, BlockState::new(8, 3));
        flowing.set_block(3, 2, 2, BlockState::new(8, 5));
        let mixed = mesh(&flowing, 0, 0, 0);
        let heights: std::collections::BTreeSet<_> = mixed
            .vertices
            .iter()
            .filter(|v| v.is_model())
            .map(|v| v.unpack_model().y)
            .collect();
        assert!(heights.len() >= 2);
    }

    #[test]
    fn an_uneven_still_water_top_is_drawn_in_its_own_block() {
        let mut w = world();
        for x in 1..=3 {
            for z in 1..=3 {
                w.set_block(x, 1, z, STONE);
                w.set_block(x, 2, z, STONE);
            }
        }
        w.set_block(2, 2, 2, WATER);
        w.set_block(3, 2, 3, BlockState::AIR);
        let m = mesh(&w, 0, 0, 0);
        assert!(m.translucent().iter().all(|v| !v.is_model()));
        let top: Vec<_> = m.translucent().iter().map(|v| v.unpack()).collect();
        assert_eq!(top.len(), 4);
        assert!(top.iter().any(|v| v.y != top[0].y));
        assert_eq!(
            m.face_counts[PASS_TRANSLUCENT][layout_position(PASS_TRANSLUCENT, FACE_CROSS as usize)],
            4
        );
        let drawn: std::collections::BTreeSet<_> = top
            .iter()
            .map(|v| {
                let bias = if v.face == FACE_CROSS { FULL } else { 0 };
                (v.x - bias, v.z - bias)
            })
            .collect();
        let cell = [2 * FULL, 3 * FULL];
        assert_eq!(
            drawn,
            cell.iter()
                .flat_map(|&x| cell.map(|z| (x, z)))
                .collect::<std::collections::BTreeSet<_>>()
        );
    }

    #[test]
    fn liquid_surface_remains_visible_beneath_a_solid_block() {
        for liquid in [WATER, LAVA] {
            let mut w = world();
            w.set_block(2, 2, 2, liquid);
            w.set_block(2, 3, 2, STONE);

            let top: Vec<_> = fields(&mesh(&w, 0, 0, 0))
                .into_iter()
                .filter(|vertex| {
                    vertex.face == 0
                        && (2 * 16..=3 * 16).contains(&vertex.x)
                        && (2 * 16..=3 * 16).contains(&vertex.z)
                        && vertex.y < 3 * 16
                })
                .collect();

            assert_eq!(top.len(), 4);
        }
    }

    #[test]
    fn flowing_water_top_is_a_model_quad_with_the_flow_tile_and_rotated_uv() {
        let tables = render_tables();
        let flow_tile = u32::from(tables.texture_id("water_flow").unwrap());
        let still_tile = u32::from(tables.texture_id("water_still").unwrap());

        let mut still = world();
        still.set_block(2, 2, 2, WATER);
        let m = mesh(&still, 0, 0, 0);
        assert!(m.vertices.iter().all(|v| !v.is_model()));
        let f = fields(&m);
        assert!(f.iter().any(|f| f.face == 0 && f.tile == still_tile));
        assert!(
            f.iter()
                .filter(|f| (2..6).contains(&f.face))
                .all(|f| f.tile == flow_tile)
        );

        let mut east = world();
        east.set_block(2, 2, 2, BlockState::new(9, 0));
        east.set_block(3, 2, 2, BlockState::new(8, 3));
        let top = |w: &World| -> Vec<_> {
            mesh(w, 0, 0, 0)
                .translucent()
                .iter()
                .filter(|v| v.is_model())
                .take(4)
                .map(|v| v.unpack_model())
                .collect()
        };
        let own = top(&east);
        assert_eq!(own.len(), 4);
        assert!(own.iter().all(|f| f.tile == flow_tile));
        assert_eq!(own.iter().map(|f| f.u).sum::<u32>(), 4 * 8 * 4);
        assert_eq!(own.iter().map(|f| f.v).sum::<u32>(), 4 * 8 * 4);

        let mut south = world();
        south.set_block(2, 2, 2, BlockState::new(9, 0));
        south.set_block(2, 2, 3, BlockState::new(8, 3));
        let turned = top(&south);
        let uv = |v: &[ModelVertexFields]| v.iter().map(|f| (f.u, f.v)).collect::<Vec<_>>();
        assert_ne!(uv(&own), uv(&turned));
    }

    #[test]
    fn a_lake_across_chunk_borders_has_a_flat_top_and_no_border_faces() {
        let mut w = world();
        for x in -16..32 {
            for z in -16..32 {
                w.set_block(x, 1, z, STONE);
                w.set_block(x, 2, z, WATER);
            }
        }
        let water: Vec<_> = mesh(&w, 0, 0, 0)
            .translucent()
            .iter()
            .map(|v| v.unpack())
            .collect();
        assert_eq!(water.len(), 256 * 4);
        assert!(water.iter().all(|f| f.face == 0 && f.y == 2 * 16 + 14));
    }

    #[test]
    fn covered_water_is_full_height() {
        let mut w = world();
        w.set_block(2, 2, 2, WATER);
        w.set_block(2, 3, 2, WATER);
        let m = mesh(&w, 0, 0, 0);
        assert_eq!(m.quad_count(), 5 + 5);
        let low: Vec<_> = fields(&m)
            .into_iter()
            .filter(|f| f.y == 2 * 16 + 16 && f.face != 0)
            .collect();
        assert!(!low.is_empty());
    }

    #[test]
    fn grass_block_carries_overlay_and_tint() {
        let mut w = world();
        w.set_block(2, 2, 2, GRASS);
        let m = mesh(&w, 0, 0, 0);
        let tables = render_tables();
        for f in fields(&m) {
            match f.face {
                0 => {
                    assert_eq!(tables.texture_name(f.tile as u16), "grass_top");
                    assert_eq!((f.overlay, f.tint), (0, 1));
                }
                1 => assert_eq!((f.overlay, f.tint), (0, 0)),
                _ => {
                    assert_eq!(tables.texture_name(f.tile as u16), "grass_side");
                    assert_eq!(tables.texture_name(f.overlay as u16), "grass_side_overlay");
                    assert_eq!(f.tint, 1);
                }
            }
        }
    }

    fn colors() -> &'static BiomeColors {
        use mako_assets::Image;
        let map = |blue: u8| {
            let mut rgba = Vec::with_capacity(256 * 256 * 4);
            for y in 0..256 {
                for x in 0..256 {
                    rgba.extend_from_slice(&[x as u8, y as u8, blue, 255]);
                }
            }
            Image {
                width: 256,
                height: 256,
                rgba,
            }
        };
        let colors = BiomeColors::from_images(&map(1), &map(2)).unwrap();
        Box::leak(Box::new(colors))
    }

    fn set_biomes(w: &mut World, column: ColumnPos, biome: impl Fn(usize, usize) -> u8) {
        let mut ids = Box::new([mako_world::biome::PLAINS; 256]);
        for z in 0..16 {
            for x in 0..16 {
                ids[z * 16 + x] = biome(x, z);
            }
        }
        let mut data = Column::empty();
        data.biomes = Some(ids);
        w.insert_column(column, data);
    }

    fn tinted_mesh(w: &World) -> SectionMesh {
        Mesher::new()
            .with_biome_colors(colors())
            .mesh_section(w, SectionPos { x: 0, y: 0, z: 0 })
    }

    fn top_tint(m: &SectionMesh) -> [u8; 3] {
        let top = fields(m).into_iter().find(|f| f.face == 0).unwrap();
        let c = m.tints[top.tint as usize];
        [(c >> 16) as u8, (c >> 8) as u8, c as u8]
    }

    #[test]
    fn grass_takes_the_colour_of_its_biome() {
        let mut w = world();
        set_biomes(&mut w, ColumnPos { x: 0, z: 0 }, |_, _| 2);
        w.set_block(5, 2, 5, GRASS);
        let expected = colors().color(Kind::Grass, 2);
        assert_eq!(top_tint(&tinted_mesh(&w)), expected);
    }

    #[test]
    fn grass_without_a_biome_array_is_plains_green() {
        let mut w = world();
        w.set_block(5, 2, 5, GRASS);
        assert_eq!(
            top_tint(&tinted_mesh(&w)),
            colors().color(Kind::Grass, mako_world::biome::PLAINS)
        );
    }

    #[test]
    fn colours_blend_over_the_three_by_three_neighbourhood() {
        let mut w = world();
        set_biomes(
            &mut w,
            ColumnPos { x: 0, z: 0 },
            |x, _| if x < 8 { 2 } else { 1 },
        );
        w.set_block(8, 2, 5, GRASS);
        let desert = colors().color(Kind::Grass, 2);
        let plains = colors().color(Kind::Grass, 1);
        let expected =
            [0, 1, 2].map(|i| ((3 * u32::from(desert[i]) + 6 * u32::from(plains[i])) / 9) as u8);
        assert_eq!(top_tint(&tinted_mesh(&w)), expected);
    }

    #[test]
    fn blending_reaches_into_the_neighbouring_column() {
        let mut w = world();
        set_biomes(&mut w, ColumnPos { x: 1, z: 0 }, |_, _| 2);
        w.set_block(15, 2, 5, GRASS);
        let desert = colors().color(Kind::Grass, 2);
        let plains = colors().color(Kind::Grass, 1);
        let expected =
            [0, 1, 2].map(|i| ((3 * u32::from(desert[i]) + 6 * u32::from(plains[i])) / 9) as u8);
        assert_eq!(top_tint(&tinted_mesh(&w)), expected);
    }

    #[test]
    fn swamp_water_is_greenish_and_other_water_is_untinted() {
        let mut w = world();
        set_biomes(
            &mut w,
            ColumnPos { x: 0, z: 0 },
            |x, _| if x < 8 { 6 } else { 1 },
        );
        for x in [2, 12] {
            w.set_block(x, 2, 5, WATER);
        }
        let m = tinted_mesh(&w);
        let mut seen = Vec::new();
        for f in fields(&m).into_iter().filter(|f| f.face == 0) {
            let c = m.tints[f.tint as usize];
            seen.push((
                (f.x / FULL) as i32,
                [(c >> 16) as u8, (c >> 8) as u8, c as u8],
            ));
        }
        let swamp = seen.iter().find(|(x, _)| *x == 2).unwrap().1;
        let plains = seen.iter().find(|(x, _)| *x == 12).unwrap().1;
        assert_eq!(swamp, [0xE0, 0xFF, 0xAE]);
        assert_eq!(plains, [0xFF, 0xFF, 0xFF]);
    }

    #[test]
    fn leaf_kinds_use_foliage_birch_and_spruce_colours() {
        let mut w = world();
        set_biomes(&mut w, ColumnPos { x: 0, z: 0 }, |_, _| 2);
        w.set_block(2, 2, 2, BlockState::new(18, 0));
        w.set_block(6, 2, 2, BlockState::new(18, 1));
        w.set_block(10, 2, 2, BlockState::new(18, 2));
        let m = tinted_mesh(&w);
        let mut by_x = std::collections::BTreeMap::new();
        for f in fields(&m).into_iter().filter(|f| f.face == 0) {
            let c = m.tints[f.tint as usize];
            by_x.insert(
                (f.x / FULL) as i32,
                [(c >> 16) as u8, (c >> 8) as u8, c as u8],
            );
        }
        assert_eq!(by_x[&2], colors().color(Kind::Foliage, 2));
        assert_eq!(by_x[&6], tint::color(tint::SPRUCE));
        assert_eq!(by_x[&10], tint::color(tint::BIRCH));
    }

    #[test]
    fn a_full_palette_falls_back_to_the_nearest_colour() {
        let mut tinter = Tinter::new();
        for i in 1..PALETTE_SIZE as u32 {
            assert_eq!(tinter.intern(i * 0x04_0000), i);
        }
        for i in 1..PALETTE_SIZE as u32 {
            assert_eq!(tinter.intern(i * 0x04_0000), i);
        }
        let near = tinter.intern(0x0C_0001);
        assert_eq!(near, 3);
        assert_eq!(tinter.intern(0xFF_FFFF), 0);
        assert_eq!(tinter.len, PALETTE_SIZE);
    }

    #[test]
    fn high_ground_keeps_more_than_fifteen_exact_colours() {
        const BIOMES: [u8; 4] = [1, 2, 6, 21];
        let mut w = world();
        set_biomes(&mut w, ColumnPos { x: 0, z: 0 }, |x, _| BIOMES[x / 4]);
        for x in 0..16 {
            for z in 0..16 {
                w.set_block(x, 80 + z, z, GRASS);
            }
        }
        let mut mesher = Mesher::new().with_biome_colors(colors());
        let m = mesher.mesh_section(&w, SectionPos { x: 0, y: 5, z: 0 });
        let used: std::collections::BTreeSet<u32> = fields(&m)
            .into_iter()
            .filter(|f| f.face == 0)
            .map(|f| f.tint)
            .collect();
        assert!(used.len() > 15, "{} colours", used.len());
        assert!(mesher.tinter.len < PALETTE_SIZE, "palette overflowed");
        let colours: std::collections::BTreeSet<u32> =
            used.iter().map(|slot| m.tints[*slot as usize]).collect();
        assert_eq!(colours.len(), used.len());
    }

    #[test]
    fn untinted_faces_use_the_white_slot() {
        let mut w = world();
        w.set_block(2, 2, 2, STONE);
        let m = tinted_mesh(&w);
        assert!(fields(&m).iter().all(|f| f.tint == 0));
        assert_eq!(m.tints[0], 0xFF_FFFF);
    }

    #[test]
    fn double_plant_top_uses_lower_half_type() {
        let mut w = world();
        w.set_block(2, 2, 2, BlockState::new(175, 4));
        w.set_block(2, 3, 2, BlockState::new(175, 8));
        let m = mesh(&w, 0, 0, 0);
        let tables = render_tables();
        let names: Vec<&str> = fields(&m)
            .iter()
            .map(|f| tables.texture_name(f.tile as u16))
            .collect();
        assert!(names.contains(&"double_plant_rose_bottom"));
        assert!(names.contains(&"double_plant_rose_top"));
    }

    fn corner_at(x: u32, y: u32, z: u32) -> [u16; 3] {
        [x, y, z].map(|v| (MODEL_BIAS + v) as u16)
    }

    #[test]
    fn a_quad_on_the_block_boundary_is_flush_and_an_inset_one_is_not() {
        let top = [
            corner_at(0, 128, 0),
            corner_at(0, 128, 128),
            corner_at(128, 128, 128),
            corner_at(128, 128, 0),
        ];
        assert!(quad_flush(&top, 0));
        assert!(!quad_flush(&top, 1));
        let inset = top.map(|c| [c[0], c[1] - 16, c[2]]);
        assert!(!quad_flush(&inset, 0));
        let west = [
            corner_at(0, 0, 0),
            corner_at(0, 0, 128),
            corner_at(0, 128, 128),
            corner_at(0, 128, 0),
        ];
        assert!(quad_flush(&west, 5));
    }

    #[test]
    fn model_light_mixes_the_corner_lights_by_position_and_counts_occlusion_in_tenths() {
        let dark = VertexLight {
            sky: 0,
            block: 0,
            ao: 2,
        };
        let lit = VertexLight {
            sky: 240,
            block: 0,
            ao: 0,
        };
        // The corner at slot [0, 0] is dark and occluded, the other three are lit.
        let lights = FACE_CORNER_SLOTS[0].map(|slot| if slot == [0, 0] { dark } else { lit });
        let corner = interpolate_light(&lights, 0, &corner_at(0, 0, 0));
        assert_eq!((corner.sky, corner.ao), (0, 4));
        let far = interpolate_light(&lights, 0, &corner_at(128, 0, 128));
        assert_eq!((far.sky, far.ao), (240, 0));
        let middle = interpolate_light(&[lit; 4], 0, &corner_at(64, 0, 64));
        assert_eq!((middle.sky, middle.ao), (240, 0));
        let half = interpolate_light(&[dark; 4], 0, &corner_at(64, 0, 64));
        assert_eq!(half.ao, 4);
    }

    #[test]
    fn quads_wind_counter_clockwise_seen_from_outside() {
        let normals = [
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, -1],
            [0, 0, 1],
            [1, 0, 0],
            [-1, 0, 0],
        ];
        for (face, c) in FACE_CORNERS.iter().enumerate() {
            let p = |i: usize| c[i].map(|v| v as i32);
            let a = [p(1)[0] - p(0)[0], p(1)[1] - p(0)[1], p(1)[2] - p(0)[2]];
            let b = [p(2)[0] - p(0)[0], p(2)[1] - p(0)[1], p(2)[2] - p(0)[2]];
            let n = [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ];
            assert_eq!(n, normals[face], "face {face}");
        }
    }

    #[test]
    fn vertical_face_uv_orientation_is_upright() {
        for (face, c) in FACE_CORNERS.iter().enumerate().skip(2) {
            for (corner, pos) in c.iter().enumerate() {
                let uv = corner_uv(face as u32, corner as u32);
                let is_top = pos[1] == 1;
                assert_eq!(uv[1] == 0.0, is_top, "face {face} corner {corner}");
            }
        }
    }

    #[test]
    fn unsupported_and_unknown_blocks_render_nothing() {
        let mut w = world();
        w.set_block(2, 2, 2, BlockState::new(53, 0));
        w.set_block(4, 2, 2, BlockState::new(300, 0));
        assert!(mesh(&w, 0, 0, 0).is_empty());
    }

    #[test]
    fn unsupported_neighbour_does_not_hide_faces() {
        let mut w = world();
        w.set_block(2, 2, 2, STONE);
        w.set_block(3, 2, 2, BlockState::new(53, 0));
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 6);
    }

    #[test]
    fn full_solid_section_only_shows_its_shell() {
        let mut w = world();
        for x in 0..16 {
            for y in 0..16 {
                for z in 0..16 {
                    w.set_block(x, y, z, STONE);
                }
            }
        }
        assert_eq!(mesh(&w, 0, 0, 0).quad_count(), 6 * 256);
    }

    #[test]
    fn parallel_meshing_matches_serial() {
        let mut w = world();
        for x in 0..48 {
            for z in 0..48 {
                w.set_block(x - 16, 4, z - 16, STONE);
                w.set_block(x - 16, 5, z - 16, GRASS);
            }
        }
        let positions: Vec<SectionPos> = (-1..=1)
            .flat_map(|x| (-1..=1).map(move |z| SectionPos { x, y: 0, z }))
            .collect();
        let par = mesh_sections(&w, &positions);
        let mut m = Mesher::new();
        for (pos, mesh) in &par {
            assert_eq!(*mesh, m.mesh_section(&w, *pos));
        }
        assert_eq!(par.len(), 9);
        assert_eq!(par[4].1.quad_count(), 512);
    }

    #[test]
    fn connectivity_follows_the_non_occluding_cells() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        assert!(mesh(&w, 0, 0, 0).connectivity.is_open());
        assert!(mesh(&w, 5, 5, 5).connectivity.is_open());

        for y in 0..16 {
            for z in 0..16 {
                w.set_block(8, y, z, STONE);
            }
        }
        let c = mesh(&w, 0, 0, 0).connectivity;
        assert!(!c.connects(4, 5));
        assert!(c.connects(0, 1));
        assert!(c.connects(0, 4));

        w.set_block(8, 4, 4, GLASS);
        assert!(mesh(&w, 0, 0, 0).connectivity.connects(4, 5));
    }

    #[test]
    fn solid_section_is_closed_even_with_an_empty_mesh() {
        let mut w = world();
        for x in 0..48 {
            for y in 0..48 {
                for z in 0..48 {
                    w.set_block(x - 16, y, z - 16, STONE);
                }
            }
        }
        let m = mesh(&w, 0, 1, 0);
        assert!(m.is_empty());
        assert!(m.connectivity.is_closed());
    }

    #[test]
    fn affected_sections_include_border_neighbours() {
        let mut out = Vec::new();
        sections_affected_by(5, 5, 5, &mut out);
        assert_eq!(out, vec![SectionPos { x: 0, y: 0, z: 0 }]);
        out.clear();
        sections_affected_by(0, 5, 15, &mut out);
        assert_eq!(out.len(), 4);
        assert!(out.contains(&SectionPos { x: -1, y: 0, z: 1 }));
        out.clear();
        sections_affected_by(-16, 0, 0, &mut out);
        assert_eq!(out.len(), 8);
    }

    const GLOWSTONE: BlockState = BlockState::new(89, 0);

    fn face_fields(m: &SectionMesh, face: u32) -> Vec<VertexFields> {
        fields(m).into_iter().filter(|f| f.face == face).collect()
    }

    #[test]
    fn open_sky_gives_full_sky_light_and_no_occlusion_on_top() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.compute_light();
        let top = face_fields(&mesh(&w, 0, 0, 0), 0);
        assert_eq!(top.len(), 4);
        for f in top {
            assert_eq!((f.sky, f.block, f.ao), (240, 0, 0));
        }
    }

    #[test]
    fn inner_corners_are_darkened_by_ambient_occlusion() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.set_block(4, 4, 3, STONE);
        w.compute_light();
        let top: Vec<_> = face_fields(&mesh(&w, 0, 0, 0), 0)
            .into_iter()
            .filter(|f| f.y == 4 * 16)
            .collect();
        assert_eq!(top.len(), 4);
        for f in top {
            if f.x == 4 * 16 {
                assert!(f.ao >= 1, "{f:?}");
            } else {
                assert_eq!(f.ao, 0, "{f:?}");
            }
        }
    }

    #[test]
    fn block_light_reaches_the_faces_that_look_at_it() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.set_block(6, 3, 3, GLOWSTONE);
        w.compute_light();
        let m = mesh(&w, 0, 0, 0);
        let east = face_fields(&m, 4);
        let west = face_fields(&m, 5);
        let east_min = east
            .iter()
            .filter(|f| f.x == 4 * 16)
            .map(|f| f.block)
            .min()
            .unwrap();
        let west_max = west
            .iter()
            .filter(|f| f.x == 3 * 16)
            .map(|f| f.block)
            .max()
            .unwrap();
        assert!(east_min >= 11 * 16, "{east_min}");
        assert!(west_max < east_min, "{west_max} {east_min}");
    }

    #[test]
    fn closed_caves_without_light_are_black() {
        let mut w = world();
        for x in 0..8 {
            for y in 0..8 {
                for z in 0..8 {
                    let inside = (3..5).contains(&x) && (3..5).contains(&y) && (3..5).contains(&z);
                    if !inside {
                        w.set_block(x, y, z, STONE);
                    }
                }
            }
        }
        w.compute_light();
        let m = mesh(&w, 0, 0, 0);
        let inner: Vec<_> = fields(&m)
            .into_iter()
            .filter(|f| {
                [f.x, f.y, f.z]
                    .iter()
                    .all(|c| (3 * 16..=5 * 16).contains(c))
            })
            .collect();
        assert_eq!(inner.len(), 6 * 4 * 4);
        for f in inner {
            assert_eq!((f.sky, f.block), (0, 0), "{f:?}");
        }
        assert!(fields(&m).iter().any(|f| f.sky == 240));
    }

    #[test]
    fn light_of_the_neighbour_section_is_used_at_borders() {
        let mut w = world();
        w.set_block(15, 3, 3, STONE);
        w.set_block(17, 3, 3, GLOWSTONE);
        w.compute_light();
        let east = face_fields(&mesh(&w, 0, 0, 0), 4);
        assert_eq!(east.len(), 4);
        assert!(east.iter().all(|f| f.block >= 12 * 16), "{east:?}");
    }

    #[test]
    fn relighting_a_block_change_is_seen_by_the_next_mesh() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.compute_light();
        let before = face_fields(&mesh(&w, 0, 0, 0), 0);
        assert!(before.iter().all(|f| f.sky == 240));
        let mut dirty = Vec::new();
        for (x, z) in [
            (2, 2),
            (3, 2),
            (4, 2),
            (2, 3),
            (3, 3),
            (4, 3),
            (2, 4),
            (3, 4),
            (4, 4),
        ] {
            w.set_block_lit(x, 6, z, STONE, &mut dirty);
        }
        assert!(dirty.contains(&SectionPos { x: 0, y: 0, z: 0 }));
        let after: Vec<_> = face_fields(&mesh(&w, 0, 0, 0), 0)
            .into_iter()
            .filter(|f| f.y == 4 * 16)
            .collect();
        assert!(after.iter().all(|f| f.sky < 240 && f.sky > 0), "{after:?}");
    }

    fn all_sections() -> Vec<SectionPos> {
        let mut out = Vec::new();
        for x in -1..=1 {
            for y in 0..=2 {
                for z in -1..=1 {
                    out.push(SectionPos { x, y, z });
                }
            }
        }
        out
    }

    fn relit_from_scratch(w: &World) -> World {
        let mut fresh = World::new();
        for (pos, column) in w.columns() {
            fresh.insert_column(*pos, column.clone());
        }
        fresh.compute_light();
        fresh
    }

    /// The meshes built right after a block is placed (only the sections the relight reports,
    /// built before anything else happens) hold the same light and ambient occlusion as meshes
    /// built after a full relight, and every section whose mesh differs afterwards is reported.
    #[test]
    fn the_first_mesh_after_placing_a_block_has_the_light_of_a_full_relight() {
        let mut w = world();
        for x in -16..32 {
            for z in -16..32 {
                for y in 0..=20 {
                    w.set_block(x, y, z, STONE);
                }
            }
        }
        w.set_block(8, 21, 8, GLOWSTONE);
        w.compute_light();
        let places = [
            [15, 21, 15],
            [16, 21, 15],
            [0, 21, 0],
            [15, 22, 3],
            [3, 21, 15],
            [15, 23, 15],
            [-1, 21, 0],
            [5, 24, 5],
            [5, 25, 5],
            [6, 24, 5],
            [7, 21, 8],
        ];
        for at in places {
            let before: Vec<_> = all_sections()
                .into_iter()
                .map(|p| fields(&mesh(&w, p.x, p.y, p.z)))
                .collect();
            let mut dirty = Vec::new();
            assert!(w.set_block_lit(at[0], at[1], at[2], STONE, &mut dirty));
            dirty.sort_unstable_by_key(|p| (p.x, p.y, p.z));
            dirty.dedup();
            let first: std::collections::HashMap<_, _> = mesh_sections(&w, &dirty)
                .into_iter()
                .map(|(pos, m)| (pos, fields(&m)))
                .collect();
            let fresh = relit_from_scratch(&w);
            for (i, p) in all_sections().into_iter().enumerate() {
                let want = fields(&mesh(&fresh, p.x, p.y, p.z));
                match first.get(&p) {
                    Some(got) => assert_eq!(got, &want, "section {p:?} after placing {at:?}"),
                    None => assert_eq!(
                        before[i], want,
                        "section {p:?} changed but was not reported after placing {at:?}"
                    ),
                }
            }
            w = fresh;
        }
    }

    #[test]
    fn the_underside_of_an_island_over_the_void_is_dark() {
        let mut w = world();
        for x in 0..16 {
            for z in 0..16 {
                w.set_block(x, 32, z, STONE);
            }
        }
        w.compute_light();
        // Section y 2 (32 to 47) holds the slab on its lowest layer; the section below it was
        // never sent.
        let under: Vec<_> = fields(&mesh(&w, 0, 2, 0))
            .into_iter()
            .filter(|f| {
                f.face == 1 && f.y == 0 && (16..=240).contains(&f.x) && (16..=240).contains(&f.z)
            })
            .collect();
        assert!(!under.is_empty());
        assert!(under.iter().all(|f| f.sky == 0), "{under:?}");
        let top: Vec<_> = fields(&mesh(&w, 0, 2, 0))
            .into_iter()
            .filter(|f| f.face == 0 && f.y == 16)
            .collect();
        assert!(top.iter().all(|f| f.sky == 240), "{top:?}");
    }

    #[test]
    fn sections_rebuilt_on_the_spot_follow_the_terrain_settings() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.set_block(4, 4, 3, STONE);
        w.compute_light();
        let at = [SectionPos { x: 0, y: 0, z: 0 }];
        let flat = TerrainSettings {
            smooth_lighting: 0,
            ..TerrainSettings::default()
        };
        let queued = mesh_with(&w, 0, 0, 0, flat);
        let spot = &mesh_sections_with(&w, &at, flat)[0].1;
        assert_eq!(fields(&queued), fields(spot));
        let default = &mesh_sections(&w, &at)[0].1;
        assert_ne!(fields(&queued), fields(default));
    }

    #[test]
    fn plants_use_the_light_of_their_own_cell() {
        let mut w = world();
        w.set_block(2, 2, 2, STONE);
        w.set_block(2, 3, 2, POPPY);
        w.compute_light();
        for f in fields(&mesh(&w, 0, 0, 0)).iter().filter(|f| f.face == 6) {
            assert_eq!((f.sky, f.ao), (240, 0));
        }
    }

    fn smooth(mode: u8) -> TerrainSettings {
        TerrainSettings {
            smooth_lighting: mode,
            ..TerrainSettings::default()
        }
    }

    #[test]
    fn smooth_lighting_off_is_flat_and_minimum_has_no_ao() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.set_block(6, 5, 3, GLOWSTONE);
        w.compute_light();
        let east = |mode| -> Vec<VertexFields> {
            face_fields(&mesh_with(&w, 0, 0, 0, smooth(mode)), 4)
                .into_iter()
                .filter(|f| f.x == 4 * 16)
                .collect()
        };
        let off = east(0);
        let min = east(1);
        let max = east(2);
        assert_eq!(off.len(), 4);
        assert!(off.iter().all(|f| f.ao == 0));
        assert!(
            off.windows(2)
                .all(|p| p[0].sky == p[1].sky && p[0].block == p[1].block)
        );
        assert!(min.iter().all(|f| f.ao == 0));
        assert!(min.windows(2).any(|p| p[0].block != p[1].block));
        for (a, b) in min.iter().zip(&max) {
            assert_eq!((a.sky, a.block), (b.sky, b.block));
        }
    }

    #[test]
    fn smooth_lighting_maximum_keeps_ambient_occlusion() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.set_block(4, 4, 3, STONE);
        w.compute_light();
        let top = |mode| -> Vec<VertexFields> {
            face_fields(&mesh_with(&w, 0, 0, 0, smooth(mode)), 0)
                .into_iter()
                .filter(|f| f.y == 4 * 16)
                .collect()
        };
        assert!(top(0).iter().all(|f| f.ao == 0));
        assert!(top(1).iter().all(|f| f.ao == 0));
        assert!(top(2).iter().any(|f| f.ao >= 1));
    }

    /// The oak wall of scenario `1.8.9-shots-leaflog/leaflog_wall_*`: logs with leaves in front
    /// of their upper half and beside them. On the real client (run 51073332905) the lower half
    /// is 48.1 grey with smooth lighting off and 37.3 at maximum, Fancy and Fast alike.
    #[test]
    fn leaves_darken_the_corners_beside_them_as_much_as_the_real_client_shows() {
        const LOG: BlockState = BlockState::new(17, 0);
        let mut w = world();
        for x in -8..=8 {
            for z in -6..=12 {
                w.set_block(x, 3, z, STONE);
            }
        }
        for y in 4..=7 {
            for x in -4..=-1 {
                w.set_block(x, y, 5, LOG);
                if y >= 6 {
                    w.set_block(x, y, 4, LEAVES);
                }
            }
            w.set_block(-5, y, 4, LEAVES);
        }
        w.set_block(0, 4, 4, LEAVES);
        w.set_block(0, 5, 4, LEAVES);
        w.compute_light();
        for (fancy, mode) in [(true, 0), (false, 0), (true, 2), (false, 2)] {
            let settings = TerrainSettings {
                fancy,
                ..smooth(mode)
            };
            // The lower two rows of the wall, seen from -z, in sixteenths of a block.
            let all = fields(&mesh_with(&w, -1, 0, 0, settings));
            let quads: Vec<&[VertexFields]> = all
                .chunks(4)
                .filter(|q| {
                    q.iter()
                        .all(|f| f.z == 5 * 16 && f.x >= 12 * 16 && f.y <= 6 * 16)
                })
                .filter(|q| q.iter().any(|f| f.y > 4 * 16) && q.iter().any(|f| f.y < 6 * 16))
                .filter(|q| q.iter().any(|f| f.x != q[0].x) && q.iter().any(|f| f.y != q[0].y))
                .collect();
            assert_eq!(quads.len(), 8, "fancy {fancy} smooth {mode}");
            // Their brightness over the part of the frame that was measured.
            let (mut sum, mut samples) = (0.0, 0);
            for row in 0..40 {
                for column in 0..80 {
                    let x = 12.0 * 16.0 + 16.0 * (0.33 + 3.41 * (column as f32 + 0.5) / 80.0);
                    let y = 4.0 * 16.0 + 16.0 * (0.17 + 1.71 * (row as f32 + 0.5) / 40.0);
                    let quad = quads
                        .iter()
                        .find(|q| {
                            let low = q.iter().map(|f| (f.x, f.y)).min().unwrap();
                            let (left, bottom) = (low.0 as f32, low.1 as f32);
                            (left..left + 16.0).contains(&x) && (bottom..bottom + 16.0).contains(&y)
                        })
                        .unwrap();
                    for corner in quad.iter() {
                        let weight = (1.0 - (corner.x as f32 - x).abs() / 16.0)
                            * (1.0 - (corner.y as f32 - y).abs() / 16.0);
                        sum += weight * (1.0 - 0.2 * corner.ao as f32);
                    }
                    samples += 1;
                }
            }
            let brightness = sum / samples as f32;
            let real = if mode == 0 { 1.0 } else { 37.3 / 48.1 };
            assert!(
                (brightness - real).abs() < 0.015,
                "fancy {fancy} smooth {mode}: {brightness} against {real}"
            );
        }
    }

    #[test]
    fn fast_leaves_cull_like_solids_and_render_opaque() {
        let mut w = world();
        w.set_block(3, 3, 3, LEAVES);
        w.set_block(4, 3, 3, LEAVES);
        let fancy = mesh_with(
            &w,
            0,
            0,
            0,
            TerrainSettings {
                fancy: true,
                ..TerrainSettings::default()
            },
        );
        let fast = mesh_with(
            &w,
            0,
            0,
            0,
            TerrainSettings {
                fancy: false,
                ..TerrainSettings::default()
            },
        );
        // The face between the two leaves is drawn once, in the slot that is always drawn.
        assert_eq!(fancy.quad_count(), 11);
        assert_eq!(fancy.counts, [0, 44, 0]);
        assert_eq!(
            fancy.face_counts[PASS_CUTOUT][layout_position(PASS_CUTOUT, FACE_CROSS as usize)],
            4
        );
        assert_eq!(
            fancy.face_counts[PASS_CUTOUT][layout_position(PASS_CUTOUT, 5)],
            4
        );
        assert_eq!(fast.quad_count(), 10);
        assert_eq!(fast.counts, [40, 0, 0]);
    }

    #[test]
    fn fast_leaves_hide_solid_faces() {
        let mut w = world();
        w.set_block(3, 3, 3, STONE);
        w.set_block(4, 3, 3, LEAVES);
        let settings = TerrainSettings {
            fancy: false,
            ..TerrainSettings::default()
        };
        assert_eq!(mesh_with(&w, 0, 0, 0, settings).quad_count(), 10);
        let fancy = TerrainSettings {
            fancy: true,
            ..TerrainSettings::default()
        };
        assert_eq!(mesh_with(&w, 0, 0, 0, fancy).quad_count(), 11);
    }

    #[test]
    fn alternate_blocks_off_gives_no_rotation() {
        let mut w = world();
        for x in 0..16 {
            w.set_block(x, 4, 0, GRASS);
        }
        let off = TerrainSettings {
            alternate_blocks: false,
            ..TerrainSettings::default()
        };
        let m = mesh_with(&w, 0, 0, 0, off);
        assert!(fields(&m).iter().all(|f| f.rotation == 0));
    }

    #[test]
    fn alternate_blocks_rotate_only_top_faces_and_are_deterministic() {
        let mut w = world();
        for x in 0..16 {
            w.set_block(x, 4, 0, GRASS);
        }
        let on = TerrainSettings {
            alternate_blocks: true,
            ..TerrainSettings::default()
        };
        let m = mesh_with(&w, 0, 0, 0, on);
        let f = fields(&m);
        assert!(f.iter().filter(|v| v.face == 0).any(|v| v.rotation != 0));
        assert!(f.iter().filter(|v| v.face != 0).all(|v| v.rotation == 0));
        assert!(f.iter().all(|v| v.rotation < 4));
        assert_eq!(m, mesh_with(&w, 0, 0, 0, on));
    }

    #[test]
    fn alternate_blocks_rotation_matches_the_position_hash() {
        let mut w = world();
        w.set_block(5, 4, 2, GRASS);
        let on = TerrainSettings {
            alternate_blocks: true,
            ..TerrainSettings::default()
        };
        let m = mesh_with(&w, 0, 0, 0, on);
        let expected = variant_rotation(5, 4, 2);
        let top: Vec<_> = fields(&m).into_iter().filter(|f| f.face == 0).collect();
        assert_eq!(top.len(), 4);
        assert!(top.iter().all(|f| f.rotation == expected));
        let off = TerrainSettings {
            alternate_blocks: false,
            ..TerrainSettings::default()
        };
        let m = mesh_with(&w, 0, 0, 0, off);
        assert!(fields(&m).iter().all(|f| f.rotation == 0));
    }

    fn quad_json(from: &str, to: &str, face: &str, cull: bool) -> String {
        let cull = if cull {
            format!(r#", "cullface": "{face}""#)
        } else {
            String::new()
        };
        format!(
            r##"{{"textures": {{"t": "blocks/stone"}}, "elements": [{{"from": {from}, "to": {to},
                "faces": {{"{face}": {{"texture": "#t"{cull}}}}}}}]}}"##
        )
    }

    fn models() -> &'static ModelSet {
        static SET: std::sync::OnceLock<ModelSet> = std::sync::OnceLock::new();
        SET.get_or_init(|| {
            let mut files: std::collections::HashMap<String, Vec<u8>> = Default::default();
            let mut put = |path: &str, body: String| {
                files.insert(path.to_string(), body.into_bytes());
            };
            let model = |name: &str| format!("assets/minecraft/models/block/{name}.json");
            let state = |name: &str| format!("assets/minecraft/blockstates/{name}.json");
            put(
                &state("stone_slab"),
                r#"{"variants": {"half=bottom": {"model": "slab"}}}"#.into(),
            );
            put(
                &model("slab"),
                quad_json("[0, 0, 0]", "[16, 8, 16]", "down", true),
            );
            put(
                &state("torch"),
                r#"{"variants": {"facing=up": {"model": "torch"}}}"#.into(),
            );
            put(
                &model("torch"),
                quad_json("[7, 0, 7]", "[9, 10, 9]", "north", false),
            );
            let mut fence = String::from(r#"{"variants": {"#);
            for mask in 0..16u8 {
                let on = |bit: u8| mask & (1 << bit) != 0;
                let name = if mask == 0 { "post" } else { "arm" };
                fence += &format!(
                    r#""east={},north={},south={},west={}": {{"model": "{name}"}},"#,
                    on(1),
                    on(0),
                    on(2),
                    on(3)
                );
            }
            fence.pop();
            fence += "}}";
            put(&state("fence"), fence);
            put(
                &model("post"),
                quad_json("[6, 0, 6]", "[10, 16, 10]", "up", false),
            );
            put(
                &model("arm"),
                quad_json("[6, 0, 6]", "[10, 16, 10]", "down", false),
            );
            let mut stairs = String::from(r#"{"variants": {"#);
            for facing in ["east", "west", "south", "north"] {
                for shape in [
                    "straight",
                    "inner_left",
                    "inner_right",
                    "outer_left",
                    "outer_right",
                ] {
                    let name = if shape == "straight" { "post" } else { "arm" };
                    stairs += &format!(
                        r#""facing={facing},half=bottom,shape={shape}": {{"model": "{name}"}},"#
                    );
                }
            }
            stairs.pop();
            stairs += "}}";
            put(&state("oak_stairs"), stairs);
            put(
                &state("flower_pot"),
                r#"{"variants": {"contents=empty": {"model": "slab"},
                    "contents=rose": {"model": "torch"}}}"#
                    .into(),
            );
            put(
                &model("wire_dot"),
                r##"{"textures": {"t": "blocks/stone"}, "elements": [{"from": [5, 0, 5],
                    "to": [11, 0, 11], "faces": {"up": {"texture": "#t", "tintindex": 0}}}]}"##
                    .into(),
            );
            put(
                &state("redstone_wire"),
                r#"{"variants": {
                    "east=none,north=none,south=none,west=none": {"model": "wire_dot"},
                    "east=side,north=none,south=none,west=none": {"model": "torch"}}}"#
                    .into(),
            );
            ModelSet::build(&mut |path| files.get(path).cloned())
        })
    }

    fn mesh_models(w: &World) -> SectionMesh {
        Mesher::new()
            .with_models(models())
            .mesh_section(w, SectionPos { x: 0, y: 0, z: 0 })
    }

    fn model_fields(m: &SectionMesh) -> Vec<crate::vertex::ModelVertexFields> {
        m.vertices
            .iter()
            .filter(|v| v.is_model())
            .map(|v| v.unpack_model())
            .collect()
    }

    fn max_height(m: &SectionMesh) -> u32 {
        model_fields(m).iter().map(|f| f.y).max().unwrap_or(0)
    }

    #[test]
    fn flower_pots_show_the_contents_from_the_tile_data() {
        let base = 3 * 128 + MODEL_BIAS;
        let mut w = world();
        w.set_block(3, 3, 3, BlockState::new(140, 0));
        assert_eq!(max_height(&mesh_models(&w)), base);
        w.tiles
            .set_data([3, 3, 3], mako_world::TileData::FlowerPot { contents: 1 });
        assert_eq!(max_height(&mesh_models(&w)), base + 10 * 8);
        w.tiles
            .set_data([3, 3, 3], mako_world::TileData::FlowerPot { contents: 0 });
        assert_eq!(max_height(&mesh_models(&w)), base);
    }

    #[test]
    fn redstone_wire_connects_and_takes_the_power_tint() {
        let base = 3 * 128 + MODEL_BIAS;
        let mut w = world();
        w.set_block(3, 3, 3, BlockState::new(55, 15));
        assert_eq!(max_height(&mesh_models(&w)), base);
        w.set_block(4, 3, 3, BlockState::new(55, 0));
        let m = mesh_models(&w);
        assert_eq!(max_height(&m), base + 10 * 8);
        let tint = |m: &SectionMesh| {
            let slot = model_fields(m)[0].tint as usize;
            m.tints[slot]
        };
        let mut lit = world();
        lit.set_block(3, 3, 3, BlockState::new(55, 15));
        let mut dark = world();
        dark.set_block(3, 3, 3, BlockState::new(55, 0));
        assert_eq!(tint(&mesh_models(&lit)), 0xFF3200);
        assert_eq!(tint(&mesh_models(&dark)), 0x4C0000);
    }

    #[test]
    fn model_blocks_are_skipped_without_a_model_set() {
        let mut w = world();
        w.set_block(3, 3, 3, BlockState::new(50, 5));
        assert!(mesh(&w, 0, 0, 0).is_empty());
    }

    #[test]
    fn model_quads_go_to_the_cutout_pass_with_model_vertices() {
        let mut w = world();
        w.set_block(3, 3, 3, BlockState::new(50, 5));
        let m = mesh_models(&w);
        assert_eq!(m.counts, [0, 4, 0]);
        assert_eq!(
            m.face_counts[PASS_CUTOUT][layout_position(PASS_CUTOUT, FACE_CROSS as usize)],
            4
        );
        assert!(m.vertices.iter().all(|v| v.is_model()));
        let first = model_fields(&m)[0];
        let (bx, by, bz) = (
            3 * 128 + MODEL_BIAS,
            3 * 128 + MODEL_BIAS,
            3 * 128 + MODEL_BIAS,
        );
        assert!(first.x >= bx + 6 * 8 && first.x <= bx + 10 * 8);
        assert!(first.y >= by && first.y <= by + 10 * 8);
        assert!(first.z >= bz + 6 * 8 && first.z <= bz + 10 * 8);
    }

    #[test]
    fn cull_faces_hide_against_occluding_neighbours_only() {
        let slab = BlockState::new(44, 0);
        let mut w = world();
        w.set_block(3, 3, 3, slab);
        assert_eq!(mesh_models(&w).quad_count(), 1);
        w.set_block(3, 2, 3, STONE);
        let m = mesh_models(&w);
        assert_eq!(m.quad_count(), 6);
        assert!(model_fields(&m).is_empty());
        w.set_block(3, 2, 3, GLASS);
        let m = mesh_models(&w);
        assert_eq!(model_fields(&m).len(), 4);
    }

    #[test]
    fn fence_variant_follows_the_neighbours() {
        let fence = BlockState::new(85, 0);
        let mut w = world();
        w.set_block(5, 3, 5, fence);
        let lone = mesh_models(&w);
        assert_eq!(lone.quad_count(), 1);
        assert_eq!(model_fields(&lone)[0].shade, 0);
        w.set_block(6, 3, 5, fence);
        w.set_block(5, 3, 6, STONE);
        let joined = mesh_models(&w);
        let fence_quads: Vec<_> = model_fields(&joined)
            .into_iter()
            .filter(|f| f.shade == 1)
            .collect();
        assert_eq!(fence_quads.len(), 8);
    }

    #[test]
    fn stairs_pick_the_corner_variant() {
        let east = BlockState::new(53, 0);
        let north = BlockState::new(53, 3);
        let mut w = world();
        w.set_block(5, 3, 5, east);
        let straight = mesh_models(&w);
        assert!(model_fields(&straight).iter().all(|f| f.shade == 0));
        w.set_block(6, 3, 5, north);
        let corner = mesh_models(&w);
        let arms = model_fields(&corner)
            .into_iter()
            .filter(|f| f.shade == 1)
            .count();
        assert!(arms >= 4);
    }

    #[test]
    fn model_vertices_take_the_light_of_their_own_cell_without_a_cull_face() {
        let mut w = world();
        w.set_block(3, 3, 3, BlockState::new(50, 5));
        w.set_block(4, 3, 3, BlockState::new(89, 0));
        w.compute_light();
        let m = mesh_models(&w);
        let torch: Vec<_> = model_fields(&m);
        assert_eq!(torch.len(), 4);
        assert!(torch.iter().all(|f| f.block == 14 * 16 && f.ao == 0));
    }

    #[test]
    fn position_random_is_deterministic_and_wraps() {
        assert_eq!(position_random(1, 2, 3), position_random(1, 2, 3));
        assert_ne!(position_random(1, 2, 3), position_random(3, 2, 1));
        let _ = position_random(i32::MAX, i32::MIN, i32::MAX);
        let _ = position_random(-1, -1, -1);
    }

    #[test]
    fn tinter_average_matches_biome_colors_blended_across_mixed_and_uniform_biomes() {
        let map = |salt: u8| {
            let mut rgba = Vec::with_capacity(256 * 256 * 4);
            for y in 0..256u32 {
                for x in 0..256u32 {
                    rgba.extend_from_slice(&[
                        ((x + u32::from(salt)) & 255) as u8,
                        ((y * 3 + x) & 255) as u8,
                        ((x ^ y) & 255) as u8,
                        255,
                    ]);
                }
            }
            mako_assets::Image {
                width: 256,
                height: 256,
                rgba,
            }
        };
        let colors = BiomeColors::from_images(&map(17), &map(91)).unwrap();
        let mut tinter = Tinter::new();

        // Mixed biomes: plains(1), swamp(6), roofed forest(29), mesa(37), extreme hills(3), taiga(5)
        let palette = [1u8, 6, 29, 37, 3, 5, 134, 157];
        let mut mixed = [1u8; BIOME_PAD * BIOME_PAD];
        for (i, slot) in mixed.iter_mut().enumerate() {
            *slot = palette[(i * 7 + i / 5) % palette.len()];
        }
        for sy in [3i32, 4, 7] {
            let pos = SectionPos { x: -2, y: sy, z: 5 };
            tinter.begin(&mixed, pos);
            for kind in [Kind::Grass, Kind::Foliage, Kind::Water] {
                for ly in [0usize, 5, 15] {
                    let layer = tinter.layer(ly as u32);
                    if tinter.ready[kind as usize] & (1 << layer) == 0 {
                        tinter.average(&colors, layer, kind);
                    }
                    let world_y = if layer == FLAT_LAYER {
                        COOLING_START
                    } else {
                        pos.y * SECTION_SIZE as i32 + ly as i32
                    };
                    for z in 0..SECTION_SIZE {
                        for x in 0..SECTION_SIZE {
                            let expected = pack_rgb(colors.blended(
                                kind,
                                [
                                    pos.x * SECTION_SIZE as i32 + x as i32,
                                    world_y,
                                    pos.z * SECTION_SIZE as i32 + z as i32,
                                ],
                                |wx, wz| {
                                    let lx = (wx - pos.x * SECTION_SIZE as i32 + 1) as usize;
                                    let lz = (wz - pos.z * SECTION_SIZE as i32 + 1) as usize;
                                    mixed[lz * BIOME_PAD + lx]
                                },
                            ));
                            assert_eq!(
                                tinter.layers[layer][kind as usize][z * SECTION_SIZE + x],
                                expected,
                                "mismatch at sy={sy} kind={kind:?} ly={ly} x={x} z={z}"
                            );
                        }
                    }
                }
            }
        }

        // Uniform biome fast path
        for biome in [1u8, 6, 37] {
            let uniform = [biome; BIOME_PAD * BIOME_PAD];
            let pos = SectionPos { x: 0, y: 4, z: 0 };
            tinter.begin(&uniform, pos);
            for kind in [Kind::Grass, Kind::Foliage, Kind::Water] {
                let layer = tinter.layer(0);
                tinter.average(&colors, layer, kind);
                let expect = |x: i32, z: i32| {
                    pack_rgb(colors.blended(kind, [x, COOLING_START, z], |_, _| biome))
                };
                assert_eq!(tinter.layers[layer][kind as usize][0], expect(0, 0));
                assert_eq!(
                    tinter.layers[layer][kind as usize][COLUMNS - 1],
                    expect(15, 15)
                );
            }
        }
    }
}
