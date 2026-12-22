//! Block outlines, which the crosshair hits: the real client's own shape of every block state,
//! written by `tools/gen-outline-table.py` from the oracle's probe. Collision boxes are a
//! different thing (buttons and flowers have none, fences reach higher).

use std::sync::OnceLock;

use mako_world_v774::{BlockRegistry, BlockState};
use rustc_hash::FxHashMap;

use crate::aabb::Aabb;
use crate::raycast::Direction;

/// One shape of the table: its boxes as `[min x, min y, min z, max x, max y, max z]` in the cell.
pub type Outline = u16;

pub(crate) struct Block {
    /// The properties the value depends on, each with its values in table order.
    properties: Vec<(&'static str, Vec<&'static str>)>,
    /// One value per combination of values, the last property turning fastest.
    values: Vec<u32>,
}

#[derive(Default)]
struct Table {
    shapes: Vec<Vec<[f64; 6]>>,
    blocks: FxHashMap<&'static str, Block>,
}

fn parse(text: &'static str) -> Table {
    let mut table = Table::default();
    for line in text.lines() {
        if let Some(boxes) = line.strip_prefix('=') {
            let shape = boxes
                .split(';')
                .filter_map(|one| {
                    let mut numbers = one.split(',').map(str::parse::<f64>);
                    let mut next = || numbers.next()?.ok();
                    Some([next()?, next()?, next()?, next()?, next()?, next()?])
                })
                .collect();
            table.shapes.push(shape);
            continue;
        }
        if let Some((name, block)) = parse_block(line) {
            table.blocks.insert(name, block);
        }
    }
    table
}

/// A table line `name|property:value,value;...|one number per combination`.
pub(crate) fn parse_block(line: &'static str) -> Option<(&'static str, Block)> {
    let mut fields = line.split('|');
    let (name, properties, values) = (fields.next()?, fields.next()?, fields.next()?);
    let properties = properties
        .split(';')
        .filter_map(|p| p.split_once(':'))
        .map(|(key, values)| (key, values.split(',').collect()))
        .collect();
    let values = values.split(' ').filter_map(|s| s.parse().ok()).collect();
    Some((name, Block { properties, values }))
}

impl Block {
    /// The number of the state whose properties `property` answers.
    pub(crate) fn value<'a>(&self, property: impl Fn(&str) -> Option<&'a str>) -> Option<u32> {
        let mut index = 0;
        for (key, values) in &self.properties {
            let value = property(key);
            let at = value.and_then(|value| values.iter().position(|v| *v == value));
            index = index * values.len() + at.unwrap_or(0);
        }
        self.values.get(index).copied()
    }
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| parse(include_str!("../data/outlines.txt")))
}

/// The shape of a block called `short_name` whose properties `property` answers; `None` for a
/// block the table does not know. A property it cannot answer counts as its first value.
pub fn find<'a>(short_name: &str, property: impl Fn(&str) -> Option<&'a str>) -> Option<Outline> {
    let shape = value(table(), short_name, property)?;
    Outline::try_from(shape).ok()
}

fn value<'a>(
    table: &Table,
    short_name: &str,
    property: impl Fn(&str) -> Option<&'a str>,
) -> Option<u32> {
    table.blocks.get(short_name)?.value(property)
}

fn sturdy_table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| parse(include_str!("../data/sturdy-faces.txt")))
}

/// How much of a face holds another block, as the real client tells them apart.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Support {
    Full = 0,
    Center = 6,
    Rigid = 12,
}

/// Whether the `face` of `state` gives that `support`; `None` for a block the table does not know.
pub(crate) fn supports(
    registry: &BlockRegistry,
    state: BlockState,
    face: Direction,
    support: Support,
) -> Option<bool> {
    let name = registry.short_name(state)?;
    let faces = value(sturdy_table(), name, |key| registry.property(state, key))?;
    let face = match face {
        Direction::Down => 0,
        Direction::Up => 1,
        Direction::North => 2,
        Direction::South => 3,
        Direction::West => 4,
        Direction::East => 5,
    };
    Some(faces & (1 << (support as u32 + face)) != 0)
}

/// The shape of a state of `registry`.
pub fn of_state(registry: &BlockRegistry, state: BlockState) -> Option<Outline> {
    let name = registry.short_name(state)?;
    find(name, |key| registry.property(state, key))
}

/// The boxes of `shape` inside their cell.
pub fn boxes(shape: Outline) -> &'static [[f64; 6]] {
    table()
        .shapes
        .get(usize::from(shape))
        .map_or(&[], Vec::as_slice)
}

/// Pushes `shape` at `pos`, moved by `offset` inside the cell (see
/// [`mako_world_v774::position::outline_offset`]).
pub fn push(shape: Outline, offset: [f64; 3], pos: [i32; 3], out: &mut Vec<Aabb>) {
    let [x, y, z] = pos.map(f64::from);
    let [dx, dy, dz] = offset;
    out.extend(boxes(shape).iter().map(|b| {
        Aabb::new(
            x + (b[0] + dx),
            y + (b[1] + dy),
            z + (b[2] + dz),
            x + (b[3] + dx),
            y + (b[4] + dy),
            z + (b[5] + dz),
        )
    }));
}
/// Every block of the game the outline table knows.
#[cfg(test)]
pub(crate) fn block_names() -> Vec<&'static str> {
    table().blocks.keys().copied().collect()
}
