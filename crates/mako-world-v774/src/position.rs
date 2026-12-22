//! What the client draws and clicks differently from block to block: a number made from the
//! position picks the model variant of blocks like stone and dirt and shifts plants inside
//! their cell. Both formulas are checked against the real client's answers at many positions
//! (`1.21.11-block-probe`).

/// The position's number for block-dependent randomness.
pub fn position_seed(x: i32, y: i32, z: i32) -> i64 {
    let hash = i64::from(x.wrapping_mul(3_129_871))
        ^ i64::from(z).wrapping_mul(116_129_781)
        ^ i64::from(y);
    hash.wrapping_mul(hash)
        .wrapping_mul(42_317_861)
        .wrapping_add(hash.wrapping_mul(11))
        >> 16
}

/// Java's `java.util.Random`, the part model selection uses.
#[derive(Debug, Clone, Copy)]
pub struct JavaRandom(u64);

const MULTIPLIER: u64 = 0x5_DEEC_E66D;
const MASK: u64 = (1 << 48) - 1;

impl JavaRandom {
    pub fn new(seed: i64) -> Self {
        Self((seed as u64 ^ MULTIPLIER) & MASK)
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = self.0.wrapping_mul(MULTIPLIER).wrapping_add(0xB) & MASK;
        (self.0 >> (48 - bits)) as i32
    }

    pub fn next_long(&mut self) -> i64 {
        (i64::from(self.next(32)) << 32).wrapping_add(i64::from(self.next(32)))
    }

    /// `nextInt(bound)`; `bound` must be positive.
    pub fn next_int(&mut self, bound: i32) -> i32 {
        if bound & bound.wrapping_neg() == bound {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits - value <= i32::MAX - (bound - 1) {
                return value;
            }
        }
    }
}

/// How far a block's kind strays from the middle of its cell, sideways and down.
fn offset_range(short_name: &str) -> Option<(f32, f32)> {
    Some(match short_name {
        "short_grass" | "fern" | "short_dry_grass" | "tall_dry_grass" => (0.25, 0.2),
        "small_dripleaf" => (0.25, 0.1),
        "pointed_dripstone" => (0.125, 0.0),
        "mangrove_propagule" | "tall_seagrass" | "dandelion" | "torchflower" | "poppy"
        | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip" | "orange_tulip"
        | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower" | "wither_rose"
        | "lily_of_the_valley" | "sunflower" | "lilac" | "rose_bush" | "peony" | "tall_grass"
        | "large_fern" | "pitcher_plant" | "bamboo_sapling" | "bamboo" | "warped_roots"
        | "nether_sprouts" | "crimson_roots" | "hanging_roots" | "open_eyeblossom"
        | "closed_eyeblossom" => (0.25, 0.0),
        _ => return None,
    })
}

/// The shift of the outline of a block: that of its model, except for the grasses, roots and
/// tall plants, whose outline stays in the middle of the cell.
pub fn outline_offset(short_name: &str, x: i32, z: i32) -> [f64; 3] {
    match short_name {
        "short_grass" | "fern" | "short_dry_grass" | "tall_dry_grass" | "small_dripleaf"
        | "tall_seagrass" | "sunflower" | "lilac" | "rose_bush" | "peony" | "tall_grass"
        | "large_fern" | "pitcher_plant" | "warped_roots" | "nether_sprouts" | "crimson_roots"
        | "hanging_roots" => [0.0; 3],
        _ => block_offset(short_name, x, z),
    }
}

/// The shift of a plant's model inside the cell at `x`, `z`; zero for other blocks.
/// Every height of a column shifts the same way.
pub fn block_offset(short_name: &str, x: i32, z: i32) -> [f64; 3] {
    let Some((sideways, down)) = offset_range(short_name) else {
        return [0.0; 3];
    };
    let seed = position_seed(x, 0, z);
    let fraction = |shift: u32| f64::from(((seed >> shift) & 15) as f32 / 15.0);
    let horizontal = |shift| {
        let limit = f64::from(sideways);
        ((fraction(shift) - 0.5) * 0.5).clamp(-limit, limit)
    };
    [
        horizontal(0),
        (fraction(4) - 1.0) * f64::from(down),
        horizontal(8),
    ]
}
