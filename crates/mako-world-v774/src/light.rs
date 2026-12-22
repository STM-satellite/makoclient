//! Light after block changes. A vanilla server sends no light for a block placed or broken near
//! the player, so the client works it out, the way `mako_world::light` does for 1.8.9. On top of
//! that 1.21.11 has faces that stop light by their shape, and sky sections the server never sent.

use std::collections::VecDeque;
use std::sync::OnceLock;

use rustc_hash::FxHashMap;

use crate::{BlockState, LightSection, World};

const MAX: u8 = 15;
/// The order of the face columns in `data/light.txt`; `dir ^ 1` is the opposite direction.
const DIRS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
const DOWN: usize = 0;

/// What one block state does to light.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LightProfile {
    pub emission: u8,
    pub dampening: u8,
    faces: [u8; 6],
}

pub struct LightTable {
    /// Which cells of a 16 by 16 face each shape covers, a row per entry.
    shapes: Vec<[u16; 16]>,
    profiles: Vec<LightProfile>,
    states: Vec<u8>,
}

impl LightTable {
    pub fn get() -> &'static Self {
        static TABLE: OnceLock<LightTable> = OnceLock::new();
        TABLE.get_or_init(|| Self::parse(include_str!("../data/light.txt")))
    }

    fn parse(text: &str) -> Self {
        let mut table = Self {
            shapes: Vec::new(),
            profiles: Vec::new(),
            states: Vec::new(),
        };
        for line in text.lines() {
            let mut fields = line.split_ascii_whitespace();
            let kind = fields.next();
            if kind == Some("S") {
                let hex = fields.next().unwrap_or("");
                let mut shape = [0; 16];
                for (i, row) in shape.iter_mut().enumerate() {
                    *row = hex
                        .get(i * 4..i * 4 + 4)
                        .and_then(|h| u16::from_str_radix(h, 16).ok())
                        .unwrap_or(0);
                }
                table.shapes.push(shape);
                continue;
            }
            let mut numbers = fields.filter_map(|f| f.parse::<usize>().ok());
            let mut next = || numbers.next().unwrap_or(0);
            match kind {
                Some("P") => table.profiles.push(LightProfile {
                    emission: next() as u8,
                    dampening: next() as u8,
                    faces: std::array::from_fn(|_| next() as u8),
                }),
                Some("R") => {
                    let count = next();
                    let profile = next() as u8;
                    table.states.extend(std::iter::repeat_n(profile, count));
                }
                _ => {}
            }
        }
        table
    }

    /// The profile index of a state; `UNKNOWN - 1` for one the table does not have.
    fn index(&self, state: BlockState) -> u8 {
        self.states
            .get(state as usize)
            .copied()
            .unwrap_or(UNKNOWN - 1)
    }

    pub fn profile(&self, state: BlockState) -> LightProfile {
        self.at(self.index(state))
    }

    fn at(&self, index: u8) -> LightProfile {
        self.profiles
            .get(usize::from(index))
            .copied()
            .unwrap_or(LightProfile {
                emission: 0,
                dampening: MAX,
                faces: [0; 6],
            })
    }

    /// Whether the two faces that meet between a cell and its neighbour in `dir` cover the whole
    /// side between them.
    fn sealed(&self, from: LightProfile, to: LightProfile, dir: usize) -> bool {
        let (a, b) = (from.faces[dir], to.faces[dir ^ 1]);
        if a == 0 && b == 0 {
            return false;
        }
        let empty = [0; 16];
        let a = self.shapes.get(usize::from(a)).unwrap_or(&empty);
        let b = self.shapes.get(usize::from(b)).unwrap_or(&empty);
        a.iter().zip(b).all(|(a, b)| a | b == u16::MAX)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Layer {
    Sky,
    Block,
}

const CELLS: usize = 16 * 16 * 16;
/// The level of a cell that holds no light: its column is not loaded, or it is below the light
/// sections.
const NONE: u8 = u8::MAX;
const UNKNOWN: u8 = u8::MAX;

/// One light section while light is worked out in it.
struct Cached {
    /// Section coordinates, `y` counted from the lowest light section.
    key: [i32; 3],
    level: [u8; CELLS],
    first: [u8; CELLS],
    /// Index of each cell's block in the table's profiles, looked up when first needed.
    profile: [u8; CELLS],
}

struct Relight<'a> {
    world: &'a World,
    table: &'static LightTable,
    layer: Layer,
    /// The world's lowest light-holding height.
    bottom: i32,
    sections: Vec<Box<Cached>>,
    index: FxHashMap<[i32; 3], usize>,
    last: usize,
    queue: VecDeque<[i32; 3]>,
    removal: VecDeque<([i32; 3], u8)>,
}

fn offset(p: [i32; 3], d: [i32; 3]) -> [i32; 3] {
    [p[0] + d[0], p[1] + d[1], p[2] + d[2]]
}

/// The sections whose mesh reads the light of the cell `p`.
fn affected_sections(p: [i32; 3], out: &mut Vec<[i32; 3]>) {
    let axis = |v: i32| match v & 15 {
        0 => -1..=0,
        15 => 0..=1,
        _ => 0..=0,
    };
    for dx in axis(p[0]) {
        for dy in axis(p[1]) {
            for dz in axis(p[2]) {
                let section = [(p[0] >> 4) + dx, (p[1] >> 4) + dy, (p[2] >> 4) + dz];
                if out.last() != Some(&section) {
                    out.push(section);
                }
            }
        }
    }
}

fn local(p: [i32; 3]) -> usize {
    ((p[1] & 15) as usize) << 8 | ((p[2] & 15) as usize) << 4 | (p[0] & 15) as usize
}

impl<'a> Relight<'a> {
    fn new(world: &'a World, layer: Layer) -> Self {
        Self {
            world,
            table: LightTable::get(),
            layer,
            bottom: world.dimension.min_y - 16,
            sections: Vec::new(),
            index: FxHashMap::default(),
            last: 0,
            queue: VecDeque::new(),
            removal: VecDeque::new(),
        }
    }

    /// The cached section holding `p`, read from the world on first use, and the cell in it.
    fn cell(&mut self, p: [i32; 3]) -> (usize, usize) {
        let key = [p[0] >> 4, (p[1] - self.bottom) >> 4, p[2] >> 4];
        if self.sections.get(self.last).is_none_or(|c| c.key != key) {
            self.last = match self.index.get(&key) {
                Some(&at) => at,
                None => {
                    self.sections.push(self.load(key));
                    self.index.insert(key, self.sections.len() - 1);
                    self.sections.len() - 1
                }
            };
        }
        (self.last, local(p))
    }

    fn load(&self, key: [i32; 3]) -> Box<Cached> {
        let mut cached = Box::new(Cached {
            key,
            level: [NONE; CELLS],
            first: [NONE; CELLS],
            profile: [UNKNOWN; CELLS],
        });
        let column = self.world.column(key[0], key[2]);
        if let (Some(column), Ok(section)) = (column, usize::try_from(key[1])) {
            let above = section >= self.world.dimension.light_sections();
            let (light, layer) = match self.layer {
                Layer::Sky if above => (None, None),
                Layer::Sky => {
                    let (light, layer) = self.world.sky_source(column, section);
                    (Some(light), layer)
                }
                Layer::Block => (column.block_light.get(section), None),
            };
            let open = if self.layer == Layer::Sky && self.world.has_sky_light {
                MAX
            } else {
                0
            };
            match light {
                Some(LightSection::Uniform(level)) => cached.level.fill(*level),
                Some(light) => {
                    for (i, level) in cached.level.iter_mut().enumerate() {
                        let y = layer.unwrap_or(i >> 8);
                        *level = light.get(i & 15, y, (i >> 4) & 15);
                    }
                }
                None => cached.level.fill(open),
            }
            cached.first = cached.level;
        }
        cached
    }

    fn level(&mut self, p: [i32; 3]) -> Option<u8> {
        let (section, i) = self.cell(p);
        Some(self.sections[section].level[i]).filter(|&level| level != NONE)
    }

    /// Writes a level, false when the cell is outside what holds light.
    fn put(&mut self, p: [i32; 3], level: u8) -> bool {
        if self.world.dimension.light_section_index(p[1]).is_none() {
            return false;
        }
        let (section, i) = self.cell(p);
        let slot = &mut self.sections[section].level[i];
        if *slot == NONE {
            return false;
        }
        *slot = level;
        true
    }

    fn profile(&mut self, p: [i32; 3]) -> LightProfile {
        let (section, i) = self.cell(p);
        let mut index = self.sections[section].profile[i];
        if index == UNKNOWN {
            // Above and below the world there is only air.
            let state = self.world.block(p[0], p[1], p[2]).unwrap_or(crate::AIR);
            index = self.table.index(state);
            self.sections[section].profile[i] = index;
        }
        self.table.at(index)
    }

    fn run(&mut self, changed: &[[i32; 3]]) {
        for &p in changed {
            let Some(old) = self.level(p) else {
                continue;
            };
            if self.put(p, 0) {
                self.removal.push_back((p, old));
            }
        }
        self.unspread();
        for &p in changed {
            let emission = self.profile(p).emission;
            if self.layer == Layer::Block
                && self.level(p).is_some_and(|old| emission > old)
                && self.put(p, emission)
            {
                self.queue.push_back(p);
            }
        }
        self.spread();
    }

    fn unspread(&mut self) {
        while let Some((p, level)) = self.removal.pop_front() {
            for (dir, d) in DIRS.iter().enumerate() {
                let n = offset(p, *d);
                let Some(current) = self.level(n) else {
                    continue;
                };
                if current == 0 {
                    continue;
                }
                let derived = current < level
                    || (self.layer == Layer::Sky && dir == DOWN && level == MAX && current == MAX);
                if !derived || !self.put(n, 0) {
                    self.queue.push_back(n);
                    continue;
                }
                if self.layer == Layer::Block {
                    let emission = self.profile(n).emission;
                    if emission > 0 && self.put(n, emission) {
                        self.queue.push_back(n);
                    }
                }
                self.removal.push_back((n, current));
            }
        }
    }

    fn spread(&mut self) {
        while let Some(p) = self.queue.pop_front() {
            let Some(level) = self.level(p) else {
                continue;
            };
            if level < 2 {
                continue;
            }
            let from = self.profile(p);
            for (dir, d) in DIRS.iter().enumerate() {
                let n = offset(p, *d);
                let Some(current) = self.level(n) else {
                    continue;
                };
                // Only full sky light falling straight down arrives without losing a level.
                let falls = self.layer == Layer::Sky && dir == DOWN && level == MAX;
                if current >= level || (current + 1 == level && !falls) {
                    continue;
                }
                let to = self.profile(n);
                let free = falls && to.dampening == 0;
                let target = level.saturating_sub(if free { 0 } else { to.dampening.max(1) });
                if target <= current || self.table.sealed(from, to, dir) {
                    continue;
                }
                if self.put(n, target) {
                    self.queue.push_back(n);
                }
            }
        }
    }
}

/// Stores what came out different and lists the sections whose meshes read those cells.
fn store(world: &mut World, layer: Layer, sections: &[Box<Cached>], dirty: &mut Vec<[i32; 3]>) {
    let bottom = world.dimension.min_y - 16;
    let count = world.dimension.light_sections();
    if layer == Layer::Sky {
        // Before any level changes: write down every unsent section that is about to be written,
        // and every one that reads a bottom layer about to change.
        for cached in sections.iter().filter(|c| c.level != c.first) {
            let [x, y, z] = cached.key;
            let Ok(section) = usize::try_from(y) else {
                continue;
            };
            if section < count {
                world.materialise_sky((x, z), section);
                if section > 0 && cached.level[..256] != cached.first[..256] {
                    world.materialise_sky((x, z), section - 1);
                }
            }
        }
    }
    for cached in sections.iter().filter(|c| c.level != c.first) {
        let [sx, sy, sz] = cached.key;
        let Some(column) = world.columns.get_mut(&(sx, sz)) else {
            continue;
        };
        let lights = match layer {
            Layer::Sky => &mut column.sky_light,
            Layer::Block => &mut column.block_light,
        };
        let Some(light) = usize::try_from(sy).ok().and_then(|y| lights.get_mut(y)) else {
            continue;
        };
        for (i, (&level, &first)) in cached.level.iter().zip(&cached.first).enumerate() {
            if level != first {
                light.set(i & 15, i >> 8, (i >> 4) & 15, level);
                affected_sections(
                    [
                        sx * 16 + (i & 15) as i32,
                        bottom + sy * 16 + (i >> 8) as i32,
                        sz * 16 + ((i >> 4) & 15) as i32,
                    ],
                    dirty,
                );
            }
        }
    }
}

impl World {
    /// Keeps the block changes that matter to light for `relight`. Off until a client asks.
    pub fn track_light_changes(&mut self) {
        self.light_tracking = true;
    }

    pub(crate) fn note_light_change(&mut self, at: [i32; 3], old: BlockState, new: BlockState) {
        if self.light_tracking && old != new {
            let table = LightTable::get();
            if table.profile(old) != table.profile(new) {
                self.light_changes.push(at);
            }
        }
    }

    /// Works out sky and block light round every block changed since the last call, and adds the
    /// sections whose light came out different (block coordinates divided by 16) to `dirty`.
    pub fn relight(&mut self, dirty: &mut Vec<[i32; 3]>) {
        if self.light_changes.is_empty() {
            return;
        }
        let changed = std::mem::take(&mut self.light_changes);
        let layers: &[Layer] = if self.has_sky_light {
            &[Layer::Block, Layer::Sky]
        } else {
            &[Layer::Block]
        };
        let start = dirty.len();
        for &layer in layers {
            let mut relight = Relight::new(self, layer);
            relight.run(&changed);
            let sections = relight.sections;
            store(self, layer, &sections, dirty);
        }
        dirty[start..].sort_unstable();
        let mut end = start;
        for i in start..dirty.len() {
            if end == start || dirty[i] != dirty[end - 1] {
                dirty[end] = dirty[i];
                end += 1;
            }
        }
        dirty.truncate(end);
    }
}
