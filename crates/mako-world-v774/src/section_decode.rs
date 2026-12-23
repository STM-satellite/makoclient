//! Turns a chunk packet's block container into a [`Section`].

use mako_protocol::v774::chunk::{Palette, PalettedContainer, SECTION_BLOCKS};

use crate::{AIR, BlockState, SMALL_PALETTE, Section};

/// `None` when an index is outside the palette or a used state id is negative.
pub(crate) fn section_from_container(blocks: &PalettedContainer) -> Option<Section> {
    match &blocks.palette {
        Palette::Single(id) => Some(Section::Uniform(BlockState::try_from(*id).ok()?)),
        Palette::Indirect(ids) if (1..=8).contains(&blocks.bits) => {
            from_byte_indices(usize::from(blocks.bits), ids, &blocks.data)
        }
        _ => from_cells(blocks),
    }
}

fn from_cells(blocks: &PalettedContainer) -> Option<Section> {
    let mut states = Box::new([AIR; SECTION_BLOCKS]);
    for (i, state) in states.iter_mut().enumerate() {
        *state = BlockState::try_from(blocks.get(i)?).ok()?;
    }
    Some(Section::from_states(&states))
}

fn from_byte_indices(bits: usize, ids: &[i32], data: &[i64]) -> Option<Section> {
    let per_long = 64 / bits;
    if data.len() < SECTION_BLOCKS.div_ceil(per_long) {
        return None;
    }
    let mask = (1u64 << bits) - 1;
    let mut indices = Box::new([0u8; SECTION_BLOCKS]);
    let mut used = [false; SMALL_PALETTE];
    for (cells, &long) in indices.chunks_mut(per_long).zip(data) {
        let mut rest = long as u64;
        for index in cells {
            *index = (rest & mask) as u8;
            used[usize::from(*index)] = true;
            rest >>= bits;
        }
    }

    // Servers may send unused or repeated entries, which `Section` does not allow.
    let mut palette = Vec::with_capacity(ids.len().min(SMALL_PALETTE));
    let mut renumber = [0u8; SMALL_PALETTE];
    let mut renumbered = false;
    for wire in (0..SMALL_PALETTE).filter(|&wire| used[wire]) {
        let state = BlockState::try_from(*ids.get(wire)?).ok()?;
        let slot = palette
            .iter()
            .position(|&known| known == state)
            .unwrap_or_else(|| {
                palette.push(state);
                palette.len() - 1
            });
        renumber[wire] = slot as u8;
        renumbered |= slot != wire;
    }
    if let [only] = palette[..] {
        return Some(Section::Uniform(only));
    }
    if renumbered {
        for index in indices.iter_mut() {
            *index = renumber[usize::from(*index)];
        }
    }
    Some(Section::Palette { palette, indices })
}

#[cfg(test)]
mod tests {
    use mako_protocol::codec::{write_i64, write_u8, write_var_int};

    use super::*;
    use crate::tests::assert_canonical;

    fn container(bits: u8, ids: Option<&[i32]>, raw: impl Fn(usize) -> u64) -> PalettedContainer {
        let mut bytes = Vec::new();
        write_u8(&mut bytes, bits);
        if let Some(ids) = ids {
            write_var_int(&mut bytes, ids.len() as i32);
            for &id in ids {
                write_var_int(&mut bytes, id);
            }
        }
        let per_long = 64 / usize::from(bits);
        for long in 0..SECTION_BLOCKS.div_ceil(per_long) {
            let mut value = 0u64;
            for slot in 0..per_long {
                let i = long * per_long + slot;
                if i < SECTION_BLOCKS {
                    value |= raw(i) << (slot * usize::from(bits));
                }
            }
            write_i64(&mut bytes, value as i64);
        }
        PalettedContainer::read(&mut bytes.as_slice(), SECTION_BLOCKS, 9).unwrap()
    }

    fn check(blocks: &PalettedContainer) -> Section {
        let cells: Vec<BlockState> = (0..SECTION_BLOCKS)
            .map(|i| BlockState::try_from(blocks.get(i).unwrap()).unwrap())
            .collect();
        let section = section_from_container(blocks).unwrap();
        assert_canonical(&section, cells.as_slice().try_into().unwrap());
        section
    }

    fn scattered(i: usize) -> usize {
        (i.wrapping_mul(2_654_435_761) >> 7) ^ i
    }

    #[test]
    fn every_palette_width_reads_the_same_blocks_as_the_packet() {
        for bits in 1..=8u8 {
            let len = 1usize << bits;
            let ids: Vec<i32> = (0..len as i32).map(|id| id * 3 + 1).collect();
            let section = check(&container(bits, Some(&ids), |i| {
                (scattered(i) % len) as u64
            }));
            assert!(matches!(section, Section::Palette { .. }), "{bits} bits");
        }
    }

    #[test]
    fn direct_states_read_the_same_blocks_as_the_packet() {
        let many = check(&container(15, None, |i| i as u64));
        assert!(matches!(many, Section::Direct(_)));
        let few = check(&container(15, None, |i| (i % 7) as u64));
        assert!(matches!(few, Section::Palette { .. }));
    }

    #[test]
    fn unused_and_repeated_palette_entries_are_dropped() {
        let ids = [40, 7, 40, 9, 7, -1, 12];
        let section = check(&container(4, Some(&ids), |i| [1, 2, 0, 4, 6][i % 5]));
        assert!(matches!(&section, Section::Palette { palette, .. } if palette.len() == 3));
        assert_eq!(
            check(&container(4, Some(&ids), |i| [0, 2][i % 2])),
            Section::Uniform(40)
        );
    }

    #[test]
    fn bad_indices_and_negative_states_are_refused() {
        let past_the_palette = container(4, Some(&[1, 2]), |i| u64::from(i == 4095) * 2);
        assert!(section_from_container(&past_the_palette).is_none());
        let negative = container(4, Some(&[1, -5]), |i| u64::from(i == 9));
        assert!(section_from_container(&negative).is_none());
        let mut short = container(4, Some(&[1, 2]), |_| 0);
        short.data.pop();
        assert!(section_from_container(&short).is_none());
    }
}
