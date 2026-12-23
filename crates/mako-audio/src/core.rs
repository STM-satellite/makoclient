use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crossbeam_queue::ArrayQueue;

use crate::catalog::Catalog;
use crate::category::{Category, Volumes};
use crate::decode::{OggStream, Sample, decode};
use crate::mixer::{STREAM_QUEUE_FRAMES, Spatial, StreamBuffer, Voice, clamp_pitch};
use crate::music::{MusicContext, Scheduler};

const MAX_CACHE_VALUES: usize = 96 * 1024 * 1024;
const STREAM_REFILL_MARGIN: usize = 4096;
pub(crate) const SOUND_PREFIX: &str = "minecraft/sounds/";

pub trait SoundFiles: Send + 'static {
    fn read(&self, path: &str) -> Option<Vec<u8>>;

    fn read_layers(&self, path: &str) -> Vec<Vec<u8>> {
        self.read(path).into_iter().collect()
    }

    /// The namespaces besides `minecraft` that have a sound list of their own.
    fn namespaces(&self) -> Vec<String> {
        Vec::new()
    }

    /// Whether a sound file is there. A sound list's entry for a file that is not is left out.
    fn has(&self, _path: &str) -> bool {
        true
    }
}

impl SoundFiles for mako_assets::AssetStore {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        mako_assets::AssetStore::read(self, path).ok()
    }

    fn read_layers(&self, path: &str) -> Vec<Vec<u8>> {
        match mako_assets::AssetStore::read_layers(self, path) {
            Ok(layers) => layers,
            Err(error) => {
                log::warn!("cannot read {path}: {error}");
                self.read(path).into_iter().collect()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayRequest {
    pub event: String,
    pub at: Option<[f64; 3]>,
    pub volume: f32,
    pub pitch: f32,
    pub category: Option<Category>,
    pub seed: Option<i64>,
    pub range: Option<f32>,
}

pub enum Command {
    Play(Voice),
    Stop(Option<Category>, Option<Box<str>>),
}

struct Rng(u64);

impl Rng {
    fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
}

// splitmix64 finalizer on the packet seed; the top 24 bits are a uniform
// roll in [0, 1), so every client that sees the same seed picks the same
// sound variant.
fn seeded_roll(seed: i64) -> f32 {
    let mut x = seed as u64;
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

struct Playing {
    buffer: Arc<StreamBuffer>,
    stream: OggStream,
    context: MusicContext,
    frames: Vec<[f32; 2]>,
}

struct Track {
    buffer: Arc<StreamBuffer>,
    stream: OggStream,
    frames: Vec<[f32; 2]>,
}

struct Record {
    at: [i32; 3],
    buffer: Arc<StreamBuffer>,
    stream: OggStream,
    frames: Vec<[f32; 2]>,
}

pub const MAX_RECORDS: usize = 8;
pub const RECORD_VOLUME: f32 = 4.0;

fn refill(buffer: &StreamBuffer, stream: &mut OggStream, frames: &mut Vec<[f32; 2]>) -> bool {
    while buffer.queue.len() + STREAM_REFILL_MARGIN < STREAM_QUEUE_FRAMES {
        if frames.is_empty() {
            match stream.next_packet() {
                Ok(Some(packet)) => {
                    let channels = usize::from(stream.channels);
                    *frames = packet
                        .chunks_exact(channels)
                        .rev()
                        .map(|c| {
                            let l = f32::from(c[0]) / 32768.0;
                            [l, f32::from(c[channels - 1]) / 32768.0]
                        })
                        .collect();
                }
                Ok(None) => return true,
                Err(error) => {
                    log::warn!("stream: {error}");
                    return true;
                }
            }
        }
        while let Some(frame) = frames.pop() {
            if buffer.queue.push(frame).is_err() {
                frames.push(frame);
                return false;
            }
        }
    }
    false
}

pub struct Core<F: SoundFiles> {
    files: F,
    catalog: Catalog,
    volumes: Arc<Volumes>,
    commands: Arc<ArrayQueue<Command>>,
    out_rate: u32,
    cache: HashMap<String, Arc<Sample>>,
    cached_values: usize,
    failed: HashSet<String>,
    rng: Rng,
    scheduler: Scheduler,
    music: Option<Playing>,
    track: Option<Track>,
    records: Vec<Record>,
}

impl<F: SoundFiles> Core<F> {
    /// The new output's sample rate, after a change of device.
    pub fn set_output_rate(&mut self, rate: u32) {
        self.out_rate = rate;
    }

    pub fn new(
        files: F,
        catalog: Catalog,
        volumes: Arc<Volumes>,
        commands: Arc<ArrayQueue<Command>>,
        out_rate: u32,
        seed: u64,
    ) -> Self {
        Self {
            files,
            catalog,
            volumes,
            commands,
            out_rate,
            cache: HashMap::new(),
            cached_values: 0,
            failed: HashSet::new(),
            rng: Rng(seed | 1),
            scheduler: Scheduler::new(0.0),
            music: None,
            track: None,
            records: Vec::new(),
        }
    }

    fn sample(&mut self, file: &str) -> Option<Arc<Sample>> {
        if let Some(sample) = self.cache.get(file) {
            return Some(sample.clone());
        }
        if self.failed.contains(file) {
            return None;
        }
        let path = format!("{SOUND_PREFIX}{file}.ogg");
        let loaded = self
            .files
            .read(&path)
            .ok_or_else(|| "missing file".to_string())
            .and_then(|bytes| decode(&bytes).map_err(|e| e.to_string()));
        match loaded {
            Ok(sample) => {
                if self.cached_values + sample.data.len() > MAX_CACHE_VALUES {
                    self.cache.clear();
                    self.cached_values = 0;
                }
                self.cached_values += sample.data.len();
                let sample = Arc::new(sample);
                self.cache.insert(file.to_string(), sample.clone());
                Some(sample)
            }
            Err(error) => {
                log::warn!("sound {file}: {error}");
                self.failed.insert(file.to_string());
                None
            }
        }
    }

    pub fn play(&mut self, request: &PlayRequest) {
        let roll = match request.seed {
            Some(seed) => seeded_roll(seed),
            None => self.rng.next_f32(),
        };
        let Some(picked) = self.catalog.pick(&request.event, roll) else {
            return;
        };
        if picked.stream {
            return;
        }
        let category = request.category.unwrap_or(picked.category);
        if self.volumes.get(Category::Master) <= 0.0 || self.volumes.get(category) <= 0.0 {
            return;
        }
        let Some(sample) = self.sample(&picked.file) else {
            return;
        };
        let requested = if request.volume.is_finite() {
            request.volume.max(0.0)
        } else {
            1.0
        };
        let volume = (requested.min(1.0) * picked.volume).clamp(0.0, 1.0);
        let pitch = clamp_pitch(request.pitch * picked.pitch);
        let spatial = request.at.map(|pos| match request.range {
            Some(range) if range.is_finite() && range > 0.0 => Spatial { pos, range },
            _ => Spatial::with_distance(pos, requested, picked.attenuation),
        });
        let voice = Voice::sample(sample, self.out_rate, pitch, volume, category, spatial)
            .named(&request.event);
        if self.commands.push(Command::Play(voice)).is_err() {
            log::debug!("sound queue is full");
        }
    }

    pub fn stop_sound(&mut self, category: Option<Category>, name: Option<&str>) {
        if self
            .commands
            .push(Command::Stop(category, name.map(Box::from)))
            .is_err()
        {
            log::debug!("sound queue is full");
        }
    }

    pub fn set_music(&mut self, context: Option<MusicContext>, now: f64) {
        let roll = self.rng.next_f32();
        self.scheduler.set_context(context, now, roll);
    }

    pub fn tick(&mut self, now: f64) {
        self.pump_track();
        self.pump_records();
        self.tick_music(now);
    }

    /// Starts a background track by its sound event, stopping the one playing.
    /// It starts even when the music volume is zero, so the timers run.
    pub fn play_track(&mut self, event: &str) -> Option<String> {
        self.stop_track();
        let picked = self.catalog.pick(event, self.rng.next_f32())?;
        let path = format!("{SOUND_PREFIX}{}.ogg", picked.file);
        let Some(bytes) = self.files.read(&path) else {
            log::warn!("music {}: missing file", picked.file);
            return None;
        };
        let stream = match OggStream::open(bytes) {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("music {}: {error}", picked.file);
                return None;
            }
        };
        let buffer = StreamBuffer::new();
        let voice = Voice::stream(
            buffer.clone(),
            stream.rate,
            self.out_rate,
            picked.volume.clamp(0.0, 1.0),
            Category::Music,
        )
        .named(event);
        if self.commands.push(Command::Play(voice)).is_err() {
            return None;
        }
        let file = picked.file.to_string();
        self.track = Some(Track {
            buffer,
            stream,
            frames: Vec::new(),
        });
        Some(file)
    }

    pub fn stop_track(&mut self) {
        if let Some(track) = self.track.take() {
            track.buffer.stopped.store(true, Ordering::Release);
        }
    }

    pub fn track_playing(&self) -> bool {
        self.track.is_some()
    }

    fn pump_track(&mut self) {
        let Some(track) = &mut self.track else {
            return;
        };
        if refill(&track.buffer, &mut track.stream, &mut track.frames) {
            track.buffer.finished.store(true, Ordering::Release);
            self.track = None;
        }
    }

    pub fn playing_music(&self) -> bool {
        self.music.is_some()
    }

    fn stop_music(&mut self) {
        if let Some(playing) = self.music.take() {
            playing.buffer.stopped.store(true, Ordering::Release);
        }
    }

    fn tick_music(&mut self, now: f64) {
        let silent =
            self.volumes.get(Category::Master) <= 0.0 || self.volumes.get(Category::Music) <= 0.0;
        let wanted = self.scheduler.context();
        if let Some(playing) = &self.music
            && (silent || wanted != Some(playing.context))
        {
            self.stop_music();
        }
        if self.music.is_some() {
            self.pump_music(now);
            return;
        }
        if !silent && self.scheduler.due(now) {
            self.start_music(now);
        }
    }

    fn start_music(&mut self, now: f64) {
        let Some(context) = self.scheduler.context() else {
            return;
        };
        let roll = self.rng.next_f32();
        self.scheduler.track_started(now, roll);
        let Some(picked) = self.catalog.pick(context.event(), self.rng.next_f32()) else {
            return;
        };
        let path = format!("{SOUND_PREFIX}{}.ogg", picked.file);
        let Some(bytes) = self.files.read(&path) else {
            log::warn!("music {}: missing file", picked.file);
            return;
        };
        let stream = match OggStream::open(bytes) {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("music {}: {error}", picked.file);
                return;
            }
        };
        let buffer = StreamBuffer::new();
        let volume = picked.volume.clamp(0.0, 1.0);
        let voice = Voice::stream(
            buffer.clone(),
            stream.rate,
            self.out_rate,
            volume,
            picked.category,
        )
        .named(context.event());
        if self.commands.push(Command::Play(voice)).is_err() {
            return;
        }
        self.music = Some(Playing {
            buffer,
            stream,
            context,
            frames: Vec::new(),
        });
    }

    fn pump_music(&mut self, now: f64) {
        let Some(playing) = &mut self.music else {
            return;
        };
        if refill(&playing.buffer, &mut playing.stream, &mut playing.frames) {
            playing.buffer.finished.store(true, Ordering::Release);
            self.music = None;
            let roll = self.rng.next_f32();
            self.scheduler.track_ended(now, roll);
        }
    }

    pub fn play_record(&mut self, event: &str, at: [i32; 3]) {
        self.stop_record(at);
        if self.records.len() >= MAX_RECORDS {
            return;
        }
        if self.volumes.get(Category::Master) <= 0.0 {
            return;
        }
        let Some(picked) = self.catalog.pick(event, self.rng.next_f32()) else {
            return;
        };
        if self.volumes.get(picked.category) <= 0.0 {
            return;
        }
        let path = format!("{SOUND_PREFIX}{}.ogg", picked.file);
        let Some(bytes) = self.files.read(&path) else {
            log::warn!("record {}: missing file", picked.file);
            return;
        };
        let stream = match OggStream::open(bytes) {
            Ok(stream) => stream,
            Err(error) => {
                log::warn!("record {}: {error}", picked.file);
                return;
            }
        };
        let buffer = StreamBuffer::new();
        let centre = [
            f64::from(at[0]) + 0.5,
            f64::from(at[1]) + 0.5,
            f64::from(at[2]) + 0.5,
        ];
        let voice = Voice::stream_at(
            buffer.clone(),
            stream.rate,
            self.out_rate,
            picked.volume.clamp(0.0, 1.0),
            picked.category,
            Some(Spatial::new(centre, RECORD_VOLUME)),
        )
        .named(event);
        if self.commands.push(Command::Play(voice)).is_err() {
            return;
        }
        self.records.push(Record {
            at,
            buffer,
            stream,
            frames: Vec::new(),
        });
    }

    pub fn stop_record(&mut self, at: [i32; 3]) {
        self.records.retain(|record| {
            let keep = record.at != at;
            if !keep {
                record.buffer.stopped.store(true, Ordering::Release);
            }
            keep
        });
    }

    pub fn stop_all_records(&mut self) {
        for record in self.records.drain(..) {
            record.buffer.stopped.store(true, Ordering::Release);
        }
    }

    pub fn records_playing(&self) -> usize {
        self.records.len()
    }

    fn pump_records(&mut self) {
        self.records.retain_mut(|record| {
            let ended = refill(&record.buffer, &mut record.stream, &mut record.frames);
            if ended {
                record.buffer.finished.store(true, Ordering::Release);
            }
            !ended
        });
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::mixer::Mixer;

    const MONO: &[u8] = include_bytes!("../tests/fixtures/sine-mono.ogg");
    const STEREO: &[u8] = include_bytes!("../tests/fixtures/sine-stereo.ogg");

    struct Files;

    impl SoundFiles for Files {
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            match path {
                "minecraft/sounds/test/mono.ogg" => Some(MONO.to_vec()),
                "minecraft/sounds/test/tune.ogg" => Some(STEREO.to_vec()),
                "minecraft/sounds/test/broken.ogg" => Some(vec![1, 2, 3]),
                _ => None,
            }
        }
    }

    const CATALOG: &str = r#"{
        "t.mono": {"category": "block", "sounds": ["test/mono"]},
        "t.quiet": {"category": "player", "sounds": [{"name": "test/mono", "volume": 0.5, "pitch": 4.0}]},
        "t.broken": {"category": "block", "sounds": ["test/broken"]},
        "t.missing": {"category": "block", "sounds": ["test/gone"]},
        "music.menu": {"category": "music", "sounds": [{"name": "test/tune", "stream": true}]},
        "records.t": {"category": "record", "sounds": [{"name": "test/tune", "stream": true}]}
    }"#;

    fn core() -> (Core<Files>, Arc<Volumes>, Arc<ArrayQueue<Command>>) {
        let volumes = Arc::new(Volumes::default());
        let queue = Arc::new(ArrayQueue::new(16));
        let catalog = Catalog::parse(CATALOG.as_bytes()).unwrap();
        (
            Core::new(Files, catalog, volumes.clone(), queue.clone(), 48_000, 7),
            volumes,
            queue,
        )
    }

    fn request(event: &str, at: Option<[f64; 3]>, volume: f32, pitch: f32) -> PlayRequest {
        PlayRequest {
            event: event.to_string(),
            at,
            volume,
            pitch,
            category: None,
            seed: None,
            range: None,
        }
    }

    fn loudest(mixer: &mut Mixer, frames: usize) -> f32 {
        let mut out = vec![0.0; frames * 2];
        mixer.render(&mut out, 2);
        out.iter().fold(0.0f32, |a, v| a.max(v.abs()))
    }

    fn drain(queue: &ArrayQueue<Command>, mixer: &mut Mixer) {
        while let Some(command) = queue.pop() {
            match command {
                Command::Play(voice) => {
                    mixer.add(voice);
                }
                Command::Stop(category, name) => {
                    mixer.stop_matching(category, name.as_deref());
                }
            }
        }
    }

    #[test]
    fn plays_an_event_through_the_mixer() {
        let (mut core, volumes, queue) = core();
        core.play(&request("t.mono", None, 1.0, 1.0));
        let mut mixer = Mixer::new(48_000, volumes);
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 1);
        assert!(loudest(&mut mixer, 2_000) > 0.1);
    }

    #[test]
    fn unknown_missing_and_broken_sounds_are_ignored() {
        let (mut core, _, queue) = core();
        core.play(&request("nope", None, 1.0, 1.0));
        core.play(&request("t.missing", None, 1.0, 1.0));
        core.play(&request("t.broken", None, 1.0, 1.0));
        core.play(&request("t.broken", None, 1.0, 1.0));
        assert!(queue.is_empty());
    }

    #[test]
    fn muted_categories_are_not_decoded() {
        let (mut core, volumes, queue) = core();
        volumes.set(Category::Block, 0.0);
        core.play(&request("t.mono", None, 1.0, 1.0));
        assert!(queue.is_empty());
        assert!(core.cache.is_empty());
        volumes.set(Category::Block, 1.0);
        volumes.set(Category::Master, 0.0);
        core.play(&request("t.mono", None, 1.0, 1.0));
        assert!(queue.is_empty());
    }

    #[test]
    fn decoded_sounds_are_cached() {
        let (mut core, _, queue) = core();
        core.play(&request("t.mono", None, 1.0, 1.0));
        core.play(&request("t.mono", None, 1.0, 1.0));
        assert_eq!(core.cache.len(), 1);
        assert_eq!(queue.len(), 2);
    }

    fn alone(event: &str, at: Option<[f64; 3]>, volume: f32, pitch: f32) -> (f32, usize) {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        core.play(&request(event, at, volume, pitch));
        drain(&queue, &mut mixer);
        let peak = loudest(&mut mixer, 2_000);
        for _ in 0..14 {
            loudest(&mut mixer, 2_000);
        }
        (peak, mixer.active())
    }

    #[test]
    fn variant_volume_and_pitch_apply_and_pitch_is_clamped() {
        let (full, _) = alone("t.mono", None, 1.0, 1.0);
        let (half, _) = alone("t.quiet", None, 1.0, 1.0);
        assert!((half / full - 0.5).abs() < 0.15, "{half} {full}");
        let (_, normal_left) = alone("t.mono", None, 1.0, 1.0);
        let (_, fast_left) = alone("t.mono", None, 1.0, 40.0);
        assert_eq!((normal_left, fast_left), (0, 0));
        let (peak, _) = alone("t.mono", None, 0.25, 1.0);
        assert!((peak / full - 0.25).abs() < 0.05);
    }

    #[test]
    fn loud_server_sounds_get_a_longer_range() {
        let far = Some([30.0, 0.0, 0.0]);
        assert!(alone("t.mono", far, 4.0, 1.0).0 > 0.01);
        assert!(alone("t.mono", far, 1.0, 1.0).0 < 1e-4);
    }

    #[test]
    fn packet_category_overrides_the_catalog() {
        let (mut core, volumes, queue) = core();
        volumes.set(Category::Hostile, 0.0);
        let mut hostile = request("t.mono", None, 1.0, 1.0);
        hostile.category = Some(Category::Hostile);
        core.play(&hostile);
        assert!(queue.is_empty());
        volumes.set(Category::Hostile, 1.0);
        core.play(&hostile);
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn seeded_picks_are_deterministic() {
        let catalog = Catalog::parse(
            br#"{"t.two": {"category": "block", "sounds": [
                {"name": "test/mono", "weight": 1},
                {"name": "test/tune", "weight": 1}]}}"#,
        )
        .unwrap();
        let first = catalog.pick("t.two", seeded_roll(42)).unwrap();
        let again = catalog.pick("t.two", seeded_roll(42)).unwrap();
        assert_eq!(first, again);
        let rolls: Vec<f32> = (0..64).map(seeded_roll).collect();
        assert!(rolls.iter().all(|r| *r >= 0.0 && *r < 1.0));
        let mut seen = std::collections::HashSet::new();
        assert!(rolls.iter().all(|r| seen.insert(r.to_bits())));
    }

    #[test]
    fn fixed_range_overrides_volume_scaling() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        mixer.set_listener(crate::mixer::Listener::default());
        let mut fixed = request("t.mono", Some([8.0, 0.0, 0.0]), 4.0, 1.0);
        fixed.range = Some(8.0);
        core.play(&fixed);
        drain(&queue, &mut mixer);
        assert!(loudest(&mut mixer, 2_000) < 1e-4);
        let mut scaled = request("t.mono", Some([8.0, 0.0, 0.0]), 4.0, 1.0);
        scaled.range = Some(f32::NAN);
        core.play(&scaled);
        drain(&queue, &mut mixer);
        assert!(loudest(&mut mixer, 2_000) > 0.01);
    }

    #[test]
    fn stop_sound_travels_the_command_queue() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        core.play(&request("t.mono", None, 1.0, 1.0));
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 1);
        core.stop_sound(None, Some("minecraft:t.mono"));
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 0);
        core.play(&request("t.mono", None, 1.0, 1.0));
        core.stop_sound(Some(Category::Player), None);
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 1);
        core.stop_sound(Some(Category::Block), None);
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 0);
    }

    #[test]
    fn music_streams_to_the_end_then_waits() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        core.set_music(Some(MusicContext::Menu), 0.0);
        core.tick(0.5);
        assert!(!core.playing_music());
        core.tick(6.0);
        assert!(core.playing_music());
        drain(&queue, &mut mixer);
        assert_eq!(mixer.active(), 1);
        core.tick(6.1);
        assert!(!core.playing_music());
        let mut heard = 0.0f32;
        for _ in 0..40 {
            heard = heard.max(loudest(&mut mixer, 1_024));
        }
        assert!(heard > 0.05);
        assert_eq!(mixer.active(), 0);
    }

    #[test]
    fn a_record_streams_from_its_block_and_stops_on_request() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes);
        mixer.set_listener(crate::mixer::Listener::default());
        core.play_record("records.t", [30, 0, 0]);
        assert_eq!(core.records_playing(), 1);
        core.play_record("records.t", [30, 0, 0]);
        assert_eq!(core.records_playing(), 1);
        core.tick(0.0);
        drain(&queue, &mut mixer);
        drain(&queue, &mut mixer);
        assert!(mixer.active() >= 1);
        let heard = (0..8).fold(0.0f32, |peak, _| peak.max(loudest(&mut mixer, 1_024)));
        assert!(heard > 0.001, "{heard}");
        core.stop_record([30, 0, 0]);
        assert_eq!(core.records_playing(), 0);
        for _ in 0..8 {
            loudest(&mut mixer, 1_024);
        }
        assert_eq!(mixer.active(), 0);
    }

    #[test]
    fn stopping_all_records_silences_every_jukebox() {
        let (mut core, _volumes, _queue) = core();
        core.play_record("records.t", [30, 0, 0]);
        core.play_record("records.t", [40, 0, 0]);
        assert_eq!(core.records_playing(), 2);
        core.stop_all_records();
        assert_eq!(core.records_playing(), 0);
    }

    #[test]
    fn records_are_capped_and_unknown_events_ignored() {
        let (mut core, _, _) = core();
        core.play_record("records.nope", [0, 0, 0]);
        assert_eq!(core.records_playing(), 0);
        for x in 0..20 {
            core.play_record("records.t", [x, 0, 0]);
        }
        assert_eq!(core.records_playing(), MAX_RECORDS);
    }

    #[test]
    fn music_stops_on_silence_or_context_change() {
        let (mut core, volumes, queue) = core();
        let mut mixer = Mixer::new(48_000, volumes.clone());
        core.set_music(Some(MusicContext::Menu), 0.0);
        core.tick(6.0);
        drain(&queue, &mut mixer);
        core.set_music(None, 7.0);
        core.tick(7.0);
        assert!(!core.playing_music());
        loudest(&mut mixer, 64);
        assert_eq!(mixer.active(), 0);
        core.set_music(Some(MusicContext::Menu), 8.0);
        volumes.set(Category::Music, 0.0);
        core.tick(100.0);
        assert!(!core.playing_music());
        assert!(queue.is_empty());
    }
}
