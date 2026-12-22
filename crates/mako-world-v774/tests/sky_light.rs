//! Sky light where a vanilla 1.21.11 server sends nothing, against what the real client read at
//! the same places (oracle scenarios `1.21.11-sky-light-dimension`; the `.bin` files are the
//! chunk packets that server sent).
#![allow(clippy::unwrap_used)]

use mako_protocol::Packet;
use mako_protocol::v774::chunk::{ChunkData, LIGHT_ARRAY_BYTES, LightData};
use mako_protocol::v774::play::clientbound::UpdateLight;
use mako_world_v774::{Dimension, World};

const OVERWORLD: &[u8] = include_bytes!("data/chunk_sky_overworld.bin");
const GAP: &[u8] = include_bytes!("data/chunk_sky_gap.bin");
const NETHER: &[u8] = include_bytes!("data/chunk_sky_nether.bin");

fn loaded(packet: &[u8], dimension: Dimension, has_sky_light: bool) -> World {
    let mut world = World::new(dimension);
    world.set_has_sky_light(has_sky_light);
    world
        .load_chunk(&ChunkData::decode(packet).unwrap())
        .unwrap();
    world
}

/// The light update of one light section of the recorded column: `level` in every cell, or
/// the empty mask when there is none.
fn sky_update(world: &mut World, y: i32, level: Option<u8>) {
    let bit = 1i64 << world.dimension.light_section_index(y).unwrap().0;
    let light = match level {
        Some(level) => LightData {
            sky_mask: vec![bit],
            sky: vec![vec![level * 0x11; LIGHT_ARRAY_BYTES]],
            ..LightData::default()
        },
        None => LightData {
            empty_sky_mask: vec![bit],
            ..LightData::default()
        },
    };
    assert_eq!(
        world.apply_light_update(&UpdateLight {
            chunk_x: 250,
            chunk_z: 0,
            light,
        }),
        Ok(true)
    );
}

#[test]
fn unsent_sky_sections_read_as_in_the_real_client() {
    let world = loaded(OVERWORLD, Dimension::OVERWORLD, true);
    // The server sent sky light for y -16..=31 alone. Below it the real client carries the
    // lowest section's bottom layer down, above it everything is open sky.
    for (x, y, level) in [
        (4002, -65, 10),
        (4002, -50, 10),
        (4002, 2, 10),
        (4002, 3, 0),
        (4002, 4, 15),
        (4002, 32, 15),
        (4002, 99, 15),
        (4002, 200, 15),
        (4002, 319, 15),
        (4002, 335, 15),
        (4004, -40, 12),
    ] {
        assert_eq!(world.sky_light(x, y, 2), Some(level), "{x} {y}");
        assert_eq!(world.block_light(x, y, 2), Some(0), "{x} {y}");
    }
}

#[test]
fn unsent_sections_between_two_lit_ones_read_the_upper_ones_bottom_layer() {
    // The same platform with a second one at y 200: data for -16..=31 and 176..=223 alone.
    let world = loaded(GAP, Dimension::OVERWORLD, true);
    for (y, level) in [
        (-65, 10),
        (4, 10),
        (32, 10),
        (100, 10),
        (184, 10),
        (200, 0),
        (201, 15),
        (300, 15),
    ] {
        assert_eq!(world.sky_light(4002, y, 2), Some(level), "{y}");
    }
}

#[test]
fn a_dimension_without_sky_light_has_none_anywhere() {
    let world = loaded(NETHER, Dimension::NETHER, false);
    for y in [0, 31, 64, 99, 200, 255] {
        assert_eq!(world.sky_light(4002, y, 2), Some(0), "{y}");
    }
    for (y, level) in [(0, 0), (31, 15), (32, 14), (64, 4), (99, 7), (200, 0)] {
        assert_eq!(world.block_light(4002, y, 2), Some(level), "{y}");
    }
}

#[test]
fn a_light_update_changes_what_the_unsent_sections_below_it_read() {
    let mut world = loaded(OVERWORLD, Dimension::OVERWORLD, true);
    sky_update(&mut world, 150, Some(3));
    assert_eq!(world.sky_light(4002, 150, 2), Some(3));
    assert_eq!(world.sky_light(4002, 40, 2), Some(3));
    assert_eq!(world.sky_light(4002, 160, 2), Some(15));
    assert_eq!(world.sky_light(4002, 4, 2), Some(15));
    sky_update(&mut world, 150, None);
    assert_eq!(world.sky_light(4002, 150, 2), Some(0));
    assert_eq!(world.sky_light(4002, 40, 2), Some(0));
    assert_eq!(world.sky_light(4002, 160, 2), Some(15));
}

#[test]
fn relighting_an_unsent_section_keeps_the_rest_of_it() {
    let mut world = loaded(OVERWORLD, Dimension::OVERWORLD, true);
    assert!(world.set_block(4002, 200, 2, 1));
    world.relight_sky_box([4002, 200, 2], [4002, 200, 2], 1, &|state| state != 0);
    assert_eq!(world.sky_light(4002, 200, 2), Some(0));
    assert_eq!(world.sky_light(4002, 199, 2), Some(14));
    assert_eq!(world.sky_light(4014, 195, 14), Some(15));
}
