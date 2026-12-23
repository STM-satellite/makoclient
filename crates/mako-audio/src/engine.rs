use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use crossbeam_queue::ArrayQueue;

use crate::catalog::{Caption, Catalog, bare};
use crate::category::{Category, Volumes};
use crate::core::{Command, Core, PlayRequest, SoundFiles};
use crate::mixer::{Listener, MAX_VOICES, Mixer};
use crate::music::MusicContext;

const CATALOG_PATH: &str = "minecraft/sounds.json";
const WORKER_TICK: Duration = Duration::from_millis(10);
const SCRATCH_VALUES: usize = 16_384;

enum Request {
    Play(PlayRequest),
    Music(Option<MusicContext>),
    PlayTrack(String),
    StopTrack,
    Device(Option<String>),
    Record {
        event: String,
        at: [i32; 3],
    },
    StopRecord([i32; 3]),
    StopAllRecords,
    StopSound {
        category: Option<Category>,
        name: Option<String>,
    },
}

#[derive(Default)]
pub(crate) struct SharedListener {
    values: [AtomicU64; 4],
}

impl SharedListener {
    fn store(&self, listener: Listener) {
        let values = [listener.x, listener.y, listener.z, f64::from(listener.yaw)];
        for (slot, value) in self.values.iter().zip(values) {
            slot.store(value.to_bits(), Ordering::Relaxed);
        }
    }

    fn load(&self) -> Listener {
        let get = |i: usize| f64::from_bits(self.values[i].load(Ordering::Relaxed));
        Listener {
            x: get(0),
            y: get(1),
            z: get(2),
            yaw: get(3) as f32,
        }
    }
}

/// The background track the audio thread plays, for the caller's timers.
#[derive(Default)]
pub struct TrackState {
    playing: AtomicBool,
    file: std::sync::Mutex<Option<String>>,
}

pub struct Audio {
    captions: Arc<HashMap<String, Caption>>,
    track: Arc<TrackState>,
    requests: Option<Sender<Request>>,
    listener: Arc<SharedListener>,
    volumes: Arc<Volumes>,
    active: Arc<AtomicBool>,
}

impl Audio {
    pub fn silent(volumes: Arc<Volumes>) -> Self {
        Self {
            captions: Arc::default(),
            track: Arc::default(),
            requests: None,
            listener: Arc::default(),
            volumes,
            active: Arc::default(),
        }
    }

    pub fn start<F: SoundFiles>(files: F, volumes: Arc<Volumes>) -> Self {
        let mut catalog = Catalog::default();
        let mut loaded = false;
        for layer in files.read_layers(CATALOG_PATH) {
            match catalog.overlay(&layer) {
                Ok(()) => loaded = true,
                Err(error) => log::warn!("skipping sound list: {error}"),
            }
        }
        if !loaded {
            log::warn!("audio disabled: no sound list in the Minecraft assets");
            return Self::silent(volumes);
        }
        let captions = Arc::new(catalog.captions());
        let listener = Arc::new(SharedListener::default());
        let active = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let worker_volumes = volumes.clone();
        let worker_listener = listener.clone();
        let worker_active = active.clone();
        let track = Arc::new(TrackState::default());
        let worker_track = track.clone();
        let spawned = std::thread::Builder::new()
            .name("mako-audio".into())
            .spawn(move || {
                worker(
                    files,
                    catalog,
                    worker_volumes,
                    worker_listener,
                    worker_active,
                    worker_track,
                    rx,
                );
            });
        if let Err(error) = spawned {
            log::warn!("audio disabled: {error}");
            return Self::silent(volumes);
        }
        Self {
            captions,
            track,
            requests: Some(tx),
            listener,
            volumes,
            active,
        }
    }

    /// The words of the sound event `event`, if it has any.
    pub fn caption(&self, event: &str) -> Option<&Caption> {
        self.captions.get(bare(event))
    }

    pub fn volumes(&self) -> &Arc<Volumes> {
        &self.volumes
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    /// Plays on the output device of this name from now on; `None` is the system's default,
    /// which is also used while the named one is not there.
    pub fn set_device(&self, name: Option<&str>) {
        self.send(Request::Device(name.map(str::to_string)));
    }

    pub fn set_listener(&self, listener: Listener) {
        self.listener.store(listener);
    }

    pub fn play(&self, event: &str, at: Option<[f64; 3]>, volume: f32, pitch: f32) {
        self.send(Request::Play(PlayRequest {
            event: event.to_string(),
            at,
            volume,
            pitch,
            category: None,
            seed: None,
            range: None,
        }));
    }

    pub fn play_request(&self, request: PlayRequest) {
        self.send(Request::Play(request));
    }

    pub fn stop_sound(&self, category: Option<Category>, name: Option<&str>) {
        self.send(Request::StopSound {
            category,
            name: name.map(|name| name.to_string()),
        });
    }

    pub fn play_record(&self, event: &str, at: [i32; 3]) {
        self.send(Request::Record {
            event: event.to_string(),
            at,
        });
    }

    pub fn stop_record(&self, at: [i32; 3]) {
        self.send(Request::StopRecord(at));
    }

    pub fn stop_all_records(&self) {
        self.send(Request::StopAllRecords);
    }

    /// Starts the background track of a sound event.
    pub fn play_track(&self, event: &str) {
        self.send(Request::PlayTrack(event.to_string()));
    }

    pub fn stop_track(&self) {
        self.send(Request::StopTrack);
    }

    /// Whether the background track started by `play_track` still plays.
    pub fn track_playing(&self) -> bool {
        self.track.playing.load(Ordering::Relaxed)
    }

    /// The sound file of the track playing, without folder or extension
    /// prefix of the sound tree, e.g. `music/game/calm1`.
    pub fn track_file(&self) -> Option<String> {
        self.track.file.lock().ok()?.clone()
    }

    pub fn set_music(&self, context: Option<MusicContext>) {
        self.send(Request::Music(context));
    }

    fn send(&self, request: Request) {
        if let Some(tx) = &self.requests {
            let _ = tx.send(request);
        }
    }
}

pub(crate) struct Output {
    stream: Stream,
    pub(crate) rate: u32,
    /// Set by the stream when its device went away.
    lost: Arc<AtomicBool>,
}

/// The names of the output devices, for the Device button.
pub fn output_devices() -> Vec<String> {
    let mut names = Vec::new();
    let Ok(devices) = cpal::default_host().output_devices() else {
        return names;
    };
    for device in devices {
        if let Ok(description) = device.description() {
            let name = description.name().to_string();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn named_device(host: &cpal::Host, name: &str) -> Option<cpal::Device> {
    host.output_devices().ok()?.find(|device| {
        device
            .description()
            .is_ok_and(|description| description.name() == name)
    })
}

pub(crate) fn open_output(
    commands: Arc<ArrayQueue<Command>>,
    volumes: Arc<Volumes>,
    listener: Arc<SharedListener>,
    name: Option<&str>,
) -> Result<Output, String> {
    let host = cpal::default_host();
    let named = name.and_then(|name| named_device(&host, name));
    if let (Some(name), None) = (name, &named) {
        log::warn!("audio device {name} is not there, using the default one");
    }
    let device = named
        .or_else(|| host.default_output_device())
        .ok_or_else(|| "no output device".to_string())?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let format = config.sample_format();
    let config: StreamConfig = config.into();
    let rate = config.sample_rate;
    let lost = Arc::new(AtomicBool::new(false));
    let on_error = lost.clone();
    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, config, commands, volumes, listener, on_error),
        SampleFormat::I16 => build::<i16>(&device, config, commands, volumes, listener, on_error),
        SampleFormat::U16 => build::<u16>(&device, config, commands, volumes, listener, on_error),
        SampleFormat::I32 => build::<i32>(&device, config, commands, volumes, listener, on_error),
        other => Err(format!("unsupported sample format {other}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Output { stream, rate, lost })
}

fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    commands: Arc<ArrayQueue<Command>>,
    volumes: Arc<Volumes>,
    listener: Arc<SharedListener>,
    lost: Arc<AtomicBool>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let mut mixer = Mixer::new(config.sample_rate, volumes);
    let mut scratch = vec![0.0f32; SCRATCH_VALUES];
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                while let Some(command) = commands.pop() {
                    match command {
                        Command::Play(voice) => {
                            mixer.add(voice);
                        }
                        Command::Stop(category, name) => {
                            mixer.stop_matching(category, name.as_deref());
                        }
                    }
                }
                mixer.set_listener(listener.load());
                for chunk in data.chunks_mut(scratch.len()) {
                    let part = &mut scratch[..chunk.len()];
                    mixer.render(part, channels);
                    for (out, value) in chunk.iter_mut().zip(part.iter()) {
                        *out = T::from_sample(*value);
                    }
                }
            },
            move |error| {
                if matches!(
                    error.kind(),
                    cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
                ) {
                    // The worker opens another and logs it once.
                    lost.store(true, Ordering::Relaxed);
                } else {
                    log::warn!("audio stream: {error}");
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/// The shortest time between two tries to open the output again.
const REOPEN_PAUSE: Duration = Duration::from_secs(2);

/// Whether to try opening the output now: at once the first time, then every [`REOPEN_PAUSE`].
fn try_now(needed: bool, since_last_try: Option<Duration>) -> bool {
    needed && since_last_try.is_none_or(|since| since >= REOPEN_PAUSE)
}

fn worker<F: SoundFiles>(
    files: F,
    catalog: Catalog,
    volumes: Arc<Volumes>,
    listener: Arc<SharedListener>,
    active: Arc<AtomicBool>,
    track: Arc<TrackState>,
    requests: Receiver<Request>,
) {
    let commands = Arc::new(ArrayQueue::new(MAX_VOICES * 2));
    let mut output = match open_output(commands.clone(), volumes.clone(), listener.clone(), None) {
        Ok(output) => output,
        Err(error) => {
            log::warn!("audio disabled: {error}");
            return;
        }
    };
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0x9E37_79B9, |d| d.as_nanos() as u64);
    let mut core = Core::new(
        files,
        catalog,
        volumes.clone(),
        commands.clone(),
        output.rate,
        seed,
    );
    let mut device: Option<String> = None;
    let mut needs_reopening = false;
    let mut last_try: Option<Instant> = None;
    let mut failure_logged = false;
    let started = Instant::now();
    active.store(true, Ordering::Relaxed);
    log::info!("audio output at {} Hz", output.rate);
    loop {
        if output.lost.swap(false, Ordering::Relaxed) {
            needs_reopening = true;
            if !failure_logged {
                log::warn!("the audio device went away, opening one again");
                failure_logged = true;
            }
        }
        match requests.recv_timeout(WORKER_TICK) {
            Ok(Request::Device(name)) => {
                if name != device {
                    device = name;
                    needs_reopening = true;
                    last_try = None;
                    failure_logged = false;
                }
            }
            Ok(Request::Play(request)) => core.play(&request),
            Ok(Request::Music(context)) => {
                core.set_music(context, started.elapsed().as_secs_f64());
            }
            Ok(Request::PlayTrack(event)) => {
                let file = core.play_track(&event);
                if let Ok(mut slot) = track.file.lock() {
                    *slot = file;
                }
            }
            Ok(Request::StopTrack) => core.stop_track(),
            Ok(Request::Record { event, at }) => core.play_record(&event, at),
            Ok(Request::StopRecord(at)) => core.stop_record(at),
            Ok(Request::StopAllRecords) => core.stop_all_records(),
            Ok(Request::StopSound { category, name }) => {
                core.stop_sound(category, name.as_deref());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if try_now(needs_reopening, last_try.map(|at| at.elapsed())) {
            last_try = Some(Instant::now());
            // The old stream's voices go with it.
            match open_output(
                commands.clone(),
                volumes.clone(),
                listener.clone(),
                device.as_deref(),
            ) {
                Ok(opened) => {
                    core.stop_sound(None, None);
                    core.set_output_rate(opened.rate);
                    drop(std::mem::replace(&mut output, opened).stream);
                    needs_reopening = false;
                }
                Err(error) => {
                    if !failure_logged {
                        log::warn!("cannot open the audio device: {error}");
                        failure_logged = true;
                    }
                }
            }
        } else if !needs_reopening && last_try.is_some_and(|at| at.elapsed() >= REOPEN_PAUSE) {
            // It has held for a while: a later failure is a new one.
            failure_logged = false;
        }
        core.tick(started.elapsed().as_secs_f64());
        track.playing.store(core.track_playing(), Ordering::Relaxed);
    }
    active.store(false, Ordering::Relaxed);
    drop(output.stream);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_is_tried_at_once_and_then_every_two_seconds() {
        assert!(!try_now(false, None));
        assert!(try_now(true, None));
        assert!(!try_now(true, Some(Duration::from_millis(1999))));
        assert!(try_now(true, Some(REOPEN_PAUSE)));
        assert!(!try_now(false, Some(REOPEN_PAUSE)));
    }
}
