//! Weather in a 1.21.11 world: the rain and thunder levels the server sends in
//! Game Event packets, rain and snow streaks over the loaded columns, rain
//! splashes and rain sounds around the player, and lightning bolts.
//!
//! The levels, the bolt flash and the sky darkening run on the shared
//! `WeatherState` and renderer of the 1.8.9 client. What differs here is the
//! world: heights come from the 1.21.11 block states, and whether a column
//! gets rain, snow or nothing comes from the name of its biome.

use mako_physics_v774::{BlockKind, BlockPhysicsTable};
use mako_render::{RainColumn, WeatherState};
use mako_world_v774::{BlockRegistry, Section, World};

const REGISTRY_BIOME: &str = "minecraft:worldgen/biome";
const REFRESH_SECONDS: f32 = 0.4;
/// Highest temperature at which precipitation falls as snow.
const SNOW_BELOW: f32 = 0.15;
/// Temperature falls 0.05 for every 40 blocks above this height.
const COLD_START: i32 = 80;
const RAIN_SAMPLES: f32 = 100.0;
/// Rain levels above this count as raining.
const RAINING_ABOVE: f32 = 0.2;
const HEIGHT_BAND: i32 = 10;
const SOUND_UNDER: (&str, f32, f32) = ("weather.rain", 0.2, 1.0);
const SOUND_ABOVE: (&str, f32, f32) = ("weather.rain.above", 0.1, 0.5);
const LIGHTNING_BOLT: &str = "minecraft:lightning_bolt";

/// Game Event reasons that carry weather.
const EVENT_BEGIN_RAINING: u8 = 1;
const EVENT_END_RAINING: u8 = 2;
const EVENT_RAIN_LEVEL: u8 = 7;
const EVENT_THUNDER_LEVEL: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Climate {
    temperature: f32,
    precipitation: bool,
}

const fn climate(temperature: f32) -> Climate {
    Climate {
        temperature,
        precipitation: true,
    }
}

const DRY: Climate = Climate {
    temperature: 2.0,
    precipitation: false,
};

/// Temperature and precipitation of a vanilla 1.21.11 biome by registry name,
/// for a server that sends no biome data. Unknown names get the plains climate.
fn biome_climate(name: &str) -> Climate {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    match name {
        "desert" | "savanna" | "savanna_plateau" | "windswept_savanna" | "badlands"
        | "eroded_badlands" | "wooded_badlands" | "the_void" | "nether_wastes"
        | "soul_sand_valley" | "crimson_forest" | "warped_forest" | "basalt_deltas" | "the_end"
        | "small_end_islands" | "end_midlands" | "end_highlands" | "end_barrens" => DRY,
        "snowy_plains" | "ice_spikes" | "frozen_river" | "frozen_ocean" => climate(0.0),
        "snowy_taiga" => climate(-0.5),
        "grove" => climate(-0.2),
        "snowy_slopes" => climate(-0.3),
        "frozen_peaks" | "jagged_peaks" => climate(-0.7),
        "snowy_beach" => climate(0.05),
        "old_growth_spruce_taiga" | "taiga" => climate(0.25),
        "old_growth_pine_taiga" => climate(0.3),
        "windswept_hills" | "windswept_gravelly_hills" | "windswept_forest" | "stony_shore" => {
            climate(0.2)
        }
        "meadow"
        | "cherry_grove"
        | "river"
        | "warm_ocean"
        | "lukewarm_ocean"
        | "deep_lukewarm_ocean"
        | "ocean"
        | "deep_ocean"
        | "cold_ocean"
        | "deep_frozen_ocean"
        | "deep_cold_ocean"
        | "lush_caves" => climate(0.5),
        "birch_forest" | "old_growth_birch_forest" => climate(0.6),
        "forest" | "flower_forest" | "dark_forest" | "pale_garden" => climate(0.7),
        "mushroom_fields" => climate(0.9),
        "jungle" | "sparse_jungle" | "bamboo_jungle" => climate(0.95),
        "stony_peaks" => climate(1.0),
        _ => climate(0.8),
    }
}

/// The climate the server's registry gives the biome with this id, or the
/// built-in one of its name when the server sends no data.
fn registry_climate(world: &World, id: i32) -> Climate {
    if let Some(info) = world.registries.biome_info(id) {
        return Climate {
            temperature: info.temperature,
            precipitation: info.precipitation,
        };
    }
    world
        .registries
        .name(REGISTRY_BIOME, id)
        .map_or(climate(0.8), biome_climate)
}

/// Whether a block of this kind stops falling rain: it blocks movement or
/// holds fluid.
fn stops_rain(kind: BlockKind) -> bool {
    !matches!(
        kind,
        BlockKind::Air
            | BlockKind::Cobweb
            | BlockKind::PowderSnow
            | BlockKind::SweetBerryBush
            | BlockKind::Climbable
            | BlockKind::LadderNorth
            | BlockKind::LadderSouth
            | BlockKind::LadderEast
            | BlockKind::LadderWest
            | BlockKind::Passable
    )
}

/// Whether precipitation at height `top` in this climate falls as snow.
fn snows_at(climate: Climate, top: i32) -> bool {
    let cold = climate.temperature - (top - COLD_START).max(0) as f32 * 0.05 / 40.0;
    cold < SNOW_BELOW
}

/// Biome names that only exist outside the overworld, where the sky does not
/// follow the weather.
fn overworld_biome(name: &str) -> bool {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    !matches!(
        name,
        "nether_wastes"
            | "soul_sand_valley"
            | "crimson_forest"
            | "warped_forest"
            | "basalt_deltas"
            | "the_end"
            | "small_end_islands"
            | "end_midlands"
            | "end_highlands"
            | "end_barrens"
    )
}

/// The y one above the highest block that stops rain, or the world floor for
/// an empty column. `None` while the column is not loaded.
fn precipitation_height(
    world: &World,
    registry: &BlockRegistry,
    physics: &BlockPhysicsTable,
    x: i32,
    z: i32,
) -> Option<i32> {
    let column = world.column(x >> 4, z >> 4)?;
    let min_y = world.dimension.min_y;
    let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
    let stops = |state| stops_rain(physics.get(registry, state).kind);
    for (index, section) in column.sections.iter().enumerate().rev() {
        let base = min_y + index as i32 * 16;
        if let Section::Uniform(state) = section {
            if stops(*state) {
                return Some(base + 16);
            }
            continue;
        }
        for ly in (0..16).rev() {
            if stops(section.get(lx, ly, lz)) {
                return Some(base + ly as i32 + 1);
            }
        }
    }
    Some(min_y)
}

#[derive(Debug)]
pub struct Weather {
    state: WeatherState,
    columns: Vec<RainColumn>,
    cell: Option<(i32, i32)>,
    radius: i32,
    age: f32,
    wet: bool,
    /// Climate by biome registry id, filled as ids turn up.
    climates: Vec<Option<Climate>>,
    rain_counter: i32,
    rng: u64,
}

impl Default for Weather {
    fn default() -> Self {
        Self {
            state: WeatherState::default(),
            columns: Vec::new(),
            cell: None,
            radius: 0,
            age: 0.0,
            wet: false,
            climates: Vec::new(),
            rain_counter: 0,
            rng: 0x2545_F491_4F6C_DD1D,
        }
    }
}

/// One rain sound to play.
#[derive(Debug, Clone, PartialEq)]
pub struct RainSound {
    pub event: &'static str,
    pub at: [f64; 3],
    pub volume: f32,
    pub pitch: f32,
}

impl Weather {
    /// Forgets everything: a new world, or a new dimension.
    pub fn clear(&mut self) {
        self.state.clear();
        self.columns.clear();
        self.cell = None;
        self.age = 0.0;
        self.wet = false;
        self.rain_counter = 0;
    }

    /// The biome registry changed: ids may name other biomes now.
    pub fn forget_biomes(&mut self) {
        self.climates.clear();
        self.cell = None;
    }

    pub fn state(&self) -> &WeatherState {
        &self.state
    }

    /// Applies a Game Event packet. Returns whether it was about weather.
    pub fn on_game_event(&mut self, reason: u8, value: f32) -> bool {
        if !matches!(
            reason,
            EVENT_BEGIN_RAINING | EVENT_END_RAINING | EVENT_RAIN_LEVEL | EVENT_THUNDER_LEVEL
        ) {
            return false;
        }
        self.state.apply_game_state(reason, value);
        true
    }

    pub fn strike(&mut self, at: [f32; 3]) {
        self.state.strike(at);
    }

    pub fn take_bolts_dirty(&mut self) -> bool {
        self.state.take_bolts_dirty()
    }

    pub fn advance(&mut self, seconds: f32) {
        self.state.advance(seconds);
    }

    pub fn columns(&self) -> &[RainColumn] {
        &self.columns
    }

    pub fn is_lightning(kind_name: Option<&str>) -> bool {
        kind_name == Some(LIGHTNING_BOLT)
    }

    /// Whether the sky follows the weather where the player is: false in the
    /// nether and the end.
    pub fn sky_follows(world: &World, eye: [f32; 3]) -> bool {
        let (x, y, z) = (
            eye[0].floor() as i32,
            eye[1].floor() as i32,
            eye[2].floor() as i32,
        );
        world
            .biome(x, y, z)
            .and_then(|id| world.registries.name(REGISTRY_BIOME, id as i32))
            .is_none_or(overworld_biome)
    }

    fn climate(&mut self, world: &World, id: u32) -> Climate {
        let index = id as usize;
        if let Some(Some(known)) = self.climates.get(index) {
            return *known;
        }
        let found = registry_climate(world, id as i32);
        if index < 4096 {
            if self.climates.len() <= index {
                self.climates.resize(index + 1, None);
            }
            self.climates[index] = Some(found);
        }
        found
    }

    /// Whether rain (not snow) falls on the block at `(x, y, z)`: it is raining, the sky is open
    /// above the block and the biome rains there.
    pub fn rains_on(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        physics: &BlockPhysicsTable,
        [x, y, z]: [i32; 3],
    ) -> bool {
        let view = self.state.view();
        if view.rain <= RAINING_ABOVE || !Self::sky_follows(world, [x as f32, y as f32, z as f32]) {
            return false;
        }
        let Some(top) = precipitation_height(world, registry, physics, x, z) else {
            return false;
        };
        if y < top {
            return false;
        }
        let min_y = world.dimension.min_y;
        let max_y = min_y + world.dimension.height as i32 - 1;
        let Some(biome) = world.biome(x, y.clamp(min_y, max_y), z) else {
            return false;
        };
        let climate = self.climate(world, biome);
        climate.precipitation && !snows_at(climate, y)
    }

    fn collect(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        physics: &BlockPhysicsTable,
        eye: [f32; 3],
    ) {
        self.columns.clear();
        let (cx, cz) = (eye[0].floor() as i32, eye[2].floor() as i32);
        let radius = self.radius;
        let min_y = world.dimension.min_y;
        let max_y = min_y + world.dimension.height as i32 - 1;
        for z in cz - radius..=cz + radius {
            for x in cx - radius..=cx + radius {
                let Some(top) = precipitation_height(world, registry, physics, x, z) else {
                    continue;
                };
                let Some(biome) = world.biome(x, top.clamp(min_y, max_y), z) else {
                    continue;
                };
                let climate = self.climate(world, biome);
                if !climate.precipitation {
                    continue;
                }
                self.columns.push(RainColumn {
                    x,
                    z,
                    top,
                    snow: snows_at(climate, top),
                    sky: world.sky_light(x, top, z).unwrap_or(15),
                    block: world.block_light(x, top, z).unwrap_or(0),
                });
            }
        }
    }

    /// Rebuilds the rain columns around `eye` about every 0.4 seconds, or at
    /// once when the player changes block column. Returns whether the columns
    /// changed and the renderer needs them again.
    #[allow(clippy::too_many_arguments)]
    pub fn refresh(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        physics: &BlockPhysicsTable,
        eye: [f32; 3],
        radius: i32,
        raining: bool,
        dt: f32,
    ) -> bool {
        if !raining {
            let changed = self.wet;
            self.columns.clear();
            self.cell = None;
            self.age = 0.0;
            self.wet = false;
            return changed;
        }
        let cell = (eye[0].floor() as i32, eye[2].floor() as i32);
        self.age += dt;
        if self.wet
            && self.cell == Some(cell)
            && self.radius == radius
            && self.age < REFRESH_SECONDS
        {
            return false;
        }
        self.radius = radius;
        self.cell = Some(cell);
        self.age = 0.0;
        self.wet = true;
        self.collect(world, registry, physics, eye);
        true
    }

    fn roll(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 32) as u32
    }

    fn unit(&mut self) -> f64 {
        f64::from(self.roll() >> 8) / f64::from(1u32 << 24)
    }

    /// A random rain column (not snow) whose top is within a band of `y`.
    fn pick(&mut self, y: f64) -> Option<RainColumn> {
        if self.columns.is_empty() {
            return None;
        }
        let index = self.roll() as usize % self.columns.len();
        let column = self.columns[index];
        let top = f64::from(column.top);
        (!column.snow && (top - y).abs() <= f64::from(HEIGHT_BAND)).then_some(column)
    }

    /// One game tick of rain sound. At most one sound.
    pub fn rain_sound(&mut self, player: [f64; 3], rain: f32) -> Option<RainSound> {
        if rain <= 0.0 || self.columns.is_empty() {
            return None;
        }
        let attempts = (RAIN_SAMPLES * rain * rain) as i32;
        let mut hits = 0u32;
        let mut spot = None;
        for _ in 0..attempts {
            let Some(column) = self.pick(player[1]) else {
                continue;
            };
            hits += 1;
            if self.roll().is_multiple_of(hits) {
                spot = Some(column);
            }
        }
        let column = spot?;
        let roll = (self.roll() % 3) as i32;
        let counter = self.rain_counter;
        self.rain_counter += 1;
        if roll >= counter {
            return None;
        }
        self.rain_counter = 0;
        let at = [
            f64::from(column.x) + self.unit(),
            f64::from(column.top) + 0.1,
            f64::from(column.z) + self.unit(),
        ];
        let cell = player.map(|v| v.floor() as i32);
        let sheltered = self
            .columns
            .iter()
            .any(|c| c.x == cell[0] && c.z == cell[2] && c.top > cell[1]);
        let (event, volume, pitch) = if at[1] > player[1] + 1.0 && sheltered {
            SOUND_ABOVE
        } else {
            SOUND_UNDER
        };
        Some(RainSound {
            event,
            at,
            volume,
            pitch,
        })
    }

    /// Positions for this tick's rain splashes, handed to `emit`. `fancy`
    /// is the graphics setting; fast graphics make half as many.
    pub fn splashes(
        &mut self,
        feet: [f64; 3],
        rain: f32,
        fancy: bool,
        mut emit: impl FnMut([f64; 3]),
    ) {
        let strength = if fancy { rain } else { rain / 2.0 };
        if strength <= 0.0 {
            return;
        }
        for _ in 0..(RAIN_SAMPLES * strength * strength) as u32 {
            let Some(column) = self.pick(feet[1]) else {
                continue;
            };
            emit([
                f64::from(column.x) + self.unit(),
                f64::from(column.top) + 0.1,
                f64::from(column.z) + self.unit(),
            ]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world_v774::Dimension;

    fn column(x: i32, z: i32, top: i32, snow: bool) -> RainColumn {
        RainColumn {
            x,
            z,
            top,
            snow,
            sky: 15,
            block: 0,
        }
    }

    fn raining_on(columns: Vec<RainColumn>) -> Weather {
        Weather {
            columns,
            ..Weather::default()
        }
    }

    #[test]
    fn the_built_in_climates_are_the_real_clients() {
        let data: serde_json::Value = serde_json::from_str(include_str!(
            "../../mako-difftest/traces/1.21.11-sound-music3/registry.json"
        ))
        .unwrap();
        let biomes = data["minecraft:worldgen/biome"].as_object().unwrap();
        assert_eq!(biomes.len(), 65);
        for (name, entry) in biomes {
            let ours = biome_climate(name);
            let rains = entry["has_precipitation"].as_bool().unwrap();
            assert_eq!(ours.precipitation, rains, "{name}");
            if rains {
                let real = entry["temperature"].as_f64().unwrap() as f32;
                assert_eq!(ours.temperature, real, "{name}");
            }
        }
    }

    #[test]
    fn biomes_pick_rain_snow_or_nothing() {
        assert!(!biome_climate("minecraft:desert").precipitation);
        assert!(!biome_climate("minecraft:nether_wastes").precipitation);
        assert!(biome_climate("minecraft:plains").precipitation);
        assert!(biome_climate("minecraft:plains").temperature >= SNOW_BELOW);
        assert!(biome_climate("minecraft:snowy_plains").temperature < SNOW_BELOW);
        assert!(biome_climate("minecraft:frozen_peaks").temperature < SNOW_BELOW);
        // deep_frozen_ocean is 0.5 in the biome data (only the frozen modifier makes ice), so it rains.
        assert!(biome_climate("minecraft:deep_frozen_ocean").temperature >= SNOW_BELOW);
        assert!(biome_climate("some_mod:odd").temperature >= SNOW_BELOW);
    }

    #[test]
    fn snow_starts_below_the_cold_line_and_higher_up() {
        assert!(!snows_at(biome_climate("minecraft:plains"), 64));
        assert!(snows_at(biome_climate("minecraft:snowy_plains"), 64));
        assert!(!snows_at(climate(0.2), 80));
        assert!(snows_at(climate(0.2), 200));
    }

    #[test]
    fn only_overworld_biomes_darken_the_sky() {
        assert!(overworld_biome("minecraft:desert"));
        assert!(!overworld_biome("minecraft:the_end"));
        assert!(!overworld_biome("minecraft:basalt_deltas"));
    }

    #[test]
    fn weather_game_events_set_the_levels_and_others_are_ignored() {
        let mut weather = Weather::default();
        assert!(!weather.on_game_event(3, 1.0));
        assert!(weather.on_game_event(EVENT_BEGIN_RAINING, 0.0));
        assert!(weather.on_game_event(EVENT_RAIN_LEVEL, 0.6));
        assert!(weather.on_game_event(EVENT_THUNDER_LEVEL, 0.4));
        let view = weather.state().view();
        assert_eq!((view.rain, view.thunder), (0.6, 0.4));
        assert!(weather.on_game_event(EVENT_END_RAINING, 0.0));
        for _ in 0..10 {
            weather.advance(1.0);
        }
        assert_eq!(weather.state().view().rain, 0.0);
    }

    #[test]
    fn a_lightning_strike_flashes_and_fades() {
        let mut weather = Weather::default();
        weather.strike([1.0, 64.0, 2.0]);
        assert_eq!(weather.state().bolts().len(), 1);
        weather.advance(1.0);
        assert!(weather.state().bolts().is_empty());
        assert_eq!(weather.state().view().flash, 0.0);
        assert!(Weather::is_lightning(Some("minecraft:lightning_bolt")));
        assert!(!Weather::is_lightning(Some("minecraft:zombie")));
    }

    #[test]
    fn rain_sounds_come_from_nearby_rain_columns_only() {
        let mut weather = Weather::default();
        assert_eq!(weather.rain_sound([0.0, 64.0, 0.0], 1.0), None);
        let mut weather = raining_on(vec![column(0, 0, 64, false), column(1, 0, 200, false)]);
        let mut heard = 0;
        for _ in 0..200 {
            if let Some(sound) = weather.rain_sound([0.5, 64.0, 0.5], 1.0) {
                assert_eq!(sound.event, "weather.rain");
                assert!(sound.at[1] < 70.0, "the column at 200 is out of the band");
                heard += 1;
            }
        }
        assert!(heard > 0);
        weather.columns = vec![column(0, 0, 64, true)];
        assert_eq!(weather.rain_sound([0.5, 64.0, 0.5], 1.0), None);
    }

    #[test]
    fn splashes_follow_rain_strength_and_skip_snow() {
        let mut weather = raining_on(vec![column(0, 0, 64, false)]);
        let mut count = 0;
        weather.splashes([0.5, 64.0, 0.5], 1.0, true, |_| count += 1);
        assert_eq!(count, 100);
        count = 0;
        weather.splashes([0.5, 64.0, 0.5], 1.0, false, |_| count += 1);
        assert_eq!(count, 25);
        weather.splashes([0.5, 64.0, 0.5], 0.0, true, |_| count += 1);
        assert_eq!(count, 25);
        weather.columns = vec![column(0, 0, 64, true)];
        weather.splashes([0.5, 64.0, 0.5], 1.0, true, |_| count += 1);
        assert_eq!(count, 25);
    }

    #[test]
    fn an_unloaded_column_has_no_height() {
        let world = World::new(Dimension::OVERWORLD);
        let registry = BlockRegistry::empty();
        let physics = BlockPhysicsTable::new(&registry);
        assert_eq!(
            precipitation_height(&world, &registry, &physics, 3, 3),
            None
        );
    }

    #[test]
    fn refresh_only_rebuilds_when_it_rains_and_it_is_time() {
        let world = World::new(Dimension::OVERWORLD);
        let registry = BlockRegistry::empty();
        let physics = BlockPhysicsTable::new(&registry);
        let mut weather = Weather::default();
        let eye = [0.0, 70.0, 0.0];
        assert!(!weather.refresh(&world, &registry, &physics, eye, 3, false, 0.1));
        assert!(weather.refresh(&world, &registry, &physics, eye, 3, true, 0.1));
        assert!(!weather.refresh(&world, &registry, &physics, eye, 3, true, 0.1));
        assert!(weather.refresh(&world, &registry, &physics, [20.0, 70.0, 0.0], 3, true, 0.1));
        assert!(weather.refresh(
            &world,
            &registry,
            &physics,
            [20.0, 70.0, 0.0],
            3,
            false,
            0.1
        ));
    }
}
