use std::ops::Deref;
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

type Build<T> = Box<dyn FnOnce() -> T + Send>;
type Job = Box<dyn FnOnce() + Send>;

/// Jobs held back until the first frame is drawn, `None` from then on.
static AFTER_FIRST_FRAME: Mutex<Option<Vec<Job>>> = Mutex::new(Some(Vec::new()));

static BUILDS: Builds = Builds::new();

const CLOSE_WAIT: Duration = Duration::from_secs(5);

/// OpenGL shares one context lock between all threads, and wgpu panics when it cannot take it
/// within a second on Windows.
fn builds_in_background(backend: wgpu::Backend) -> bool {
    backend != wgpu::Backend::Gl
}

struct State {
    eager: bool,
    renderers: usize,
    closed: bool,
    running: usize,
}

struct Builds {
    state: Mutex<State>,
    idle: Condvar,
}

impl Builds {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                eager: false,
                renderers: 0,
                closed: false,
                running: 0,
            }),
            idle: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self, backend: wgpu::Backend) {
        let mut state = self.state();
        state.eager = !builds_in_background(backend);
        state.renderers += 1;
        state.closed = false;
    }

    /// Skips the job once the last renderer is gone.
    fn run(&self, job: impl FnOnce()) {
        {
            let mut state = self.state();
            if state.closed {
                return;
            }
            state.running += 1;
        }
        job();
        self.state().running -= 1;
        self.idle.notify_all();
    }

    /// With the last renderer, waits for the running jobs: the process may exit right after,
    /// and a driver must not be compiling then.
    fn close(&self) {
        let mut state = self.state();
        state.renderers = state.renderers.saturating_sub(1);
        if state.renderers > 0 {
            return;
        }
        state.closed = true;
        drop(
            self.idle
                .wait_timeout_while(state, CLOSE_WAIT, |state| state.running > 0),
        );
    }
}

/// Call before a renderer creates its first pipeline.
pub(crate) fn renderer_opened(backend: wgpu::Backend) {
    BUILDS.open(backend);
}

pub(crate) fn renderer_closed() {
    BUILDS.close();
}

/// A value built on a background thread. The first use waits for it, or builds it on the spot
/// when the background thread has not started yet.
pub struct Deferred<T>(Arc<LazyLock<T, Build<T>>>);

impl<T: Send + Sync + 'static> Deferred<T> {
    /// Starts building now: for what the title screen draws.
    pub fn now(build: impl FnOnce() -> T + Send + 'static) -> Self {
        let value = Self::lazy(build);
        if BUILDS.state().eager {
            LazyLock::force(&value.0);
        } else {
            rayon::spawn(value.job());
        }
        value
    }

    /// Starts building after the first frame: for what only a world draws. Building everything at
    /// once slows the start down.
    pub fn after_first_frame(build: impl FnOnce() -> T + Send + 'static) -> Self {
        let value = Self::lazy(build);
        if BUILDS.state().eager {
            LazyLock::force(&value.0);
            return value;
        }
        let mut waiting = AFTER_FIRST_FRAME
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match waiting.as_mut() {
            Some(jobs) => jobs.push(Box::new(value.job())),
            None => rayon::spawn(value.job()),
        }
        value
    }

    fn lazy(build: impl FnOnce() -> T + Send + 'static) -> Self {
        Self(Arc::new(LazyLock::new(Box::new(build) as Build<T>)))
    }

    fn job(&self) -> impl FnOnce() + Send + 'static {
        let value = Arc::clone(&self.0);
        move || {
            BUILDS.run(|| {
                LazyLock::force(&value);
            });
        }
    }
}

pub fn first_frame_drawn() {
    let jobs = AFTER_FIRST_FRAME
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    for job in jobs.into_iter().flatten() {
        rayon::spawn(job);
    }
}

impl<T> Clone for Deferred<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Deref for Deferred<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Barrier, mpsc};

    use super::*;

    #[test]
    fn concurrent_uses_share_one_build() {
        let builds = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&builds);
        let value = Deferred::now(move || counted.fetch_add(1, Ordering::Relaxed) + 7);
        let together = Barrier::new(4);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    together.wait();
                    assert_eq!(*value, 7);
                });
            }
        });
        assert_eq!(builds.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn held_back_values_work_before_and_after_the_first_frame() {
        let early = Deferred::after_first_frame(|| 1);
        assert_eq!(*early, 1);
        let (sender, built) = mpsc::channel();
        let _unused = Deferred::after_first_frame(move || sender.send(2));
        first_frame_drawn();
        assert_eq!(built.recv_timeout(Duration::from_secs(10)), Ok(2));
    }

    #[test]
    fn only_opengl_builds_everything_before_the_first_frame() {
        assert!(!builds_in_background(wgpu::Backend::Gl));
        for backend in [
            wgpu::Backend::Dx12,
            wgpu::Backend::Vulkan,
            wgpu::Backend::Metal,
        ] {
            assert!(builds_in_background(backend), "{backend:?}");
        }
    }

    #[test]
    fn closing_the_last_renderer_waits_for_running_jobs_and_skips_later_ones() {
        let builds = Builds::new();
        builds.open(wgpu::Backend::Vulkan);
        let finished = AtomicU32::new(0);
        let (started, running) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                builds.run(|| {
                    started.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(50));
                    finished.store(1, Ordering::SeqCst);
                });
            });
            running.recv().unwrap();
            builds.close();
            assert_eq!(finished.load(Ordering::SeqCst), 1);
        });
        builds.run(|| finished.store(2, Ordering::SeqCst));
        assert_eq!(finished.load(Ordering::SeqCst), 1);
    }
}
