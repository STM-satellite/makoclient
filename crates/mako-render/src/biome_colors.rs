use std::sync::OnceLock;

use mako_assets::{Image, VersionJar};
use mako_world::biome::biome_climate;

const MAP_SIDE: usize = 256;
const SWAMP: [u8; 2] = [6, 134];
const ROOFED_FOREST: [u8; 2] = [29, 157];
const MESA: [u8; 6] = [37, 38, 39, 165, 166, 167];
const SWAMP_LAND: [u8; 3] = [0x6A, 0x70, 0x39];
const SWAMP_WATER: [u8; 3] = [0xE0, 0xFF, 0xAE];
const MESA_GRASS: [u8; 3] = [0x90, 0x81, 0x4D];
const MESA_FOLIAGE: [u8; 3] = [0x9E, 0x81, 0x4D];
const SWAMP_DARK: [u8; 3] = [0x4C, 0x76, 0x3C];
const ROOFED_ADD: u32 = 0x28340A;
const WHITE: [u8; 3] = [0xFF; 3];
const SWAMP_NOISE_SCALE: f64 = 0.0225;
const SWAMP_NOISE_SPLIT: f64 = -0.1;
const COOLING_START: i32 = 64;
const COOLING_PER_BLOCK: f32 = 0.05 / 30.0;
const TEMPERATURE_NOISE_SCALE: f64 = 1.0 / 8.0;
const TEMPERATURE_NOISE_AMPLITUDE: f64 = 4.0;
const GRASS_NOISE_SEED: i64 = 2345;
const TEMPERATURE_NOISE_SEED: i64 = 1234;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Grass,
    Foliage,
    Water,
}

#[derive(Debug, Clone)]
pub struct BiomeColors {
    table: Box<[[[u8; 3]; 256]; 3]>,
    maps: Box<[Vec<[u8; 3]>; 2]>,
    grass_noise: Simplex,
    temperature_noise: Simplex,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnNoise {
    pub swamp: f64,
    pub temperature: f32,
}

pub(crate) struct JavaRandom(u64);

impl JavaRandom {
    const MULTIPLIER: u64 = 0x5_DEEC_E66D;
    const MASK: u64 = (1 << 48) - 1;

    pub(crate) fn new(seed: i64) -> Self {
        Self((seed as u64 ^ Self::MULTIPLIER) & Self::MASK)
    }

    fn next(&mut self, bits: u32) -> i32 {
        self.0 = self.0.wrapping_mul(Self::MULTIPLIER).wrapping_add(0xB) & Self::MASK;
        (self.0 >> (48 - bits)) as i32
    }

    fn next_double(&mut self) -> f64 {
        let high = i64::from(self.next(26)) << 27;
        (high + i64::from(self.next(27))) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    pub(crate) fn next_int(&mut self, bound: i32) -> i32 {
        if bound & bound.wrapping_neg() == bound {
            return ((i64::from(bound) * i64::from(self.next(31))) >> 31) as i32;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits.wrapping_sub(value).wrapping_add(bound - 1) >= 0 {
                return value;
            }
        }
    }
}

const GRADIENTS: [[f64; 2]; 12] = [
    [1.0, 1.0],
    [-1.0, 1.0],
    [1.0, -1.0],
    [-1.0, -1.0],
    [1.0, 0.0],
    [-1.0, 0.0],
    [1.0, 0.0],
    [-1.0, 0.0],
    [0.0, 1.0],
    [0.0, -1.0],
    [0.0, 1.0],
    [0.0, -1.0],
];

#[derive(Debug, Clone)]
struct Simplex {
    perm: Box<[u8; 512]>,
}

fn floor_toward_minus(value: f64) -> i32 {
    if value > 0.0 {
        value as i32
    } else {
        value as i32 - 1
    }
}

impl Simplex {
    fn new(seed: i64) -> Self {
        let mut random = JavaRandom::new(seed);
        for _ in 0..3 {
            random.next_double();
        }
        let mut perm = Box::new([0u8; 512]);
        for (i, p) in perm.iter_mut().take(256).enumerate() {
            *p = i as u8;
        }
        for i in 0..256 {
            let j = (random.next_int(256 - i as i32) + i as i32) as usize;
            perm.swap(i, j);
            perm[i + 256] = perm[i];
        }
        Self { perm }
    }

    fn corner(&self, gradient: usize, x: f64, y: f64) -> f64 {
        let t = 0.5 - x * x - y * y;
        if t < 0.0 {
            return 0.0;
        }
        let t = t * t;
        let [gx, gy] = GRADIENTS[gradient];
        t * t * (gx * x + gy * y)
    }

    fn value(&self, x: f64, y: f64) -> f64 {
        let sqrt3 = 3.0f64.sqrt();
        let skew = 0.5 * (sqrt3 - 1.0);
        let unskew = (3.0 - sqrt3) / 6.0;
        let s = (x + y) * skew;
        let i = floor_toward_minus(x + s);
        let j = floor_toward_minus(y + s);
        let t = f64::from(i + j) * unskew;
        let x0 = x - (f64::from(i) - t);
        let y0 = y - (f64::from(j) - t);
        let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let x1 = x0 - f64::from(i1 as u8) + unskew;
        let y1 = y0 - f64::from(j1 as u8) + unskew;
        let x2 = x0 - 1.0 + 2.0 * unskew;
        let y2 = y0 - 1.0 + 2.0 * unskew;
        let ii = (i & 255) as usize;
        let jj = (j & 255) as usize;
        let p = &self.perm;
        let g0 = usize::from(p[ii + usize::from(p[jj])]) % 12;
        let g1 = usize::from(p[ii + i1 + usize::from(p[jj + j1])]) % 12;
        let g2 = usize::from(p[ii + 1 + usize::from(p[jj + 1])]) % 12;
        70.0 * (self.corner(g0, x0, y0) + self.corner(g1, x1, y1) + self.corner(g2, x2, y2))
    }
}

fn temperature_noise(noise: &Simplex, x: i32, z: i32) -> f32 {
    (noise.value(
        f64::from(x) * TEMPERATURE_NOISE_SCALE,
        f64::from(z) * TEMPERATURE_NOISE_SCALE,
    ) * TEMPERATURE_NOISE_AMPLITUDE) as f32
}

static TEMPERATURE_NOISE: OnceLock<Simplex> = OnceLock::new();
static SWAMP_NOISE: OnceLock<Simplex> = OnceLock::new();

/// The noise that splits swamp grass into its two colours (the same field in 1.8.9 and 1.21.11).
pub(crate) fn swamp_noise_at(x: i32, z: i32) -> f64 {
    SWAMP_NOISE
        .get_or_init(|| Simplex::new(GRASS_NOISE_SEED))
        .value(
            f64::from(x) * SWAMP_NOISE_SCALE,
            f64::from(z) * SWAMP_NOISE_SCALE,
        )
}

pub fn temperature_at(biome: u8, x: i32, y: i32, z: i32) -> f32 {
    let base = biome_climate(biome).temperature;
    if y <= COOLING_START {
        return base;
    }
    let noise = TEMPERATURE_NOISE.get_or_init(|| Simplex::new(TEMPERATURE_NOISE_SEED));
    cooled(base, temperature_noise(noise, x, z), y)
}

fn cooled(temperature: f32, noise: f32, y: i32) -> f32 {
    if y > COOLING_START {
        temperature - (noise + y as f32 - COOLING_START as f32) * COOLING_PER_BLOCK
    } else {
        temperature
    }
}

fn sample(map: &Image, temperature: f32, rainfall: f32) -> [u8; 3] {
    let temperature = f64::from(temperature.clamp(0.0, 1.0));
    let rainfall = f64::from(rainfall.clamp(0.0, 1.0)) * temperature;
    let x = ((1.0 - temperature) * 255.0) as usize;
    let y = ((1.0 - rainfall) * 255.0) as usize;
    let scale_x = map.width as usize / MAP_SIDE;
    let scale_y = map.height as usize / MAP_SIDE;
    let i = ((y * scale_y) * map.width as usize + x * scale_x) * 4;
    match map.rgba.get(i..i + 3) {
        Some(&[r, g, b]) => [r, g, b],
        _ => WHITE,
    }
}

fn roofed(color: [u8; 3]) -> [u8; 3] {
    let packed = u32::from(color[0]) << 16 | u32::from(color[1]) << 8 | u32::from(color[2]);
    let mixed = ((packed & 0xFE_FEFE) + ROOFED_ADD) >> 1;
    [(mixed >> 16) as u8, (mixed >> 8) as u8, mixed as u8]
}

impl BiomeColors {
    pub fn from_images(grass: &Image, foliage: &Image) -> Option<Self> {
        let valid = |image: &Image| {
            image.width > 0
                && image.width == image.height
                && (image.width as usize).is_multiple_of(MAP_SIDE)
                && image.rgba.len() == (image.width * image.height * 4) as usize
        };
        if !valid(grass) || !valid(foliage) {
            return None;
        }
        let mut table = Box::new([[WHITE; 256]; 3]);
        for id in 0..=255u8 {
            let climate = biome_climate(id);
            let mut grass_color = sample(grass, climate.temperature, climate.rainfall);
            let mut foliage_color = sample(foliage, climate.temperature, climate.rainfall);
            if SWAMP.contains(&id) {
                grass_color = SWAMP_LAND;
                foliage_color = SWAMP_LAND;
            } else if ROOFED_FOREST.contains(&id) {
                grass_color = roofed(grass_color);
            } else if MESA.contains(&id) {
                grass_color = MESA_GRASS;
                foliage_color = MESA_FOLIAGE;
            }
            table[0][usize::from(id)] = grass_color;
            table[1][usize::from(id)] = foliage_color;
            table[2][usize::from(id)] = if SWAMP.contains(&id) {
                SWAMP_WATER
            } else {
                WHITE
            };
        }
        let lookup = |map: &Image| {
            let mut out = vec![WHITE; MAP_SIDE * MAP_SIDE];
            let scale_x = map.width as usize / MAP_SIDE;
            let scale_y = map.height as usize / MAP_SIDE;
            for (index, texel) in out.iter_mut().enumerate() {
                let (x, y) = (index % MAP_SIDE, index / MAP_SIDE);
                let i = ((y * scale_y) * map.width as usize + x * scale_x) * 4;
                if let Some(&[r, g, b]) = map.rgba.get(i..i + 3) {
                    *texel = [r, g, b];
                }
            }
            out
        };
        Some(Self {
            table,
            maps: Box::new([lookup(grass), lookup(foliage)]),
            grass_noise: Simplex::new(GRASS_NOISE_SEED),
            temperature_noise: Simplex::new(TEMPERATURE_NOISE_SEED),
        })
    }

    pub fn color(&self, kind: Kind, biome: u8) -> [u8; 3] {
        self.table[kind as usize][usize::from(biome)]
    }

    pub(crate) fn is_swamp(biome: u8) -> bool {
        SWAMP.contains(&biome)
    }

    pub(crate) fn is_mesa(biome: u8) -> bool {
        MESA.contains(&biome)
    }

    pub(crate) fn swamp_noise(&self, x: i32, z: i32) -> f64 {
        self.grass_noise.value(
            f64::from(x) * SWAMP_NOISE_SCALE,
            f64::from(z) * SWAMP_NOISE_SCALE,
        )
    }

    pub(crate) fn temperature_noise_at(&self, x: i32, z: i32) -> f32 {
        temperature_noise(&self.temperature_noise, x, z)
    }

    pub fn column_noise(&self, x: i32, z: i32) -> ColumnNoise {
        ColumnNoise {
            swamp: self.swamp_noise(x, z),
            temperature: self.temperature_noise_at(x, z),
        }
    }

    fn map_color(&self, kind: Kind, temperature: f32, rainfall: f32) -> [u8; 3] {
        let temperature = f64::from(temperature.clamp(0.0, 1.0));
        let rainfall = f64::from(rainfall.clamp(0.0, 1.0)) * temperature;
        let x = ((1.0 - temperature) * 255.0) as usize;
        let y = ((1.0 - rainfall) * 255.0) as usize;
        self.maps[kind as usize][y * MAP_SIDE + x]
    }

    pub fn blended(
        &self,
        kind: Kind,
        [x, y, z]: [i32; 3],
        biome_at: impl Fn(i32, i32) -> u8,
    ) -> [u8; 3] {
        let mut sum = [0u32; 3];
        for dz in -1..=1 {
            for dx in -1..=1 {
                let (cx, cz) = (x + dx, z + dz);
                let color = self.color_at(kind, biome_at(cx, cz), y, self.column_noise(cx, cz));
                for (total, channel) in sum.iter_mut().zip(color) {
                    *total += u32::from(channel);
                }
            }
        }
        sum.map(|total| (total / 9) as u8)
    }

    pub fn color_at(&self, kind: Kind, biome: u8, y: i32, noise: ColumnNoise) -> [u8; 3] {
        if kind == Kind::Water || MESA.contains(&biome) {
            return self.color(kind, biome);
        }
        if SWAMP.contains(&biome) {
            return if kind == Kind::Grass && noise.swamp < SWAMP_NOISE_SPLIT {
                SWAMP_DARK
            } else {
                SWAMP_LAND
            };
        }
        if y <= COOLING_START {
            return self.color(kind, biome);
        }
        let climate = biome_climate(biome);
        let temperature = cooled(climate.temperature, noise.temperature, y);
        let color = self.map_color(kind, temperature, climate.rainfall);
        if kind == Kind::Grass && ROOFED_FOREST.contains(&biome) {
            roofed(color)
        } else {
            color
        }
    }
}

static COLORS: OnceLock<BiomeColors> = OnceLock::new();

pub fn installed() -> Option<&'static BiomeColors> {
    COLORS.get()
}

pub fn install(colors: BiomeColors) -> bool {
    COLORS.set(colors).is_ok()
}

pub fn install_from_images(grass: &Image, foliage: &Image) {
    if COLORS.get().is_some() {
        return;
    }
    match BiomeColors::from_images(grass, foliage) {
        Some(colors) => {
            install(colors);
        }
        None => log::warn!("the biome colour maps are not square, plains colours are used"),
    }
}

pub fn install_from_jar(jar: &mut VersionJar) {
    if COLORS.get().is_some() {
        return;
    }
    match jar.biome_colormaps() {
        Ok((grass, foliage)) => install_from_images(&grass, &foliage),
        Err(error) => {
            log::warn!("cannot load the biome colour maps, plains colours are used: {error}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(f: impl Fn(usize, usize) -> [u8; 3]) -> Image {
        let mut rgba = Vec::with_capacity(MAP_SIDE * MAP_SIDE * 4);
        for y in 0..MAP_SIDE {
            for x in 0..MAP_SIDE {
                let [r, g, b] = f(x, y);
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        Image {
            width: MAP_SIDE as u32,
            height: MAP_SIDE as u32,
            rgba,
        }
    }

    fn colors() -> BiomeColors {
        let grass = map(|x, y| [x as u8, y as u8, 1]);
        let foliage = map(|x, y| [x as u8, y as u8, 2]);
        BiomeColors::from_images(&grass, &foliage).unwrap()
    }

    #[test]
    fn plains_reads_the_map_at_temperature_and_rainfall() {
        let c = colors();
        assert_eq!(c.color(Kind::Grass, 1), [50, 173, 1]);
        assert_eq!(c.color(Kind::Foliage, 1), [50, 173, 2]);
    }

    #[test]
    fn blended_colour_averages_the_nine_surrounding_columns() {
        let c = colors();
        let plains = c.color(Kind::Foliage, 1);
        assert_eq!(c.blended(Kind::Foliage, [5, 64, 5], |_, _| 1), plains);
        let desert = c.color(Kind::Foliage, 2);
        let mixed = c.blended(Kind::Foliage, [5, 64, 5], |x, _| if x < 5 { 2 } else { 1 });
        for channel in 0..3 {
            let expected = (3 * u32::from(desert[channel]) + 6 * u32::from(plains[channel])) / 9;
            assert_eq!(u32::from(mixed[channel]), expected);
        }
    }

    #[test]
    fn desert_and_snow_sit_at_the_map_corners() {
        let c = colors();
        assert_eq!(c.color(Kind::Grass, 2), [0, 255, 1]);
        assert_eq!(c.color(Kind::Grass, 12), [255, 255, 1]);
        assert_eq!(c.color(Kind::Grass, 30), [255, 255, 1]);
    }

    #[test]
    fn swamp_and_mesa_have_fixed_colours() {
        let c = colors();
        for id in [6, 134] {
            assert_eq!(c.color(Kind::Grass, id), [0x6A, 0x70, 0x39]);
            assert_eq!(c.color(Kind::Foliage, id), [0x6A, 0x70, 0x39]);
            assert_eq!(c.color(Kind::Water, id), [0xE0, 0xFF, 0xAE]);
        }
        for id in [37, 38, 39, 165, 166, 167] {
            assert_eq!(c.color(Kind::Grass, id), [0x90, 0x81, 0x4D]);
            assert_eq!(c.color(Kind::Foliage, id), [0x9E, 0x81, 0x4D]);
        }
        assert_eq!(c.color(Kind::Water, 1), WHITE);
    }

    #[test]
    fn roofed_forest_darkens_the_grass_only() {
        let c = colors();
        let plain = sample(&map(|x, y| [x as u8, y as u8, 1]), 0.7, 0.8);
        let expected = roofed(plain);
        assert_eq!(c.color(Kind::Grass, 29), expected);
        assert_eq!(
            c.color(Kind::Foliage, 29),
            sample(&map(|x, y| [x as u8, y as u8, 2]), 0.7, 0.8)
        );
        assert!(expected[0] < plain[0] || expected[1] < plain[1]);
    }

    #[test]
    fn roofed_mix_matches_the_halved_sum() {
        assert_eq!(roofed([0x91, 0xBD, 0x59]), [0x5C, 0x78, 0x31]);
    }

    #[test]
    fn java_random_matches_the_known_sequence() {
        let mut random = JavaRandom::new(0);
        assert_eq!(random.next_int(100), 60);
        assert_eq!(random.next_int(100), 48);
        let mut random = JavaRandom::new(42);
        assert_eq!(random.next(32), -1170105035);
    }

    #[test]
    fn simplex_noise_stays_in_range_and_is_smooth() {
        let noise = Simplex::new(GRASS_NOISE_SEED);
        let mut low = 0.0f64;
        let mut high = 0.0f64;
        for i in 0..2000 {
            let v = noise.value(f64::from(i) * 0.37, f64::from(i) * -0.21);
            low = low.min(v);
            high = high.max(v);
        }
        assert!(low < -0.5 && high > 0.5 && low >= -1.01 && high <= 1.01);
        let a = noise.value(10.0, 10.0);
        let b = noise.value(10.001, 10.0);
        assert!((a - b).abs() < 0.01);
    }

    #[test]
    fn swamp_grass_switches_colour_by_the_noise_field() {
        let c = colors();
        let dark = ColumnNoise {
            swamp: -0.5,
            temperature: 0.0,
        };
        let light = ColumnNoise {
            swamp: 0.5,
            temperature: 0.0,
        };
        assert_eq!(c.color_at(Kind::Grass, 6, 62, dark), SWAMP_DARK);
        assert_eq!(c.color_at(Kind::Grass, 6, 62, light), SWAMP_LAND);
        assert_eq!(c.color_at(Kind::Foliage, 6, 62, dark), SWAMP_LAND);
        let mut both = [false; 2];
        for x in 0..400 {
            let n = c.column_noise(x * 7, x * 3);
            both[usize::from(c.color_at(Kind::Grass, 6, 62, n) == SWAMP_DARK)] = true;
        }
        assert_eq!(both, [true, true]);
    }

    #[test]
    fn grass_cools_above_sea_level() {
        let c = colors();
        let flat = ColumnNoise {
            swamp: 0.0,
            temperature: 0.0,
        };
        assert_eq!(
            c.color_at(Kind::Grass, 1, 64, flat),
            c.color(Kind::Grass, 1)
        );
        let high = c.color_at(Kind::Grass, 1, 160, flat);
        assert!(high[0] > c.color(Kind::Grass, 1)[0], "{high:?}");
        assert_eq!(
            c.color_at(Kind::Grass, 37, 160, flat),
            c.color(Kind::Grass, 37)
        );
    }

    #[test]
    fn the_temperature_cools_only_above_sea_level() {
        assert_eq!(temperature_at(1, 10, 64, 10), 0.8);
        assert!(temperature_at(1, 10, 120, 10) < 0.8);
        assert!(temperature_at(1, 10, 200, 10) < temperature_at(1, 10, 120, 10));
    }

    #[test]
    fn maps_with_a_wrong_size_are_rejected() {
        let bad = Image {
            width: 100,
            height: 100,
            rgba: vec![0; 40000],
        };
        assert!(BiomeColors::from_images(&bad, &bad).is_none());
    }
}
