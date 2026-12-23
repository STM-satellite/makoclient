use std::sync::{Arc, Mutex};

use glam::DVec3;
use mako_assets::{AssetStore, MinecraftDir};
use mako_audio::{Audio, Category, Listener, PlayRequest, SoundFiles, Volumes};
use mako_protocol::v774::hud::SoundHolder;
use mako_protocol::v774::hud::clientbound::{LevelEvent, Sound, SoundEntity, StopSound};
use mako_protocol::v774::play::clientbound::Explosion;
use mako_world_v774::block_sounds::{self, BlockSound, Role};
use mako_world_v774::{BlockRegistry, BlockState, SoundEventRegistry};

use crate::v774_game::VERSION_ID;

const EXPLOSION_VOLUME: f32 = 4.0;
const LEVEL_EVENT_BLOCK_BREAK: i32 = 2001;
const SOURCE_VOICE: i32 = 9;
const SOURCE_UI: i32 = 10;
pub const EAT_EVENT: &str = "entity.generic.eat";
pub const DRINK_EVENT: &str = "entity.generic.drink";
pub const DRINK_VOLUME: f32 = 0.5;
pub const HURT_EVENT: &str = "entity.player.hurt";
pub const HURT_VOLUME: f32 = 1.0;
const PICKUP_EVENT: &str = "entity.item.pickup";
const PICKUP_VOLUME: f32 = 0.2;
const THUNDER_EVENT: &str = "entity.lightning_bolt.thunder";
const THUNDER_VOLUME: f32 = 10_000.0;
const THUNDER_PITCH: f32 = 0.8;
const IMPACT_EVENT: &str = "entity.lightning_bolt.impact";
const IMPACT_VOLUME: f32 = 2.0;
const IMPACT_PITCH: f32 = 0.5;

pub struct Sounds {
    audio: Audio,
    /// The options' output device, which a rebuilt engine gets again.
    device: String,
    events: SoundEventRegistry,
    rng: u64,
    volumes: Arc<Volumes>,
    // Narrator/Voice and UI have no mixer category; their sliders scale the
    // request volume instead.
    voice: f32,
    ui: f32,
    /// The sounds with words heard since the captions last took them.
    heard: Mutex<Vec<Heard>>,
}

/// A sound Show Subtitles has words for: their language key and where it was.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    pub key: String,
    pub at: [f64; 3],
    /// How close the player has to be for the line to show.
    pub range: f32,
}

/// The game's sounds with the resource packs on top, read as the real 1.21.11 client does (run
/// 51201637184, `1.21.11-pack-sound`): a pack may bring namespaces of its own, and an entry whose
/// file is missing is never picked.
pub struct PackSounds(pub AssetStore);

impl PackSounds {
    /// `minecraft/sounds/NAMESPACE:FILE` is a file of another namespace.
    fn path(path: &str) -> std::borrow::Cow<'_, str> {
        match path
            .strip_prefix("minecraft/sounds/")
            .and_then(|file| file.split_once(':'))
        {
            Some((namespace, file)) => format!("{namespace}/sounds/{file}").into(),
            None => path.into(),
        }
    }
}

impl SoundFiles for PackSounds {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        SoundFiles::read(&self.0, &Self::path(path))
    }

    fn read_layers(&self, path: &str) -> Vec<Vec<u8>> {
        SoundFiles::read_layers(&self.0, path)
    }

    fn namespaces(&self) -> Vec<String> {
        self.0.pack_namespaces("sounds.json")
    }

    fn has(&self, path: &str) -> bool {
        self.0.contains(&Self::path(path))
    }
}

/// Heard sounds kept while nothing takes them.
const MAX_HEARD: usize = 64;

impl Sounds {
    pub fn start() -> Self {
        Self::start_with(Vec::new())
    }

    /// Starts the engine with the resource pack stack on top of the game's sounds.
    pub fn start_with(packs: Vec<mako_assets::ResourcePack>) -> Self {
        let volumes = Arc::new(Volumes::default());
        let mut events = SoundEventRegistry::empty();
        let audio = match MinecraftDir::locate() {
            Ok(dir) => {
                match dir
                    .registries_report_path(VERSION_ID)
                    .map(|path| SoundEventRegistry::from_file(&path))
                {
                    Some(Ok(registry)) => events = registry,
                    Some(Err(error)) => log::warn!("sound events: {error}"),
                    None => log::warn!(
                        "sound events: no registries report for {VERSION_ID}, registry sound ids stay silent"
                    ),
                }
                Self::engine(&dir, packs, &volumes)
            }
            Err(error) => {
                log::warn!("1.21.11 sound is off: {error:#}");
                Audio::silent(volumes.clone())
            }
        };
        Self {
            audio,
            device: String::new(),
            events,
            rng: 0x9E37_79B9_7F4A_7C15,
            volumes,
            voice: 1.0,
            ui: 1.0,
            heard: Mutex::default(),
        }
    }

    fn engine(
        dir: &MinecraftDir,
        packs: Vec<mako_assets::ResourcePack>,
        volumes: &Arc<Volumes>,
    ) -> Audio {
        match dir
            .asset_index_for_version(VERSION_ID)
            .and_then(|index| dir.asset_store(&index))
        {
            Ok(store) => Audio::start(PackSounds(store.with_packs(packs)), volumes.clone()),
            Err(error) => {
                log::warn!("1.21.11 sound is off: {error:#}");
                Audio::silent(volumes.clone())
            }
        }
    }

    /// Rebuilds the sound engine from the game's sounds and this resource pack stack, keeping
    /// the volumes.
    pub fn reload(&mut self, packs: Vec<mako_assets::ResourcePack>) {
        match MinecraftDir::locate() {
            Ok(dir) => {
                self.audio = Self::engine(&dir, packs, &self.volumes);
                self.audio.set_device(
                    Some(&self.device)
                        .filter(|name| !name.is_empty())
                        .map(String::as_str),
                );
            }
            Err(error) => log::warn!("1.21.11 sound stays as it was: {error:#}"),
        }
    }

    /// Applies the Music & Sounds sliders.
    pub fn set_volumes(&mut self, options: &crate::game_options::GameOptions) {
        use crate::v774_settings::{Setting, VOLUMES};
        for (setting, category) in VOLUMES {
            if let Some(category) = category {
                self.volumes.set(category, options.modern.get(setting));
            }
        }
        if self.device != options.sound_device {
            self.device.clone_from(&options.sound_device);
            self.audio.set_device(
                Some(&self.device)
                    .filter(|name| !name.is_empty())
                    .map(String::as_str),
            );
        }
        self.voice = options.modern.get(Setting::VolumeVoice);
        self.ui = options.modern.get(Setting::VolumeUi);
    }

    fn source_scale(&self, source: i32) -> f32 {
        match source {
            SOURCE_VOICE => self.voice,
            SOURCE_UI => self.ui,
            _ => 1.0,
        }
    }

    pub fn set_listener(&self, position: DVec3, yaw_degrees: f32) {
        self.audio.set_listener(Listener {
            x: position.x,
            y: position.y,
            z: position.z,
            yaw: yaw_degrees,
        });
    }

    fn resolve<'a>(&'a self, sound: &'a SoundHolder) -> Option<(&'a str, Option<f32>)> {
        match sound {
            SoundHolder::Registry(id) => self.events.name(*id).map(|name| (name, None)),
            SoundHolder::Direct(custom) => valid_resource_location(&custom.name)
                .then_some((custom.name.as_str(), custom.fixed_range)),
        }
    }

    fn play(&self, request: PlayRequest) {
        self.hear(&request);
        self.audio.play_request(request);
    }

    /// Notes the words of a sound, whatever the volume sliders say.
    fn hear(&self, request: &PlayRequest) {
        let Some(at) = request.at else {
            return;
        };
        let Some(caption) = self.audio.caption(&request.event) else {
            return;
        };
        let range = request
            .range
            .unwrap_or(caption.attenuation * request.volume.max(1.0));
        if let Ok(mut heard) = self.heard.lock()
            && heard.len() < MAX_HEARD
        {
            heard.push(Heard {
                key: caption.key.clone(),
                at,
                range,
            });
        }
    }

    /// The sounds with words heard since the last call.
    pub fn take_heard(&self) -> Vec<Heard> {
        self.heard
            .lock()
            .map(|mut heard| std::mem::take(&mut *heard))
            .unwrap_or_default()
    }

    fn request(
        name: &str,
        source: i32,
        at: [f64; 3],
        volume: f32,
        pitch: f32,
        seed: i64,
        range: Option<f32>,
    ) -> PlayRequest {
        PlayRequest {
            event: name.to_string(),
            at: Some(at),
            volume,
            pitch,
            category: Some(category(source)),
            seed: Some(seed),
            range,
        }
    }

    pub fn on_sound(&self, packet: &Sound) {
        if let Some(request) = sound_request(&self.events, packet, self.source_scale(packet.source))
        {
            self.play(request);
        }
    }

    pub fn on_entity_sound(&self, packet: &SoundEntity, at: Option<[f64; 3]>) {
        let Some(at) = at else {
            return;
        };
        let Some((name, range)) = self.resolve(&packet.sound) else {
            return;
        };
        self.play(Self::request(
            name,
            packet.source,
            at,
            packet.volume * self.source_scale(packet.source),
            packet.pitch,
            packet.seed,
            range,
        ));
    }

    pub fn on_stop_sound(&self, packet: &StopSound) {
        self.audio
            .stop_sound(packet.source.map(category), packet.sound.as_deref());
    }

    pub fn on_explosion(&mut self, packet: &Explosion) {
        let pitch = (1.0 + (self.roll() - self.roll()) * 0.2) * 0.7;
        let Some((name, range)) = self.resolve(&packet.sound) else {
            return;
        };
        self.play(PlayRequest {
            event: name.to_string(),
            at: Some(packet.center),
            volume: EXPLOSION_VOLUME,
            pitch,
            category: Some(Category::Block),
            seed: None,
            range,
        });
    }

    /// The soft pop of an item flying into a player's inventory.
    pub fn on_item_pickup(&mut self, at: [f64; 3]) {
        let pitch = pickup_pitch(self.roll(), self.roll());
        self.play(PlayRequest {
            event: PICKUP_EVENT.to_string(),
            at: Some(at),
            volume: PICKUP_VOLUME,
            pitch,
            category: Some(Category::Player),
            seed: None,
            range: None,
        });
    }

    /// A weather sound the client makes itself (rain falling).
    pub fn play_weather(&self, event: &str, at: [f64; 3], volume: f32, pitch: f32) {
        self.play(PlayRequest {
            event: event.to_string(),
            at: Some(at),
            volume,
            pitch,
            category: Some(Category::Weather),
            seed: None,
            range: None,
        });
    }

    /// The thunder clap and the impact crack of a lightning bolt at `at`.
    pub fn thunder(&mut self, at: [f64; 3]) {
        let pitch = THUNDER_PITCH + self.roll() * 0.2;
        self.play_weather(THUNDER_EVENT, at, THUNDER_VOLUME, pitch);
        let pitch = IMPACT_PITCH + self.roll() * 0.2;
        self.play_weather(IMPACT_EVENT, at, IMPACT_VOLUME, pitch);
    }

    pub fn on_level_event(&self, packet: &LevelEvent, registry: &BlockRegistry) {
        if packet.event == LEVEL_EVENT_BLOCK_BREAK {
            self.block_role(
                registry,
                packet.data as BlockState,
                Role::Break,
                [packet.location.x, packet.location.y, packet.location.z],
            );
        }
    }

    /// A block sound of a group at `at`, as `category`.
    pub fn play_block(&self, sound: BlockSound, at: [f64; 3], category: Category) {
        self.play(PlayRequest {
            event: sound.event.to_string(),
            at: Some(at),
            volume: sound.volume,
            pitch: sound.pitch,
            category: Some(category),
            seed: None,
            range: None,
        });
    }

    fn block_role(&self, registry: &BlockRegistry, state: BlockState, role: Role, at: [i32; 3]) {
        let Some(sound) =
            block_sounds::group_of_state(registry, state).and_then(|group| group.sound(role))
        else {
            return;
        };
        self.play_block(sound, at.map(|v| f64::from(v) + 0.5), Category::Block);
    }

    /// The break sound of a block the local player broke.
    pub fn on_block_broken(&self, registry: &BlockRegistry, state: BlockState, at: [i32; 3]) {
        self.block_role(registry, state, Role::Break, at);
    }

    /// The tap of continued mining.
    pub fn on_block_hit(&self, registry: &BlockRegistry, state: BlockState, at: [i32; 3]) {
        self.block_role(registry, state, Role::Hit, at);
    }

    /// A sound of any category; `at` of `None` plays it without a position.
    pub fn play_event(
        &self,
        event: &str,
        at: Option<[f64; 3]>,
        volume: f32,
        pitch: f32,
        category: Category,
    ) {
        self.play(PlayRequest {
            event: event.to_string(),
            at,
            volume,
            pitch,
            category: Some(category),
            seed: None,
            range: None,
        });
    }

    /// A button of a screen was clicked (the real client plays it at a quarter of the
    /// UI volume, pitch 1).
    pub fn play_button_click(&self) {
        let volume = BUTTON_CLICK_VOLUME * self.ui;
        let event = "minecraft:ui.button.click";
        self.play_event(event, None, volume, 1.0, Category::Master);
    }

    /// An interface sound, heard everywhere at the UI volume.
    pub fn play_ui(&self, event: &str) {
        self.play_event(event, None, self.ui, 1.0, Category::Master);
    }

    pub fn play_record(&self, event: &str, at: [i32; 3]) {
        self.audio.play_record(event, at);
    }

    pub fn stop_record(&self, at: [i32; 3]) {
        self.audio.stop_record(at);
    }

    pub fn play_track(&self, event: &str) {
        self.audio.play_track(event);
    }

    pub fn stop_track(&self) {
        self.audio.stop_track();
    }

    pub fn track_playing(&self) -> bool {
        self.audio.track_playing()
    }

    pub fn track_file(&self) -> Option<String> {
        self.audio.track_file()
    }

    pub fn set_music_gain(&self, gain: f32) {
        self.volumes.set_music_gain(gain);
    }

    pub fn stop_all_records(&self) {
        self.audio.stop_all_records();
    }

    /// A sound the local player makes, source "players".
    pub fn play_player(&self, event: &str, at: [f64; 3], volume: f32, pitch: f32) {
        self.play(PlayRequest {
            event: event.to_string(),
            at: Some(at),
            volume,
            pitch,
            category: Some(Category::Player),
            seed: None,
            range: None,
        });
    }

    /// A swim or splash sound with its random pitch between 0.6 and 1.4.
    pub fn play_swim(&mut self, event: &str, at: [f64; 3], volume: f32) {
        let pitch = 1.0 + (self.roll() - self.roll()) * 0.4;
        self.play_player(event, at, volume, pitch);
    }

    /// A bite or sip: eating is at half or full volume, drinking at half, each with its pitch
    /// spread around 1.
    pub fn play_consume(&mut self, drink: bool, at: [f64; 3]) {
        if drink {
            let pitch = drink_pitch(self.roll());
            self.play_player(DRINK_EVENT, at, DRINK_VOLUME, pitch);
        } else {
            let volume = eat_volume(self.roll());
            let pitch = spread_pitch(self.roll(), self.roll());
            self.play_player(EAT_EVENT, at, volume, pitch);
        }
    }

    /// The grunt of the local player taking damage.
    pub fn play_hurt(&mut self, at: [f64; 3]) {
        let pitch = spread_pitch(self.roll(), self.roll());
        self.play_player(HURT_EVENT, at, HURT_VOLUME, pitch);
    }

    pub fn roll(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }
}

// protocol sound source ids: 0 master, 1 music, 2 record, 3 weather, 4 block,
// 5 hostile, 6 neutral, 7 player, 8 ambient, 9 voice, 10 ui; the mixer has no
// voice/ui sliders, so they fall through to master like 0.
fn category(source: i32) -> Category {
    match source {
        1 => Category::Music,
        2 => Category::Record,
        3 => Category::Weather,
        4 => Category::Block,
        5 => Category::Hostile,
        6 => Category::Neutral,
        7 => Category::Player,
        8 => Category::Ambient,
        _ => Category::Master,
    }
}

const BUTTON_CLICK_VOLUME: f32 = 0.25;

/// Pitch around 1 from two rolls in `0..1`, between 0.8 and 1.2.
pub fn spread_pitch(a: f32, b: f32) -> f32 {
    1.0 + (a - b) * 0.2
}

/// The volume of a bite: half or full.
pub fn eat_volume(roll: f32) -> f32 {
    if roll < 0.5 { 0.5 } else { 1.0 }
}

/// The pitch of a sip, between 0.9 and 1.0.
pub fn drink_pitch(roll: f32) -> f32 {
    roll * 0.1 + 0.9
}

/// What a Sound packet asks the mixer to play: the event, the position (in eighths of a block),
/// the volume scaled by the slider of its source, the pitch, the mixer category, the seed and a
/// custom event's fixed range. `None` for an event id the registry does not know.
pub fn sound_request(
    events: &SoundEventRegistry,
    packet: &Sound,
    scale: f32,
) -> Option<PlayRequest> {
    let (name, range) = match &packet.sound {
        SoundHolder::Registry(id) => (events.name(*id)?, None),
        SoundHolder::Direct(custom) => (
            valid_resource_location(&custom.name).then_some(custom.name.as_str())?,
            custom.fixed_range,
        ),
    };
    let at = [
        f64::from(packet.x) / 8.0,
        f64::from(packet.y) / 8.0,
        f64::from(packet.z) / 8.0,
    ];
    Some(Sounds::request(
        name,
        packet.source,
        at,
        packet.volume * scale,
        packet.pitch,
        packet.seed,
        range,
    ))
}

fn valid_resource_location(name: &str) -> bool {
    let (namespace, path) = name.split_once(':').unwrap_or(("minecraft", name));
    let small = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-');
    !namespace.is_empty()
        && namespace.bytes().all(small)
        && !path.is_empty()
        && path.bytes().all(|b| small(b) || b == b'/')
}

/// Between 0.6 and 3.4, most often near 2.
fn pickup_pitch(a: f32, b: f32) -> f32 {
    ((a - b) * 0.7 + 1.0) * 2.0
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn maps_protocol_sound_sources() {
        assert_eq!(category(0), Category::Master);
        assert_eq!(category(1), Category::Music);
        assert_eq!(category(2), Category::Record);
        assert_eq!(category(3), Category::Weather);
        assert_eq!(category(4), Category::Block);
        assert_eq!(category(5), Category::Hostile);
        assert_eq!(category(6), Category::Neutral);
        assert_eq!(category(7), Category::Player);
        assert_eq!(category(8), Category::Ambient);
        assert_eq!(category(9), Category::Master);
        assert_eq!(category(10), Category::Master);
        assert_eq!(category(-1), Category::Master);
        assert_eq!(category(11), Category::Master);
        assert_eq!(category(i32::MAX), Category::Master);
    }

    #[test]
    fn the_pickup_pitch_centres_on_two() {
        assert_eq!(pickup_pitch(0.5, 0.5), 2.0);
        assert!(pickup_pitch(0.0, 1.0) > 0.59 && pickup_pitch(1.0, 0.0) < 3.41);
    }

    #[test]
    fn validates_resource_locations() {
        for ok in [
            "block.stone.break",
            "minecraft:entity.zombie.hurt",
            "custom:some.pack/sound.v2",
            "a:b/c",
        ] {
            assert!(valid_resource_location(ok), "{ok}");
        }
        for bad in [
            "",
            "Block.Stone.Break",
            "minecraft:Upper",
            ":nopathnamespace",
            "ns:",
            "two:colons:here",
            "space in name",
            "snowman:\u{2603}",
        ] {
            assert!(!valid_resource_location(bad), "{bad}");
        }
    }
}
