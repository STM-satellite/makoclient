use std::sync::Arc;
use std::sync::mpsc::{Sender, channel, sync_channel};

use crossbeam_queue::ArrayQueue;

use crate::category::{Category, Volumes};
use crate::core::Command;
use crate::decode::Sample;
use crate::engine::{SharedListener, open_output};
use crate::mixer::{MAX_VOICES, Voice};

/// A sound output for short interface sounds: opens the default device on its own thread and plays decoded
/// samples at one volume. Dropping it closes the device.
pub struct Player {
    requests: Sender<(Arc<Sample>, f32)>,
    volumes: Arc<Volumes>,
}

impl Player {
    /// Opens the default output device. Blocks until the device is ready or has failed.
    pub fn open(volume: f32) -> Result<Self, String> {
        let volumes = Arc::new(Volumes::default());
        volumes.set(Category::Master, volume);
        let (requests, queue) = channel::<(Arc<Sample>, f32)>();
        let (ready, started) = sync_channel(1);
        let thread_volumes = volumes.clone();
        std::thread::Builder::new()
            .name("mako-ui-audio".into())
            .spawn(move || {
                let commands = Arc::new(ArrayQueue::new(MAX_VOICES));
                let output = match open_output(
                    commands.clone(),
                    thread_volumes,
                    Arc::new(SharedListener::default()),
                    None,
                ) {
                    Ok(output) => output,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                let _ = ready.send(Ok(()));
                for (sample, gain) in queue {
                    let voice =
                        Voice::sample(sample, output.rate, 1.0, gain, Category::Master, None);
                    let _ = commands.push(Command::Play(voice));
                }
                drop(output);
            })
            .map_err(|error| error.to_string())?;
        started
            .recv()
            .map_err(|_| "the audio thread stopped".to_string())??;
        Ok(Self { requests, volumes })
    }

    pub fn set_volume(&self, volume: f32) {
        self.volumes.set(Category::Master, volume);
    }

    pub fn play(&self, sample: Arc<Sample>) {
        let _ = self.requests.send((sample, 1.0));
    }
}
