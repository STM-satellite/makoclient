//! The right clicks a block or the held item takes, so that nothing is placed: the real client's
//! own answer for every block and item, written by `tools/gen-click-table.py` from the oracle's
//! probe.

use std::sync::OnceLock;

use mako_world_v774::{BlockRegistry, BlockState};
use rustc_hash::FxHashMap;

use crate::outline::{Block, parse_block};

/// How a taken click ends for the real client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    /// It swings.
    Swing,
    /// Nothing more: no swing and no use of the item.
    Consume,
    /// The server swings the arm (beds).
    ServerSwing,
}

#[derive(Default)]
struct Table {
    items: FxHashMap<&'static str, u16>,
    /// The items each map takes, by item number.
    maps: Vec<FxHashMap<u16, Click>>,
    blocks: FxHashMap<&'static str, Block>,
}

fn parse_map(text: &str) -> FxHashMap<u16, Click> {
    let mut map = FxHashMap::default();
    for entry in text.split(' ').filter(|entry| !entry.is_empty()) {
        let (kind, ranges) = entry.split_at(1);
        let click = match kind {
            "S" => Click::Swing,
            "C" => Click::Consume,
            _ => Click::ServerSwing,
        };
        for range in ranges.split(',') {
            let (first, last) = range.split_once('-').unwrap_or((range, range));
            if let (Ok(first), Ok(last)) = (first.parse::<u16>(), last.parse::<u16>()) {
                map.extend((first..=last).map(|item| (item, click)));
            }
        }
    }
    map
}

fn parse(text: &'static str) -> Table {
    let mut table = Table::default();
    let mut lines = text.lines();
    table.items = lines
        .next()
        .into_iter()
        .flat_map(|names| names.split(' '))
        .zip(0u16..)
        .collect();
    for line in lines {
        if let Some(map) = line.strip_prefix('=') {
            table.maps.push(parse_map(map));
        } else if let Some((name, block)) = parse_block(line) {
            table.blocks.insert(name, block);
        }
    }
    table
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| parse(include_str!("../data/clicks.txt")))
}

/// What a right click on `state` with `item` (`None` for the empty hand) does before anything
/// is placed; `None` when neither the block nor the item takes it.
pub fn click(registry: &BlockRegistry, state: BlockState, item: Option<&str>) -> Option<Click> {
    let name = registry.short_name(state)?;
    click_on(name, |key| registry.property(state, key), item)
}

/// [`click`] for a block called `short_name` whose properties `property` answers.
pub fn click_on<'a>(
    short_name: &str,
    property: impl Fn(&str) -> Option<&'a str>,
    item: Option<&str>,
) -> Option<Click> {
    let table = table();
    let map = table.blocks.get(short_name)?.value(property)?;
    let item = item.map_or("-", |item| item.strip_prefix("minecraft:").unwrap_or(item));
    table
        .maps
        .get(map as usize)?
        .get(table.items.get(item)?)
        .copied()
}
