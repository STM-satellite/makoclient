//! Reads and translates the selected shader pack on another thread, so that the game keeps drawing meanwhile.
//!
//! One job runs at a time and at most one more waits; a newer selection replaces the waiting one. A result is
//! used only if it is for what is selected when it arrives, whichever request started it. What is selected
//! includes a generation, which [`ShaderPacks::reload`] moves on, so that a Reload or new pack options always
//! translate again and nothing made before them is ever used. The last result is kept, so that leaving a world and
//! joining one again does not translate the same pack again.
//!
//! There is no timeout: a thread cannot be stopped from outside, so a timeout could only start the next job
//! beside a stuck one, and mako-shaderpack bounds the work of a translation itself (whole-pack budgets, #922).
use mako_render::shader_pack::{self, ProgramSet};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

type Made = Result<Arc<ProgramSet>, String>;
type Job = Box<dyn FnOnce() -> Made + Send>;

/// The pack to draw: the picked one in a 1.8.9 world, and out of a world (the title screen) the one the renderer
/// already has, so that it is not dropped and made again for the next world. Nothing in 1.21.11.
pub(crate) fn wanted(
    picked: Option<&str>,
    in_world: bool,
    drawn: bool,
    v774: bool,
) -> Option<&str> {
    picked.filter(|_| !v774 && (in_world || drawn))
}

/// A pack by name, for a dimension, as of a generation.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    name: String,
    dimension: i32,
    generation: u64,
}

struct Running {
    key: Key,
    made: mpsc::Receiver<Made>,
}

#[derive(Default)]
pub(crate) struct ShaderPacks {
    generation: u64,
    selected: Option<Key>,
    active: Option<Arc<ProgramSet>>,
    /// The last programs that were made, newest last, for the selections they were made for: one per dimension
    /// at most [`CACHED`], so that going through a portal and back does not translate again.
    cached: Vec<(Key, Arc<ProgramSet>)>,
    /// [`crate::shader_options::saves`] when this last looked, so options saved by any menu make a reload.
    saves: u64,
    error: Option<String>,
    running: Option<Running>,
    waiting: Option<(Key, Job)>,
}

/// The overworld, the nether and the end.
const CACHED: usize = 3;

impl ShaderPacks {
    /// Makes the selected pack again from its files and saved options, and anything selected later too. The
    /// programs drawn now stay until the new ones are there.
    pub(crate) fn reload(&mut self) {
        self.generation += 1;
        self.cached.clear();
    }

    fn cached(&self, key: &Key) -> Option<&Arc<ProgramSet>> {
        self.cached
            .iter()
            .find(|(cached, _)| cached == key)
            .map(|(_, programs)| programs)
    }

    /// Nothing selected and nothing being made.
    pub(crate) fn idle(&self) -> bool {
        self.selected.is_none() && self.running.is_none() && self.waiting.is_none()
    }

    /// Drops the programs kept for joining a world again.
    pub(crate) fn forget(&mut self) {
        self.cached.clear();
    }

    /// Why the selected pack is not drawn, if it could not be read or translated.
    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// What the menu is told: `wanted` if a pack should be drawn now, and what the renderer says of it. The pack
    /// is loading until it is translated and its pipelines are installed, so "No errors" means it is drawn.
    pub(crate) fn menu_state<'a>(
        &'a self,
        wanted: bool,
        renderer_error: Option<&'a str>,
        building: bool,
        unavailable: bool,
        in_world: bool,
    ) -> crate::mod_menu::ShaderState<'a> {
        let error = self.error().or(renderer_error);
        crate::mod_menu::ShaderState {
            error,
            loading: wanted && error.is_none() && (self.loading() || building),
            unavailable,
            in_world,
        }
    }

    /// Whether programs for the selection are still being made.
    pub(crate) fn loading(&self) -> bool {
        self.error.is_none()
            && self
                .selected
                .as_ref()
                .is_some_and(|key| self.cached(key).is_none())
    }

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
            Err(error) => self.finish(key, Err(format!("cannot start loading: {error}"))),
        }
    }

    fn finish(&mut self, key: Key, made: Made) {
        if self.selected.as_ref() != Some(&key) {
            return;
        }
        match made {
            Ok(programs) => {
                self.error = None;
                self.active = Some(programs.clone());
                self.cached.retain(|(cached, _)| {
                    (&cached.name, cached.dimension) != (&key.name, key.dimension)
                });
                self.cached.push((key, programs));
                if self.cached.len() > CACHED {
                    self.cached.remove(0);
                }
            }
            Err(error) => {
                log::error!("cannot load shader pack {}: {error}", key.name);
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
            self.finish(key, made);
        }
        if let Some((key, job)) = self.waiting.take() {
            self.spawn(key, job);
        }
    }

    /// The programs to draw with now: `None` until those of the selection are ready, except that a pack chosen
    /// in place of another in the same dimension, or the same pack made again, keeps the one before meanwhile.
    pub(crate) fn select(
        &mut self,
        name: Option<&str>,
        dimension: i32,
        dir: impl FnOnce() -> Option<PathBuf>,
    ) -> Option<&Arc<ProgramSet>> {
        let saves = crate::shader_options::saves();
        if saves != self.saves {
            // Pack options were saved, from whichever menu: what was made with the old ones is old.
            self.saves = saves;
            self.reload();
        }
        let key = name.map(|name| Key {
            name: name.to_owned(),
            dimension,
            generation: self.generation,
        });
        if self.selected != key {
            // Another dimension's programs are wrong in this one, so it is drawn without a pack until they come.
            let same_dimension = matches!(
                (&self.selected, &key),
                (Some(old), Some(new)) if old.dimension == new.dimension
            );
            if !same_dimension {
                self.active = None;
            }
            self.selected.clone_from(&key);
            self.error = None;
            self.waiting = None;
            let cached = key.as_ref().and_then(|key| self.cached(key)).cloned();
            if let Some(programs) = cached {
                self.active = Some(programs);
            } else if let Some(key) = key {
                let name = key.name.clone();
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
        Key {
            name: name.to_owned(),
            dimension: 0,
            generation: 0,
        }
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

    /// Two small packs, `p` and `q`, with one option each.
    fn counted() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in ["p", "q"] {
            let shaders = dir.path().join(name).join("shaders");
            std::fs::create_dir_all(&shaders).unwrap();
            std::fs::write(
                shaders.join("final.fsh"),
                "#define SIZE 2 // [1 2]\nvoid main(){gl_FragColor=vec4(SIZE);}",
            )
            .unwrap();
        }
        dir
    }

    #[test]
    fn a_reload_translates_again_and_drops_what_was_made_before_it() {
        let dir = counted();
        let path = || Some(dir.path().to_owned());
        let mut packs = ShaderPacks::default();
        packs.select(Some("p"), 0, path);
        assert!(packs.loading());
        drain(&mut packs);
        let first = packs.select(Some("p"), 0, path).cloned().unwrap();
        assert!(!packs.loading());

        // New options are saved and the pack reloaded: the old programs stay until the new ones are there.
        std::fs::write(dir.path().join("p.txt"), "").unwrap();
        packs.reload();
        let meanwhile = packs.select(Some("p"), 0, path).cloned();
        assert!(meanwhile.is_some_and(|programs| Arc::ptr_eq(&programs, &first)));
        assert!(packs.loading());
        drain(&mut packs);
        let second = packs.select(Some("p"), 0, path).cloned().unwrap();
        assert!(!Arc::ptr_eq(&first, &second), "it was translated again");

        // A result that a reload made old is never used, also when it is the one that arrives.
        let (job, started, release) = held(Ok(first.clone()));
        let old = packs.selected.clone().unwrap();
        packs.request(old, job);
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        packs.reload();
        let current = Key {
            generation: packs.generation,
            ..key("p")
        };
        packs.selected = Some(current.clone());
        packs.request(current, Box::new(|| Err("current".into())));
        release.send(()).unwrap();
        drain(&mut packs);
        assert!(
            packs
                .active
                .as_ref()
                .is_none_or(|active| !Arc::ptr_eq(active, &first))
        );
    }

    #[test]
    fn a_world_joined_again_takes_the_last_programs_without_translating() {
        let dir = counted();
        let path = || Some(dir.path().to_owned());
        let mut packs = ShaderPacks::default();
        packs.select(Some("p"), 0, path);
        drain(&mut packs);
        let made = packs.select(Some("p"), 0, path).cloned().unwrap();
        // Out of the world, then in it again.
        assert!(packs.select(None, 0, path).is_none());
        let again = packs
            .select(Some("p"), 0, || panic!("nothing is read"))
            .cloned();
        assert!(again.is_some_and(|again| Arc::ptr_eq(&again, &made)));
        assert!(packs.running.is_none() && !packs.loading());
        // Turning the pack off forgets them.
        packs.select(None, 0, path);
        packs.forget();
        packs.select(Some("p"), 0, path);
        assert!(packs.loading());
        drain(&mut packs);
        // Another dimension is not the same programs, and Reload forgets them.
        packs.select(Some("p"), -1, path);
        assert!(packs.loading());
        drain(&mut packs);
        packs.reload();
        packs.select(None, 0, path);
        packs.select(Some("p"), -1, path);
        assert!(packs.loading());
        drain(&mut packs);
    }

    #[test]
    fn a_portal_and_back_takes_each_dimensions_programs_without_translating() {
        let dir = counted();
        let path = || Some(dir.path().to_owned());
        let mut packs = ShaderPacks::default();
        let mut made = Vec::new();
        for dimension in [0, -1, 1] {
            packs.select(Some("p"), dimension, path);
            drain(&mut packs);
            made.push(packs.select(Some("p"), dimension, path).cloned().unwrap());
        }
        for (dimension, made) in [0, -1, 1, 0].into_iter().zip(made.iter().cycle()) {
            let again = packs
                .select(Some("p"), dimension, || panic!("nothing is read"))
                .cloned();
            assert!(again.is_some_and(|again| Arc::ptr_eq(&again, made)));
            assert!(!packs.loading());
        }
        // A fourth pack and dimension pushes out the oldest, and only that.
        packs.select(Some("q"), 0, path);
        drain(&mut packs);
        assert_eq!(packs.cached.len(), CACHED);
    }

    #[test]
    fn options_saved_by_any_menu_translate_again() {
        let dir = counted();
        let path = || Some(dir.path().to_owned());
        let mut packs = ShaderPacks::default();
        packs.select(Some("p"), 0, path);
        drain(&mut packs);
        let first = packs.select(Some("p"), 0, path).cloned().unwrap();
        // Out of the world, options are saved by another menu (as the 1.21.11 one), with no Reload asked for.
        packs.select(None, 0, path);
        let mut options = crate::shader_options::PackOptions::open(dir.path(), "p")
            .unwrap()
            .unwrap();
        options.save(dir.path()).unwrap();
        let meanwhile = packs.select(Some("p"), 0, path).cloned();
        assert!(
            meanwhile.is_none(),
            "the old programs are not taken from the cache"
        );
        assert!(packs.loading());
        drain(&mut packs);
        let second = packs.select(Some("p"), 0, path).cloned().unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
    }

    #[test]
    fn a_pack_drawn_stays_through_the_title_screen() {
        let glow = Some("glow");
        assert_eq!(wanted(glow, true, false, false), glow);
        assert_eq!(
            wanted(glow, false, true, false),
            glow,
            "kept for the next world"
        );
        assert_eq!(
            wanted(glow, false, false, false),
            None,
            "not loaded out of a world"
        );
        assert_eq!(
            wanted(glow, false, true, true),
            None,
            "1.21.11 takes it away"
        );
        assert_eq!(wanted(None, true, true, false), None, "None at once");
        // Joining again in the same dimension takes the same programs, so the renderer has nothing to make.
        let dir = counted();
        let path = || Some(dir.path().to_owned());
        let mut packs = ShaderPacks::default();
        packs.select(wanted(Some("p"), true, false, false), 0, path);
        drain(&mut packs);
        let drawn = packs.select(Some("p"), 0, path).cloned().unwrap();
        let title = packs
            .select(wanted(Some("p"), false, true, false), 0, path)
            .cloned();
        let back = packs
            .select(wanted(Some("p"), true, true, false), 0, path)
            .cloned();
        assert!(title.is_some_and(|title| Arc::ptr_eq(&title, &drawn)));
        assert!(back.is_some_and(|back| Arc::ptr_eq(&back, &drawn)));
    }

    #[test]
    fn the_menu_waits_for_the_pipelines_too() {
        let dir = counted();
        let path = || Some(dir.path().to_owned());
        let mut packs = ShaderPacks::default();
        packs.select(Some("p"), 0, path);
        assert!(
            packs.menu_state(true, None, false, false, true).loading,
            "translating"
        );
        drain(&mut packs);
        packs.select(Some("p"), 0, path);
        // Translated, but the renderer still makes its pipelines: not "No errors" yet.
        assert!(packs.menu_state(true, None, true, false, true).loading);
        let drawn = packs.menu_state(true, None, false, false, true);
        assert!(!drawn.loading && drawn.error.is_none());
        // A renderer error is shown, and is not loading.
        let failed = packs.menu_state(true, Some("final: bad"), false, false, true);
        assert_eq!(failed.error, Some("final: bad"));
        assert!(!failed.loading);
        // Nothing wanted is never loading.
        assert!(!packs.menu_state(false, None, true, false, true).loading);
    }

    #[test]
    fn errors_are_kept_for_the_menu() {
        let dir = counted();
        let path = || Some(dir.path().to_owned());
        let mut packs = ShaderPacks::default();
        packs.select(Some("missing"), 0, path);
        drain(&mut packs);
        assert!(packs.error().is_some_and(|error| !error.is_empty()));
        assert!(!packs.loading());
        packs.select(Some("p"), 0, path);
        assert_eq!(packs.error(), None, "a new selection starts clean");
        drain(&mut packs);
        assert!(packs.active.is_some() && packs.error().is_none());
    }
}
