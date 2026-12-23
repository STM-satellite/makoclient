//! Reads and translates the selected shader pack on another thread, so that the game keeps drawing meanwhile.
//!
//! One job runs at a time and at most one more waits; a newer selection replaces the waiting one. A result is
//! used only if it is for what is selected when it arrives, whichever request started it.
use mako_render::shader_pack::{self, ProgramSet};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

type Made = Result<Arc<ProgramSet>, String>;
type Job = Box<dyn FnOnce() -> Made + Send>;
/// A pack by name, for a dimension.
type Key = (String, i32);

struct Running {
    key: Key,
    made: mpsc::Receiver<Made>,
}

#[derive(Default)]
pub(crate) struct ShaderPacks {
    selected: Option<Key>,
    active: Option<Arc<ProgramSet>>,
    error: Option<String>,
    running: Option<Running>,
    waiting: Option<(Key, Job)>,
}

impl ShaderPacks {
    fn request(&mut self, key: Key, job: Job) {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.key == key)
        {
            // What runs already is what is wanted.
            self.waiting = None;
        } else if self.running.is_some() {
            self.waiting = Some((key, job));
        } else {
            self.spawn(key, job);
        }
    }

    fn spawn(&mut self, key: Key, job: Job) {
        let (send, made) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("shader-loader".into())
            .spawn(move || {
                let _ = send.send(job());
            });
        match spawned {
            Ok(_) => self.running = Some(Running { key, made }),
            Err(error) => self.finish(&key, Err(format!("cannot start loading: {error}"))),
        }
    }

    fn finish(&mut self, key: &Key, made: Made) {
        if self.selected.as_ref() != Some(key) {
            return;
        }
        match made {
            Ok(programs) => {
                self.error = None;
                self.active = Some(programs);
            }
            Err(error) => {
                log::error!("cannot load shader pack {}: {error}", key.0);
                self.error = Some(error);
                self.active = None;
            }
        }
    }

    fn poll(&mut self) {
        let Some(running) = &self.running else {
            return;
        };
        let made = match running.made.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("the shader loader stopped".into()),
            Ok(made) => made,
        };
        if let Some(Running { key, .. }) = self.running.take() {
            self.finish(&key, made);
        }
        if let Some((key, job)) = self.waiting.take() {
            self.spawn(key, job);
        }
    }

    /// The programs to draw with now: `None` until those of the selection are ready, except that a pack chosen
    /// in place of another in the same dimension keeps that one meanwhile.
    pub(crate) fn select(
        &mut self,
        name: Option<&str>,
        dimension: i32,
        dir: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<&Arc<ProgramSet>> {
        let key = name.map(|name| (name.to_owned(), dimension));
        if self.selected != key {
            // Another dimension's programs are wrong in this one, so it is drawn without a pack until they come.
            let same_dimension = matches!(
                (&self.selected, &key),
                (Some((_, old)), Some((_, new))) if old == new
            );
            if !same_dimension {
                self.active = None;
            }
            self.selected.clone_from(&key);
            self.error = None;
            self.waiting = None;
            if let Some(key) = key {
                let name = key.0.clone();
                let dir = dir();
                self.request(
                    key,
                    Box::new(move || {
                        let dir = dir.ok_or("no shader pack directory")?;
                        let start = std::time::Instant::now();
                        let opened =
                            shader_pack::open(&dir, &name).map_err(|error| error.to_string())?;
                        let programs = opened
                            .programs(opened.variant(dimension))
                            .map_err(|error| error.to_string())?;
                        log::info!(
                            "shader pack {name}, dimension {dimension}: read and translated in {:?}",
                            start.elapsed()
                        );
                        Ok(Arc::new(programs))
                    }),
                );
            }
        }
        self.poll();
        self.active.as_ref()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn drain(packs: &mut ShaderPacks) {
        let until = Instant::now() + Duration::from_secs(10);
        while packs.running.is_some() {
            assert!(Instant::now() < until);
            packs.poll();
            std::thread::yield_now();
        }
    }

    fn key(name: &str) -> Key {
        (name.to_owned(), 0)
    }

    /// A job that says it started and then waits to be let go.
    fn held(made: Made) -> (Job, mpsc::Receiver<std::thread::ThreadId>, mpsc::Sender<()>) {
        let (entered, started) = mpsc::channel();
        let (release, waiting) = mpsc::channel::<()>();
        let job: Job = Box::new(move || {
            entered.send(std::thread::current().id()).unwrap();
            waiting.recv_timeout(Duration::from_secs(5)).unwrap();
            made
        });
        (job, started, release)
    }

    /// A job that must never run.
    fn never(ran: &mpsc::Sender<&'static str>, name: &'static str) -> Job {
        let ran = ran.clone();
        Box::new(move || {
            let _ = ran.send(name);
            Err(name.into())
        })
    }

    fn worlds() -> (tempfile::TempDir, Arc<ProgramSet>) {
        let dir = tempfile::tempdir().unwrap();
        let shaders = dir.path().join("worlds/shaders");
        std::fs::create_dir_all(shaders.join("world-1")).unwrap();
        std::fs::write(
            shaders.join("final.fsh"),
            "void main(){gl_FragColor=vec4(1.0);}",
        )
        .unwrap();
        std::fs::write(shaders.join("world-1/final.fsh"), "broken").unwrap();
        let opened = shader_pack::open(dir.path(), "worlds").unwrap();
        let programs = Arc::new(opened.programs(None).unwrap());
        (dir, programs)
    }

    #[test]
    fn superseded_work_never_reaches_the_renderer() {
        let mut packs = ShaderPacks::default();
        let (ran, never_ran) = mpsc::channel();
        packs.selected = Some(key("a"));
        let (job, started, release) = held(Err("obsolete".into()));
        packs.request(key("a"), job);
        let game = std::thread::current().id();
        assert_ne!(started.recv_timeout(Duration::from_secs(5)).unwrap(), game);
        packs.selected = Some(key("b"));
        packs.request(key("b"), never(&ran, "b"));
        packs.selected = Some(key("c"));
        packs.request(key("c"), Box::new(|| Err("current".into())));
        packs.poll();
        assert!(packs.error.is_none());
        release.send(()).unwrap();
        drain(&mut packs);
        assert_eq!(packs.error.as_deref(), Some("current"));
        assert!(never_ran.try_recv().is_err());
    }

    #[test]
    fn a_result_for_what_is_selected_again_is_used() {
        let (_dir, programs) = worlds();
        let mut packs = ShaderPacks::default();
        let (ran, never_ran) = mpsc::channel();
        packs.selected = Some(key("a"));
        let (job, started, release) = held(Ok(programs.clone()));
        packs.request(key("a"), job);
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        // Away and back while the first job runs: it is still the one wanted.
        packs.selected = Some(key("b"));
        packs.request(key("b"), never(&ran, "b"));
        packs.selected = Some(key("a"));
        packs.request(key("a"), never(&ran, "a again"));
        release.send(()).unwrap();
        drain(&mut packs);
        let active = packs.active.as_ref().unwrap();
        assert!(Arc::ptr_eq(active, &programs));
        assert!(packs.waiting.is_none() && never_ran.try_recv().is_err());
    }

    #[test]
    fn a_new_dimension_is_drawn_without_the_old_programs() {
        let (dir, _) = worlds();
        let mut packs = ShaderPacks::default();
        let path = || Some(dir.path().to_owned());
        packs.select(Some("worlds"), 0, path);
        drain(&mut packs);
        assert!(packs.select(Some("worlds"), 0, path).is_some());
        // The nether: nothing until its own programs are there, and they do not build.
        assert!(packs.select(Some("worlds"), -1, path).is_none());
        drain(&mut packs);
        assert!(packs.error.is_some() && packs.active.is_none());
        packs.select(Some("worlds"), 0, path);
        drain(&mut packs);
        assert!(packs.active.is_some() && packs.error.is_none());
        // Another pack in the same dimension keeps the one before until it is there.
        assert!(packs.select(Some("missing"), 0, path).is_some());
        drain(&mut packs);
        assert!(packs.error.is_some() && packs.active.is_none());
        packs.select(Some("worlds"), 0, path);
        packs.select(None, 0, path);
        assert!(packs.active.is_none());
        drain(&mut packs);
        assert!(packs.active.is_none() && packs.error.is_none());
    }
}
