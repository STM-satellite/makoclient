//! Background music of the 1.21.11 game: which track the place asks for, the
//! timers between tracks, the fade of the music volume and the toast that
//! names the track.

use mako_audio::{Frequency, Track, TrackMusic};
use mako_particles::Rng;
use mako_render::{Ui, Weight, rgb};
use mako_world_v774::RegistryLookups;
use mako_world_v774::environment::{Attributes, MusicEntry, VolumeChange};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use crate::v774_containers::{ContainerTextures, Sprite};
use crate::v774_sounds::Sounds;

const TICK_SECONDS: f32 = 0.05;
const MAX_TICKS_PER_FRAME: u32 = 5;
/// The toast slides for 600 ms and stays five seconds (fitted to frames of the real client).
const TOAST_SLIDE: f32 = 0.6;
const TOAST_SHOWN: f32 = 5.0;
const TOAST_HEIGHT: f32 = 30.0;
const TOAST_PAD: f32 = 30.0;
const TOAST_TAIL: f32 = 8.0;
const TOAST_BORDER: f32 = 4.0;
const TOAST_TEXT_SIZE: f32 = 8.0;
const TOAST_TEXT_COLOR: u32 = 0xd1d1d1;
const TOAST_SHADOW_COLOR: u32 = 0x343434;
const ICON_AT: f32 = 7.0;
const ICON_SIZE: f32 = 16.0;
const ICON_FRAMES: u128 = 8;
const ICON_FRAME_MS: u128 = 100;
/// The note's tint, one colour blending into the next each second of toast on screen. Solved from
/// the frames of oracle run 50916215199: twelve colours, a straight blend and 1000 ms fit them;
/// holding or easing between colours does not.
const NOTE_COLORS: [u32; 12] = [
    0xc5c2c0, 0x49e00f, 0x4a57d2, 0x1cc3bf, 0x7a9c15, 0xa0fd26, 0x3e104b, 0x369e25, 0x31acd2,
    0xdd382f, 0xf763ee, 0xe6e6e4,
];
const TOAST_MODE_NEVER: i32 = 0;
const TOAST_MODE_ALWAYS: i32 = 2;
const BIOME_REGISTRY: &str = "minecraft:worldgen/biome";
const DIMENSION_REGISTRY: &str = "minecraft:dimension_type";
const MAX_SOUND_NAMES: usize = 512;
const WATER_BIOMES: [&str; 9] = [
    "ocean",
    "deep_ocean",
    "cold_ocean",
    "deep_cold_ocean",
    "lukewarm_ocean",
    "deep_lukewarm_ocean",
    "warm_ocean",
    "river",
    "frozen_river",
];
pub const BOSS_MUSIC_FLAG: u8 = 0x02;

/// The tracks a place offers: the usual one, and the ones that stand in for
/// it in creative mode and with the eyes under water.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlaceTracks {
    pub default: Option<Track>,
    pub creative: Option<Track>,
    pub underwater: Option<Track>,
}

/// The music and music volume of where the player is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub tracks: PlaceTracks,
    pub volume: f32,
}

impl Default for Place {
    fn default() -> Self {
        Self::builtin(None, false)
    }
}

impl Place {
    /// The vanilla data, for a server that leaves it out because it expects
    /// the client to know it (our own integrated server).
    pub fn builtin(biome: Option<&str>, in_end: bool) -> Self {
        let biome = biome.map(short).unwrap_or_default();
        let only = |track| PlaceTracks {
            default: Some(track),
            ..PlaceTracks::default()
        };
        let silent = biome == "pale_garden" && !in_end;
        let tracks = if in_end {
            only(Track::END)
        } else if silent {
            PlaceTracks::default()
        } else if let Some(event) = biome_track(biome) {
            only(Track::biome(event))
        } else {
            PlaceTracks {
                default: Some(Track::GAME),
                creative: Some(Track::CREATIVE),
                underwater: WATER_BIOMES.contains(&biome).then_some(Track::UNDERWATER),
            }
        };
        Self {
            tracks,
            volume: if biome == "pale_garden" { 0.0 } else { 1.0 },
        }
    }
}

/// What one registry entry changes of the music.
#[derive(Debug, Clone, Copy, Default)]
struct Layer {
    tracks: Option<PlaceTracks>,
    volume: Option<VolumeChange>,
}

/// Sound event names from the server, kept for the life of the process so a
/// track can be copied around every frame. Bounded: further names are refused.
fn intern(name: &str) -> Option<&'static str> {
    static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = names.get(name) {
        return Some(known);
    }
    if names.len() >= MAX_SOUND_NAMES {
        return None;
    }
    let kept: &'static str = Box::leak(name.into());
    names.insert(kept);
    Some(kept)
}

fn layer(attributes: &Attributes) -> Layer {
    let track = |entry: &Option<MusicEntry>| {
        let entry = entry.as_ref()?;
        Some(Track::new(
            intern(&entry.sound)?,
            entry.min_delay,
            entry.max_delay,
            entry.replace_current,
        ))
    };
    Layer {
        tracks: attributes.music.as_ref().map(|music| PlaceTracks {
            default: track(&music.default),
            creative: track(&music.creative),
            underwater: track(&music.underwater),
        }),
        volume: attributes.music_volume,
    }
}

/// The music of every biome and dimension type the server described.
#[derive(Debug, Default)]
pub struct Places {
    biomes: Vec<Option<Layer>>,
    dimension_types: Vec<Layer>,
}

impl Places {
    pub fn new(registries: &RegistryLookups) -> Self {
        let count = |name| registries.entries(name) as i32;
        Self {
            biomes: (0..count(BIOME_REGISTRY))
                .map(|id| {
                    registries
                        .biome_info(id)
                        .map(|info| layer(&info.attributes))
                })
                .collect(),
            dimension_types: (0..count(DIMENSION_REGISTRY))
                .map(|id| {
                    registries
                        .dimension_attributes(id)
                        .map(layer)
                        .unwrap_or_default()
                })
                .collect(),
        }
    }

    /// The biome's attributes over the dimension type's. `name` and `in_end`
    /// stand in when the server sent no data.
    pub fn at(
        &self,
        dimension_type: i32,
        biome: Option<i32>,
        name: Option<&str>,
        in_end: bool,
    ) -> Place {
        let biome = biome
            .and_then(|id| self.biomes.get(usize::try_from(id).ok()?))
            .copied()
            .flatten();
        let Some(biome) = biome else {
            return Place::builtin(name, in_end);
        };
        let dimension = usize::try_from(dimension_type)
            .ok()
            .and_then(|id| self.dimension_types.get(id))
            .copied()
            .unwrap_or_default();
        let volume = [dimension.volume, biome.volume]
            .into_iter()
            .flatten()
            .fold(1.0, |below, change| change.apply(below));
        Place {
            tracks: biome.tracks.or(dimension.tracks).unwrap_or_default(),
            volume,
        }
    }
}

/// What the game knows when it picks a track.
#[derive(Debug, Clone, Copy, Default)]
pub struct Situation {
    pub in_world: bool,
    /// The level is the End dimension.
    pub in_end: bool,
    pub creative: bool,
    pub eyes_in_water: bool,
    pub boss_music: bool,
    pub place: Place,
}

/// The track and the music volume the place asks for, `None` for silence.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wanted {
    pub track: Track,
    pub gain: f32,
}

fn biome_track(name: &str) -> Option<&'static str> {
    Some(match name {
        "forest" | "birch_forest" | "old_growth_birch_forest" | "dark_forest" => {
            "music.overworld.forest"
        }
        "flower_forest" => "music.overworld.flower_forest",
        "old_growth_pine_taiga" | "old_growth_spruce_taiga" => "music.overworld.old_growth_taiga",
        "swamp" | "mangrove_swamp" => "music.overworld.swamp",
        "jungle" => "music.overworld.jungle",
        "sparse_jungle" => "music.overworld.sparse_jungle",
        "bamboo_jungle" => "music.overworld.bamboo_jungle",
        "desert" => "music.overworld.desert",
        "badlands" | "eroded_badlands" | "wooded_badlands" => "music.overworld.badlands",
        "meadow" => "music.overworld.meadow",
        "cherry_grove" => "music.overworld.cherry_grove",
        "grove" => "music.overworld.grove",
        "snowy_slopes" => "music.overworld.snowy_slopes",
        "frozen_peaks" => "music.overworld.frozen_peaks",
        "jagged_peaks" => "music.overworld.jagged_peaks",
        "stony_peaks" => "music.overworld.stony_peaks",
        "lush_caves" => "music.overworld.lush_caves",
        "dripstone_caves" => "music.overworld.dripstone_caves",
        "deep_dark" => "music.overworld.deep_dark",
        "nether_wastes" => "music.nether.nether_wastes",
        "crimson_forest" => "music.nether.crimson_forest",
        "warped_forest" => "music.nether.warped_forest",
        "soul_sand_valley" => "music.nether.soul_sand_valley",
        "basalt_deltas" => "music.nether.basalt_deltas",
        _ => return None,
    })
}

fn short(biome: &str) -> &str {
    biome.strip_prefix("minecraft:").unwrap_or(biome)
}

/// The track for a situation, first match wins.
pub fn choose(situation: &Situation) -> Option<Wanted> {
    let full = |track| Some(Wanted { track, gain: 1.0 });
    if !situation.in_world {
        return full(Track::MENU);
    }
    if situation.in_end && situation.boss_music {
        return full(Track::DRAGON);
    }
    let tracks = situation.place.tracks;
    let track = tracks
        .underwater
        .filter(|_| situation.eyes_in_water)
        .or_else(|| tracks.creative.filter(|_| situation.creative))
        .or(tracks.default)?;
    full(track)
}

/// The music volume of the place.
pub fn target_gain(situation: &Situation) -> f32 {
    if situation.in_world {
        situation.place.volume
    } else {
        1.0
    }
}

struct Toast {
    text: String,
    shown: Instant,
}

pub struct Music {
    manager: TrackMusic,
    rng: Rng,
    clock: f32,
    toast: Option<Toast>,
    pending_toast: bool,
    slider_was_zero: bool,
    /// How long a toast has been on screen, which drives the note's colour.
    note_seconds: f32,
    drawn: Option<Instant>,
    #[cfg(feature = "dev")]
    held: bool,
}

impl Music {
    pub fn new(seed: u64) -> Self {
        Self {
            manager: TrackMusic::new(),
            rng: Rng::new(seed),
            clock: 0.0,
            toast: None,
            pending_toast: false,
            slider_was_zero: false,
            note_seconds: 0.0,
            drawn: None,
            #[cfg(feature = "dev")]
            held: false,
        }
    }

    /// The world was left or joined: the track ends and a full wait starts.
    pub fn world_changed(&mut self, sounds: &Sounds) {
        self.manager.stopped_outside();
        sounds.stop_track();
        self.toast = None;
        self.pending_toast = false;
    }

    /// A respawn into another dimension.
    pub fn dimension_changed(&mut self, sounds: &Sounds) {
        if self.manager.dimension_changed().stop {
            sounds.stop_track();
            self.toast = None;
        }
    }

    /// Runs the ticks `dt` seconds make. `frequency` is the saved option
    /// value, `slider` the music volume.
    pub fn advance(
        &mut self,
        dt: f32,
        situation: &Situation,
        frequency: i32,
        slider: f32,
        lang: &HashMap<String, String>,
        sounds: &Sounds,
    ) {
        self.clock += dt;
        let mut ticks = 0;
        while self.clock >= TICK_SECONDS {
            self.clock -= TICK_SECONDS;
            ticks = (ticks + 1).min(MAX_TICKS_PER_FRAME);
        }
        let wanted = choose(situation);
        let gain = target_gain(situation);
        let rng = &mut self.rng;
        let mut roll = |min: i32, max: i32| {
            if max <= min {
                min
            } else {
                min + rng.below((max - min + 1) as u32) as i32
            }
        };
        let track = wanted.as_ref().map(|w| &w.track);
        self.manager
            .set_frequency(Frequency::from_index(frequency), track, &mut roll);
        for _ in 0..ticks {
            let outcome = self
                .manager
                .tick(track, gain, sounds.track_playing(), &mut roll);
            if outcome.stop {
                sounds.stop_track();
                self.toast = None;
            }
            if let Some(event) = outcome.start {
                sounds.play_track(event);
                self.pending_toast = slider > 0.0;
            }
            sounds.set_music_gain(self.manager.gain());
        }
        let slider_zero = slider <= 0.0;
        if self.slider_was_zero && !slider_zero && self.manager.playing().is_some() {
            self.pending_toast = true;
        }
        self.slider_was_zero = slider_zero;
        if self.pending_toast
            && let Some(file) = sounds.track_file()
        {
            self.pending_toast = false;
            self.toast = Some(Toast {
                text: title(&file, lang),
                shown: Instant::now(),
            });
        }
        if self.manager.playing().is_none() {
            self.toast = None;
        }
    }

    /// The shot harness has no sound device: holds a toast fully on screen.
    #[cfg(feature = "dev")]
    pub fn hold_toast(&mut self, title: &str) {
        self.held = true;
        self.toast = Instant::now()
            .checked_sub(std::time::Duration::from_secs(2))
            .map(|shown| Toast {
                text: title.to_string(),
                shown,
            });
    }

    /// Draws the toast at the top left when the option lets it show: sliding
    /// in and out when a track starts, and in full for as long as the pause
    /// menu is open over a playing track.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        toast_mode: i32,
        paused: bool,
        textures: &ContainerTextures,
    ) {
        #[cfg(feature = "dev")]
        let toast_mode = if self.held {
            TOAST_MODE_ALWAYS
        } else {
            toast_mode
        };
        let Some(toast) = &self.toast else {
            return;
        };
        let age = toast.shown.elapsed().as_secs_f32();
        let visible = if paused && toast_mode != TOAST_MODE_NEVER {
            1.0
        } else if toast_mode == TOAST_MODE_ALWAYS && age < TOAST_SHOWN + 2.0 * TOAST_SLIDE {
            slid_in(age)
        } else {
            self.drawn = None;
            return;
        };
        let now = Instant::now();
        let since = self
            .drawn
            .replace(now)
            .map_or(0.0, |last| (now - last).as_secs_f32());
        self.note_seconds += since.min(0.25);
        let width =
            (TOAST_PAD + ui.text_width(&toast.text, TOAST_TEXT_SIZE, Weight::Regular) + TOAST_TAIL)
                .round();
        let x = width * (visible - 1.0);
        match textures.sprite(Sprite::ToastNowPlaying) {
            Some(src) => panel(ui, src, x, width),
            None => ui.rect(x, 0.0, width, TOAST_HEIGHT, rgb(0x212121), 0.0),
        }
        let millis = (self.note_seconds * 1000.0) as u128;
        if let Some([u, v, w, _]) = textures.sprite(Sprite::MusicNotes) {
            let frame = (millis / ICON_FRAME_MS % ICON_FRAMES) as f32;
            ui.sprite(
                x + ICON_AT,
                ICON_AT,
                ICON_SIZE,
                ICON_SIZE,
                [u, v + frame * ICON_SIZE, w, ICON_SIZE],
                rgb(note_color(millis)),
            );
        }
        let top = (TOAST_HEIGHT - TOAST_TEXT_SIZE) / 2.0;
        for (shift, color) in [(1.0, TOAST_SHADOW_COLOR), (0.0, TOAST_TEXT_COLOR)] {
            ui.text(
                x + TOAST_PAD + shift,
                top + shift,
                &toast.text,
                TOAST_TEXT_SIZE,
                Weight::Regular,
                rgb(color),
            );
        }
    }
}

/// How much of the toast is on screen, `age` seconds after it began to slide in. It gathers speed
/// both ways, by the square of the time passed: the fit to a frame of every tick of oracle run
/// 51055259179.
fn slid_in(age: f32) -> f32 {
    let out = age - TOAST_SLIDE - TOAST_SHOWN;
    if out > 0.0 {
        1.0 - (out / TOAST_SLIDE).min(1.0).powi(2)
    } else {
        (age / TOAST_SLIDE).clamp(0.0, 1.0).powi(2)
    }
}

/// The nine-slice toast panel.
fn panel(ui: &mut Ui, [u, v, sw, sh]: [f32; 4], x: f32, width: f32) {
    const B: f32 = TOAST_BORDER;
    let columns = [
        (0.0, B, 0.0, B),
        (B, width - 2.0 * B, B, sw - 2.0 * B),
        (width - B, B, sw - B, B),
    ];
    let rows = [
        (0.0, B, 0.0, B),
        (B, TOAST_HEIGHT - 2.0 * B, B, sh - 2.0 * B),
        (TOAST_HEIGHT - B, B, sh - B, B),
    ];
    for (dx, dw, su, ssw) in columns {
        for (dy, dh, sv, ssh) in rows {
            ui.sprite(
                x + dx,
                dy,
                dw,
                dh,
                [u + su, v + sv, ssw, ssh],
                rgb(0xffffff),
            );
        }
    }
}

/// The note's tint: one colour a second, blended into the next.
fn note_color(millis: u128) -> u32 {
    let count = NOTE_COLORS.len() as u128;
    let from = (millis / 1000 % count) as usize;
    let to = (from + 1) % NOTE_COLORS.len();
    let part = (millis % 1000) as f32 / 1000.0;
    let mix = |shift: u32| {
        let a = (NOTE_COLORS[from] >> shift & 0xff) as f32;
        let b = (NOTE_COLORS[to] >> shift & 0xff) as f32;
        ((a + (b - a) * part) as u32) << shift
    };
    mix(16) | mix(8) | mix(0)
}

/// The title of a track: the translation named by its sound file, with the
/// slashes of the path as dots; the last path part when there is none.
fn title(file: &str, lang: &HashMap<String, String>) -> String {
    let key = file.replace('/', ".");
    match lang.get(&key) {
        Some(text) => text.clone(),
        None => file.rsplit('/').next().unwrap_or(file).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(biome: &str) -> Situation {
        Situation {
            in_world: true,
            place: Place::builtin(Some(biome), false),
            ..Situation::default()
        }
    }

    fn event(situation: &Situation) -> Option<&'static str> {
        choose(situation).map(|wanted| wanted.track.event)
    }

    #[test]
    fn outside_a_world_the_menu_track_plays() {
        assert_eq!(event(&Situation::default()), Some("music.menu"));
        assert_eq!(choose(&Situation::default()).unwrap().track.min_delay, 20);
    }

    #[test]
    fn the_overworld_plays_game_or_creative_music() {
        assert_eq!(event(&at("minecraft:plains")), Some("music.game"));
        let creative = Situation {
            creative: true,
            ..at("minecraft:plains")
        };
        assert_eq!(event(&creative), Some("music.creative"));
    }

    #[test]
    fn biomes_with_their_own_track_beat_creative() {
        assert_eq!(
            event(&at("minecraft:jungle")),
            Some("music.overworld.jungle")
        );
        let creative = Situation {
            creative: true,
            ..at("minecraft:nether_wastes")
        };
        assert_eq!(event(&creative), Some("music.nether.nether_wastes"));
        assert_eq!(event(&at("minecraft:taiga")), Some("music.game"));
        assert_eq!(
            event(&at("minecraft:old_growth_pine_taiga")),
            Some("music.overworld.old_growth_taiga")
        );
    }

    #[test]
    fn eyes_in_water_in_an_ocean_play_the_underwater_track() {
        let diving = Situation {
            eyes_in_water: true,
            ..at("minecraft:deep_ocean")
        };
        assert_eq!(event(&diving), Some("music.under_water"));
        let frozen = Situation {
            eyes_in_water: true,
            ..at("minecraft:frozen_ocean")
        };
        assert_eq!(event(&frozen), Some("music.game"));
        let dry = at("minecraft:ocean");
        assert_eq!(event(&dry), Some("music.game"));
    }

    #[test]
    fn the_end_plays_end_music_and_the_dragon_fight_its_own() {
        let end = Situation {
            in_end: true,
            place: Place::builtin(Some("minecraft:the_end"), true),
            ..at("minecraft:the_end")
        };
        assert_eq!(event(&end), Some("music.end"));
        let fight = Situation {
            boss_music: true,
            ..end
        };
        assert_eq!(event(&fight), Some("music.dragon"));
        // The End biomes in another dimension are plain places.
        assert_eq!(event(&at("minecraft:the_end")), Some("music.game"));
        let elsewhere = Situation {
            boss_music: true,
            ..at("minecraft:plains")
        };
        assert_eq!(event(&elsewhere), Some("music.game"));
    }

    #[test]
    fn server_attributes_replace_the_built_in_table() {
        let data = |sound: &str| Attributes {
            music: Some(mako_world_v774::environment::PlaceMusic {
                default: Some(MusicEntry {
                    sound: sound.into(),
                    min_delay: 5,
                    max_delay: 9,
                    replace_current: true,
                }),
                ..Default::default()
            }),
            music_volume: Some(VolumeChange::Multiply(0.5)),
        };
        let places = Places {
            biomes: vec![Some(layer(&data("mod:song"))), Some(Layer::default()), None],
            dimension_types: vec![layer(&data("mod:dim"))],
        };
        let own = places.at(0, Some(0), Some("minecraft:plains"), false);
        assert_eq!(own.tracks.default, Some(Track::new("mod:song", 5, 9, true)));
        assert_eq!(own.volume, 0.25);
        let inherited = places.at(0, Some(1), Some("minecraft:jungle"), false);
        assert_eq!(inherited.tracks.default.unwrap().event, "mod:dim");
        let unknown = places.at(0, Some(2), Some("minecraft:jungle"), false);
        assert_eq!(unknown, Place::builtin(Some("jungle"), false));
    }

    #[test]
    fn the_pale_garden_is_silent_with_the_music_volume_down() {
        let garden = at("minecraft:pale_garden");
        assert!(choose(&garden).is_none());
        assert_eq!(target_gain(&garden), 0.0);
        assert_eq!(target_gain(&at("minecraft:plains")), 1.0);
        assert_eq!(target_gain(&Situation::default()), 1.0);
    }

    #[test]
    fn the_toast_slides_in_stays_and_leaves() {
        assert_eq!(slid_in(0.0), 0.0);
        assert!((slid_in(0.3) - 0.25).abs() < 1e-6);
        assert!((slid_in(5.9) - 0.75).abs() < 1e-6);
        assert_eq!(slid_in(3.0), 1.0);
        assert_eq!(slid_in(6.5), 0.0);
    }

    #[test]
    fn the_toast_moves_as_in_the_real_frames() {
        // Milliseconds since the run's first frame, and the pixels of the 228 wide toast on
        // screen (oracle run 51055259179).
        const FRAMES: [(u32, f32); 22] = [
            (1033, 2.0),
            (1089, 15.0),
            (1128, 25.0),
            (1179, 42.0),
            (1235, 62.0),
            (1285, 86.0),
            (1340, 116.0),
            (1389, 145.0),
            (1444, 177.0),
            (1482, 208.0),
            (6538, 227.0),
            (6587, 224.0),
            (6642, 217.0),
            (6676, 210.0),
            (6728, 197.0),
            (6777, 182.0),
            (6831, 161.0),
            (6880, 139.0),
            (6930, 114.0),
            (6985, 83.0),
            (7039, 47.0),
            (7089, 12.0),
        ];
        const START: f32 = 0.914;
        for (millis, seen) in FRAMES {
            let ours = 228.0 * slid_in(millis as f32 / 1000.0 - START);
            assert!((ours - seen).abs() <= 8.0, "{millis} ms: {ours} for {seen}");
        }
    }

    #[test]
    fn the_note_blends_from_one_colour_to_the_next() {
        assert_eq!(note_color(0), 0xc5c2c0);
        assert_eq!(note_color(1000), 0x49e00f);
        assert_eq!(note_color(2500), 0x338dc8);
        assert_eq!(note_color(11_000), 0xe6e6e4);
        assert_eq!(note_color(12_000), 0xc5c2c0);
    }

    #[test]
    fn a_track_title_comes_from_its_file_key() {
        let mut lang = HashMap::new();
        lang.insert("music.game.calm1".to_string(), "C418 - Calm".to_string());
        assert_eq!(title("music/game/calm1", &lang), "C418 - Calm");
        assert_eq!(title("music/game/other", &lang), "other");
    }
}
