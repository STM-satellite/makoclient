//! How primed TNT looks while its fuse burns. Everything here is measured on the real 1.21.11
//! client (`1.21.11-shots-tnt-falling`, run 51072270521: the matrix and the overlay of each TNT,
//! and its picture).

/// The fuse of a TNT the server says nothing about, in ticks: the server left it out for the TNT
/// summoned with 80, and only for that one.
pub const DEFAULT_FUSE: i32 = 80;

/// The swelling starts with this many ticks left.
const SWELL_TICKS: f32 = 10.0;
/// How much larger the block would be at the very end.
const SWELL: f32 = 0.3;
/// Ticks a flash lasts, and the pause after it.
const FLASH_TICKS: f32 = 5.0;

/// How far a flash is mixed from the block's colour to white.
pub const FLASH_MIX: f32 = 0.755;

/// The size of the block with `left` ticks of fuse left, around its middle.
///
/// The nine recorded sizes from 9 ticks (1.00003) to 1 tick (1.19683) are `1 + a * (1 - left /
/// b)^n`; a fit with all three free gives a = 0.3, b = 10 and n = 4 with an error under 1e-5.
pub fn swell(left: f32) -> f32 {
    let burnt = (1.0 - left / SWELL_TICKS).clamp(0.0, 1.0);
    1.0 + SWELL * burnt.powi(4)
}

/// Whether the block is white with `left` ticks of fuse left: recorded white at 80, 30, 24, 21,
/// 20, 14 to 10 and 4 to 1, and plain at 29, 25, 19, 16, 15 and 9 to 5.
pub fn flashes(left: f32) -> bool {
    left >= 0.0 && ((left / FLASH_TICKS) as i32) % 2 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_is_the_recorded_one() {
        for (left, size) in [
            (80.0, 1.0),
            (10.0, 1.0),
            (9.0, 1.00003),
            (8.0, 1.00048),
            (7.0, 1.00243),
            (6.0, 1.00768),
            (5.0, 1.01875),
            (4.0, 1.03888),
            (3.0, 1.07203),
            (2.0, 1.12288),
            (1.0, 1.19683),
        ] {
            assert!((swell(left) - size).abs() < 1e-5, "{left}: {}", swell(left));
        }
    }

    #[test]
    fn the_flashes_are_the_recorded_ones() {
        for left in [80, 30, 24, 21, 20, 14, 13, 12, 11, 10, 4, 3, 2, 1] {
            assert!(flashes(left as f32), "{left}");
        }
        for left in [29, 25, 19, 16, 15, 9, 8, 7, 6, 5] {
            assert!(!flashes(left as f32), "{left}");
        }
    }

    #[test]
    fn a_senseless_fuse_stays_finite() {
        for left in [f32::MIN, -1.0, f32::MAX] {
            assert!((1.0..=1.3).contains(&swell(left)));
        }
        assert!(!flashes(f32::MIN));
    }
}
