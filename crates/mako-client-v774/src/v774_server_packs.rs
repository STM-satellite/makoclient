//! Server resource packs, the glue between [`server_packs::Flow`] and the connection.
//!
//! In play state the game owns a [`PlayPacks`]: it turns the steps of the flow into responses,
//! downloads on a worker thread and tells the game when to reload its assets. In configuration
//! state, before the game exists, [`ConfigPacks`] does the same from the connection's own
//! threads (the server waits for a final status before it ends the configuration, so the
//! answers cannot wait for the game); the consent question reaches the title screen through
//! [`take_config_prompt`]. The pack is checked (opened as a resource pack) before the
//! "successfully loaded" answer; the game rebuilds its assets from the published stack once it
//! starts.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mako_assets::ResourcePack;
use mako_client_base::pack_download;
use mako_client_base::server_packs::{self, Flow, Offer, Step};
use mako_protocol::v774::configuration::clientbound::AddResourcePack;
use mako_protocol::v774::{ConfigPackHandler, PackReplies};

/// How long the title screen has to answer a consent question in configuration state before the
/// pack counts as declined.
const CONFIG_PROMPT_WAIT: Duration = Duration::from_secs(25);

pub fn offer(pack: &AddResourcePack) -> Offer {
    Offer {
        uuid: pack.uuid,
        url: pack.url.clone(),
        hash: pack.hash.clone(),
        forced: pack.forced,
        prompt: pack.prompt.as_ref().map(|text| text.plain_text()),
    }
}

/// Downloads a pack (blocking) with the shared size limit, hash check and cache.
pub fn fetch(
    offer: &Offer,
    cancelled: &AtomicBool,
    progress: &dyn Fn(u64, Option<u64>),
) -> Result<ResourcePack, String> {
    let cache = mako_client_base::skins::cache_dir().map(|dir| pack_download::cache_folder(&dir));
    pack_download::download(
        &offer.url,
        &offer.hash,
        cache.as_deref(),
        cancelled,
        progress,
    )
    .map_err(|error| format!("{error:#}"))
}

/// What the game has to do after a step.
#[derive(Debug, Default)]
pub struct PackEffects {
    pub replies: Vec<(u128, i32)>,
    pub ask: Option<Offer>,
    pub reload: bool,
    pub disconnect: Option<String>,
}

/// What the download toast says now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadNote {
    /// No answer from a server: not yet, or none was needed (the pack was cached).
    Title {
        index: usize,
        count: usize,
    },
    Percent {
        index: usize,
        count: usize,
        percent: u64,
    },
    /// The server did not say how long the file is.
    Bytes {
        index: usize,
        count: usize,
        bytes: u64,
    },
    Failed {
        failed: usize,
        count: usize,
    },
}

/// The downloads since the last time none was waiting.
#[derive(Default)]
struct Batch {
    started: usize,
    failed: usize,
    done: Arc<AtomicU64>,
    /// Zero while unknown.
    total: Arc<AtomicU64>,
    /// The server answered the latest download.
    answered: Arc<AtomicBool>,
    shown: Option<(DownloadNote, bool)>,
    /// The note the batch ended with, until it is taken.
    last: Option<DownloadNote>,
}

impl Batch {
    fn running(&self, waiting: usize) -> Option<DownloadNote> {
        if self.started == 0 || waiting == 0 {
            return None;
        }
        let (index, count) = (self.started, self.started + waiting - 1);
        Some(self.progress(index, count))
    }

    /// What the latest download has to say.
    fn progress(&self, index: usize, count: usize) -> DownloadNote {
        if !self.answered.load(Ordering::Relaxed) {
            return DownloadNote::Title { index, count };
        }
        let done = self.done.load(Ordering::Relaxed);
        match self.total.load(Ordering::Relaxed) {
            0 => DownloadNote::Bytes {
                index,
                count,
                bytes: done,
            },
            total => DownloadNote::Percent {
                index,
                count,
                percent: (done.saturating_mul(100) / total).min(100),
            },
        }
    }

    fn end(&mut self) {
        if self.started == 0 {
            return;
        }
        let count = self.started;
        self.last = Some(if self.failed > 0 {
            DownloadNote::Failed {
                failed: self.failed,
                count,
            }
        } else {
            self.progress(count, count)
        });
        self.started = 0;
        self.failed = 0;
    }

    /// The toast's text when it changed, and whether the batch is over.
    fn note(&mut self, waiting: usize) -> Option<(DownloadNote, bool)> {
        let now = match self.last.take() {
            Some(last) => (last, true),
            None => (self.running(waiting)?, false),
        };
        (self.shown.replace(now) != Some(now)).then_some(now)
    }
}

/// The packs of one play session.
pub struct PlayPacks {
    flow: Flow,
    done: Receiver<(u128, Result<ResourcePack, String>)>,
    sender: Sender<(u128, Result<ResourcePack, String>)>,
    cancelled: Arc<AtomicBool>,
    batch: Batch,
}

impl PlayPacks {
    /// Continues from the packs the configuration state accepted, if any.
    pub fn new(mut flow: Flow) -> Self {
        let steps = flow.enter_play();
        let (sender, done) = channel();
        let mut packs = Self {
            flow,
            done,
            sender,
            cancelled: Arc::new(AtomicBool::new(false)),
            batch: Batch::default(),
        };
        packs.run(steps);
        packs
    }

    pub fn push(&mut self, offer: Offer) -> PackEffects {
        let steps = self.flow.push(offer);
        self.run(steps)
    }

    pub fn pop(&mut self, uuid: Option<u128>) -> PackEffects {
        let steps = self.flow.pop(uuid);
        self.run(steps)
    }

    pub fn answer(&mut self, uuid: u128, accept: bool) -> PackEffects {
        let steps = self.flow.answer(uuid, accept);
        self.run(steps)
    }

    pub fn reloaded(&mut self, ok: bool) -> PackEffects {
        let steps = self.flow.reloaded(ok);
        server_packs::publish(self.flow.active());
        self.run(steps)
    }

    /// Finished downloads.
    pub fn poll(&mut self) -> PackEffects {
        let mut effects = PackEffects::default();
        while let Ok((uuid, result)) = self.done.try_recv() {
            if result.is_err() && !self.flow.download_abandoned() {
                self.batch.failed += 1;
            }
            let steps = self.flow.downloaded(uuid, result);
            merge(&mut effects, self.run(steps));
            if self.flow.downloading() == 0 {
                self.batch.end();
            }
        }
        effects
    }

    /// What the download toast should say, when that changed.
    pub fn download_note(&mut self) -> Option<(DownloadNote, bool)> {
        self.batch.note(self.flow.downloading())
    }

    /// The stack the next asset reload builds on: active packs and the ones being applied.
    pub fn stack(&self) -> Vec<ResourcePack> {
        self.flow.pending_stack()
    }

    pub fn flow(&self) -> &Flow {
        &self.flow
    }

    fn run(&mut self, steps: Vec<Step>) -> PackEffects {
        let mut effects = PackEffects::default();
        for step in steps {
            match step {
                Step::Reply(uuid, status) => effects.replies.push((uuid, status)),
                Step::Ask(offer) => effects.ask = Some(offer),
                Step::Download(offer) => {
                    let sender = self.sender.clone();
                    let cancelled = Arc::new(AtomicBool::new(false));
                    self.cancelled = cancelled.clone();
                    self.batch.started += 1;
                    self.batch.done = Arc::new(AtomicU64::new(0));
                    self.batch.total = Arc::new(AtomicU64::new(0));
                    self.batch.answered = Arc::new(AtomicBool::new(false));
                    let (done, total) = (self.batch.done.clone(), self.batch.total.clone());
                    let answered = self.batch.answered.clone();
                    let failed = self.sender.clone();
                    let uuid = offer.uuid;
                    let spawned = std::thread::Builder::new()
                        .name("v774-resource-pack".into())
                        .spawn(move || {
                            let result = fetch(&offer, &cancelled, &|got, length| {
                                done.store(got, Ordering::Relaxed);
                                total.store(length.unwrap_or(0), Ordering::Relaxed);
                                answered.store(true, Ordering::Relaxed);
                            });
                            let _ = sender.send((offer.uuid, result));
                        });
                    if let Err(error) = spawned {
                        log::warn!("cannot start the resource pack download: {error}");
                        let _ = failed.send((uuid, Err(error.to_string())));
                    }
                }
                Step::Reload => effects.reload = true,
                Step::Disconnect(reason) => effects.disconnect = Some(reason),
            }
        }
        if self.flow.download_abandoned() {
            self.cancelled.store(true, Ordering::Relaxed);
        }
        effects
    }
}

impl Drop for PlayPacks {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

fn merge(into: &mut PackEffects, from: PackEffects) {
    into.replies.extend(from.replies);
    into.ask = from.ask.or(into.ask.take());
    into.reload |= from.reload;
    into.disconnect = from.disconnect.or(into.disconnect.take());
}

/// A consent question from the configuration state.
pub struct ConfigPrompt {
    pub offer: Offer,
    answer: Sender<bool>,
}

impl ConfigPrompt {
    pub fn answer(self, accept: bool) {
        let _ = self.answer.send(accept);
    }
}

static PENDING_PROMPT: Mutex<Option<ConfigPrompt>> = Mutex::new(None);

/// The consent question the connection is waiting on, if any. The title screen shows it.
pub fn take_config_prompt() -> Option<ConfigPrompt> {
    PENDING_PROMPT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

struct ConfigState {
    flow: Flow,
    replies: Option<PackReplies>,
    disconnect: Option<String>,
    cancelled: Arc<AtomicBool>,
}

/// Configuration-state handling of server packs; see the module comment.
#[derive(Clone)]
pub struct ConfigPacks {
    state: Arc<Mutex<ConfigState>>,
}

impl Default for ConfigPacks {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigPacks {
    pub fn new() -> Self {
        server_packs::publish(Vec::new());
        Self {
            state: Arc::new(Mutex::new(ConfigState {
                flow: Flow::new(),
                replies: None,
                disconnect: None,
                cancelled: Arc::new(AtomicBool::new(false)),
            })),
        }
    }

    /// The flow with what the configuration state decided, for the game.
    pub fn take_flow(&self) -> Flow {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut state.flow)
    }

    fn run(&self, steps: Vec<Step>) {
        for step in steps {
            match step {
                Step::Reply(uuid, status) => {
                    let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(replies) = &state.replies {
                        replies.send(uuid, status);
                    }
                }
                Step::Ask(offer) => self.ask(offer),
                Step::Download(offer) => {
                    let this = self.clone();
                    let cancelled = Arc::new(AtomicBool::new(false));
                    self.state
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .cancelled = cancelled.clone();
                    let uuid = offer.uuid;
                    let spawned = std::thread::Builder::new()
                        .name("v774-config-pack".into())
                        .spawn(move || {
                            let result = fetch(&offer, &cancelled, &|_, _| {});
                            let steps = this.with_flow(|flow| flow.downloaded(offer.uuid, result));
                            this.run(steps);
                        });
                    if let Err(error) = spawned {
                        log::warn!("cannot start the resource pack download: {error}");
                        let steps =
                            self.with_flow(|flow| flow.downloaded(uuid, Err(error.to_string())));
                        self.run(steps);
                    }
                }
                Step::Reload => {
                    // Nothing is on screen yet: the pack was opened as a resource pack by the
                    // download, which is what a reload can fail on. The game builds its assets
                    // from the published stack when it starts.
                    let steps = self.with_flow(|flow| {
                        server_packs::publish(flow.pending_stack());
                        let steps = flow.reloaded(true);
                        server_packs::publish(flow.active());
                        steps
                    });
                    self.run(steps);
                }
                Step::Disconnect(reason) => {
                    self.state
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .disconnect = Some(reason);
                }
            }
        }
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.flow.download_abandoned() {
            state.cancelled.store(true, Ordering::Relaxed);
        }
    }

    fn with_flow<T>(&self, f: impl FnOnce(&mut Flow) -> T) -> T {
        f(&mut self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flow)
    }

    fn ask(&self, offer: Offer) {
        let (answer, wait) = channel();
        *PENDING_PROMPT
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(ConfigPrompt {
            offer: offer.clone(),
            answer,
        });
        let this = self.clone();
        let spawned = std::thread::Builder::new()
            .name("v774-config-consent".into())
            .spawn(move || {
                let accept = wait.recv_timeout(CONFIG_PROMPT_WAIT).unwrap_or(false);
                let steps = this.with_flow(|flow| flow.answer(offer.uuid, accept));
                this.run(steps);
            });
        if let Err(error) = spawned {
            log::warn!("cannot wait for the resource pack answer: {error}");
        }
    }
}

impl ConfigPackHandler for ConfigPacks {
    fn push(&self, pack: AddResourcePack, replies: PackReplies) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replies = Some(replies);
        let steps = self.with_flow(|flow| flow.push(offer(&pack)));
        self.run(steps);
    }

    fn pop(&self, uuid: Option<u128>) {
        let steps = self.with_flow(|flow| flow.pop(uuid));
        self.run(steps);
    }

    fn disconnect(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .disconnect
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_download_toast_counts_the_batch_and_says_how_it_ended() {
        let mut batch = Batch::default();
        assert_eq!(batch.note(0), None);
        batch.started = 1;
        let title = |index, count| DownloadNote::Title { index, count };
        let percent = |index, count, percent| DownloadNote::Percent {
            index,
            count,
            percent,
        };
        assert_eq!(batch.note(2), Some((title(1, 2), false)));
        assert_eq!(batch.note(2), None);
        batch.answered.store(true, Ordering::Relaxed);
        batch.total.store(200, Ordering::Relaxed);
        batch.done.store(50, Ordering::Relaxed);
        assert_eq!(batch.note(2), Some((percent(1, 2, 25), false)));
        batch.started = 2;
        batch.total.store(0, Ordering::Relaxed);
        let bytes = DownloadNote::Bytes {
            index: 2,
            count: 2,
            bytes: 50,
        };
        assert_eq!(batch.note(1), Some((bytes, false)));
        // The same text once more, now final.
        batch.end();
        assert_eq!(batch.note(0), Some((bytes, true)));
        // A cached pack: nothing to report from start to end.
        batch.answered.store(false, Ordering::Relaxed);
        batch.started = 1;
        batch.end();
        assert_eq!(batch.note(0), Some((title(1, 1), true)));
        batch.started = 1;
        batch.failed = 1;
        batch.end();
        let failed = DownloadNote::Failed {
            failed: 1,
            count: 1,
        };
        assert_eq!(batch.note(0), Some((failed, true)));
    }
}
