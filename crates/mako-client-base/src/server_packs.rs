//! Server resource packs of the 1.21.11 client: what to answer when the server pushes or pops a
//! pack, in which order, and which packs are on the stack.
//!
//! [`Flow`] is the pure state machine. It takes events (a push, the player's answer, a finished
//! download, a finished reload, a pop) and returns the [`Step`]s to carry out: Resource Pack
//! Response statuses to send, the consent screen to show, the download to start, the reload to
//! run, the disconnect to do. The game and the configuration-state handler carry the steps out;
//! the difftest drives the same flow and compares the statuses with the real client's.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use mako_assets::ResourcePack;
use reqwest::Url;

use crate::pack_download::http_url;

/// Resource Pack Response result codes (minecraft.wiki, Java Edition protocol).
pub const LOADED: i32 = 0;
pub const DECLINED: i32 = 1;
pub const FAILED_DOWNLOAD: i32 = 2;
pub const ACCEPTED: i32 = 3;
pub const DOWNLOADED: i32 = 4;
pub const INVALID_URL: i32 = 5;
pub const FAILED_RELOAD: i32 = 6;
pub const DISCARDED: i32 = 7;

/// What the disconnect screen says when the player turns down a pack the server requires.
pub const REQUIRED_DISCONNECT: &str = "This server requires a custom resource pack";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub uuid: u128,
    pub url: String,
    pub hash: String,
    pub forced: bool,
    /// The server's prompt message as plain text.
    pub prompt: Option<String>,
}

/// What the player decided for this server so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Consent {
    /// Ask on the next push.
    #[default]
    Ask,
    Allowed,
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Send a Resource Pack Response.
    Reply(u128, i32),
    /// Show the consent screen for this pack.
    Ask(Offer),
    /// Download this pack (the answer comes back through [`Flow::downloaded`]).
    Download(Offer),
    /// Rebuild the assets with the pack stack as it is now (answer: [`Flow::reloaded`]).
    Reload,
    /// Leave the server with this message.
    Disconnect(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Asking,
    Downloading,
    /// Downloaded and waiting for the reload that brings it in.
    Applying,
    Active,
}

#[derive(Debug, Clone)]
struct Entry {
    offer: Offer,
    state: State,
    pack: Option<ResourcePack>,
}

/// The most packs one connection may have at once (waiting, downloading or on the stack).
pub const MAX_PACKS: usize = 64;
/// The most bytes of downloaded packs one connection keeps in memory.
pub const MAX_PACK_BYTES: u64 = 768 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
struct Running {
    uuid: u128,
    live: bool,
}

#[derive(Debug)]
pub struct Flow {
    consent: Consent,
    entries: Vec<Entry>,
    reloading: bool,
    running: Option<Running>,
    max_packs: usize,
    max_bytes: u64,
    /// Play state: a required pack whose download failed gets no status and no disconnect
    /// (recorded: `play_forced_bad_hash` in `traces/1.21.11-server-play/packserver.json`; in
    /// configuration state the client sends FAILED_DOWNLOAD and leaves).
    play: bool,
}

/// True for an address the client may fetch: http or https with a host and no credentials.
pub fn valid_url(address: &str) -> bool {
    Url::parse(address).ok().is_some_and(|url| http_url(&url))
}

impl Default for Flow {
    fn default() -> Self {
        Self::with_limits(MAX_PACKS, MAX_PACK_BYTES)
    }
}

impl Flow {
    pub fn new() -> Self {
        Self::default()
    }

    fn with_limits(max_packs: usize, max_bytes: u64) -> Self {
        Self {
            consent: Consent::default(),
            entries: Vec::new(),
            reloading: false,
            running: None,
            max_packs,
            max_bytes,
            play: false,
        }
    }

    /// The connection is in play state from now on. A download that the configuration state
    /// left unfinished starts again. A question it left unanswered is gone and never answered
    /// (recorded: `quick_finish_then_second` in `traces/1.21.11-server-play/config_packs.json`).
    pub fn enter_play(&mut self) -> Vec<Step> {
        self.play = true;
        self.running = None;
        self.entries.retain(|entry| entry.state != State::Asking);
        let mut steps = Vec::new();
        self.start_next(&mut steps);
        steps
    }

    /// True while the running download belongs to a pack that was removed or replaced, so the
    /// caller can cancel it.
    pub fn download_abandoned(&self) -> bool {
        self.running.is_some_and(|running| !running.live)
    }

    fn start_next(&mut self, steps: &mut Vec<Step>) {
        if self.running.is_some() {
            return;
        }
        let next = self
            .entries
            .iter()
            .find(|entry| entry.state == State::Downloading)
            .map(|entry| entry.offer.clone());
        if let Some(offer) = next {
            self.running = Some(Running {
                uuid: offer.uuid,
                live: true,
            });
            steps.push(Step::Download(offer));
        }
    }

    fn forget(&mut self, entry: &Entry) {
        if entry.state == State::Downloading
            && let Some(running) = &mut self.running
            && running.uuid == entry.offer.uuid
        {
            running.live = false;
        }
    }

    pub fn consent(&self) -> Consent {
        self.consent
    }

    /// The packs that are on the stack, in the order the server pushed them.
    pub fn active(&self) -> Vec<ResourcePack> {
        self.entries
            .iter()
            .filter(|entry| entry.state == State::Active)
            .filter_map(|entry| entry.pack.clone())
            .collect()
    }

    /// How many packs are being downloaded or waiting for it.
    pub fn downloading(&self) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.state == State::Downloading)
            .count()
    }

    /// The packs on the stack plus the ones a reload is about to bring in.
    pub fn pending_stack(&self) -> Vec<ResourcePack> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.state, State::Active | State::Applying))
            .filter_map(|entry| entry.pack.clone())
            .collect()
    }

    /// The ids behind [`Self::pending_stack`].
    pub fn pending_ids(&self) -> Vec<u128> {
        self.entries
            .iter()
            .filter(|entry| matches!(entry.state, State::Active | State::Applying))
            .map(|entry| entry.offer.uuid)
            .collect()
    }

    fn position(&self, uuid: u128) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.offer.uuid == uuid)
    }

    /// The pack will not be used. The real client sends nothing when the player turns down a
    /// pack the server requires; it just leaves (recorded: `forced_decline` in
    /// `traces/1.21.11-packs/packserver.json`).
    fn refuse(&self, offer: &Offer, status: i32, steps: &mut Vec<Step>) {
        if self.play && offer.forced && status == FAILED_DOWNLOAD {
            return;
        }
        if !(offer.forced && status == DECLINED) {
            steps.push(Step::Reply(offer.uuid, status));
        }
        if offer.forced {
            steps.push(Step::Disconnect(REQUIRED_DISCONNECT.into()));
        }
    }

    /// The server pushed a pack.
    pub fn push(&mut self, offer: Offer) -> Vec<Step> {
        let mut steps = Vec::new();
        if !valid_url(&offer.url) {
            steps.push(Step::Reply(offer.uuid, INVALID_URL));
            return steps;
        }
        // A push with a known id replaces that pack.
        if let Some(i) = self.position(offer.uuid) {
            let old = self.entries.remove(i);
            self.forget(&old);
            if old.state == State::Active {
                steps.push(Step::Reload);
            } else {
                steps.push(Step::Reply(old.offer.uuid, DISCARDED));
            }
        }
        if self.entries.len() >= self.max_packs {
            self.refuse(&offer, FAILED_DOWNLOAD, &mut steps);
            return steps;
        }
        match self.consent {
            Consent::Denied => self.refuse(&offer, DECLINED, &mut steps),
            Consent::Allowed => {
                self.accept(offer, &mut steps);
            }
            Consent::Ask => {
                self.entries.push(Entry {
                    offer: offer.clone(),
                    state: State::Asking,
                    pack: None,
                });
                steps.push(Step::Ask(offer));
            }
        }
        steps
    }

    fn accept(&mut self, offer: Offer, steps: &mut Vec<Step>) {
        steps.push(Step::Reply(offer.uuid, ACCEPTED));
        match self.position(offer.uuid) {
            Some(i) => self.entries[i].state = State::Downloading,
            None => self.entries.push(Entry {
                offer,
                state: State::Downloading,
                pack: None,
            }),
        }
        self.start_next(steps);
    }

    /// The player answered the consent screen. The answer counts for the rest of the connection.
    pub fn answer(&mut self, uuid: u128, accept: bool) -> Vec<Step> {
        let mut steps = Vec::new();
        self.consent = if accept {
            Consent::Allowed
        } else {
            Consent::Denied
        };
        let pending: Vec<u128> = self
            .entries
            .iter()
            .filter(|entry| entry.state == State::Asking)
            .map(|entry| entry.offer.uuid)
            .collect();
        for id in pending {
            let Some(i) = self.position(id) else { continue };
            let offer = self.entries[i].offer.clone();
            if accept {
                self.accept(offer, &mut steps);
            } else {
                self.entries.remove(i);
                self.refuse(&offer, DECLINED, &mut steps);
            }
        }
        let _ = uuid;
        steps
    }

    /// The download of a pack ended.
    pub fn downloaded(&mut self, uuid: u128, result: Result<ResourcePack, String>) -> Vec<Step> {
        let mut steps = Vec::new();
        let stale = match self.running {
            Some(running) if running.uuid == uuid => {
                self.running = None;
                !running.live
            }
            _ => false,
        };
        if !stale {
            self.finish_download(uuid, result, &mut steps);
        }
        self.start_next(&mut steps);
        self.reload_when_downloaded(&mut steps);
        steps
    }

    /// One reload brings in everything that was asked for together: it waits for the last download.
    fn reload_when_downloaded(&mut self, steps: &mut Vec<Step>) {
        let waits = |state| self.entries.iter().any(|entry| entry.state == state);
        if !self.reloading && waits(State::Applying) && !waits(State::Downloading) {
            self.reloading = true;
            steps.push(Step::Reload);
        }
    }

    fn finish_download(
        &mut self,
        uuid: u128,
        result: Result<ResourcePack, String>,
        steps: &mut Vec<Step>,
    ) {
        let Some(i) = self.position(uuid) else {
            return;
        };
        if self.entries[i].state != State::Downloading {
            return;
        }
        let kept: u64 = self
            .entries
            .iter()
            .filter_map(|entry| entry.pack.as_ref())
            .map(ResourcePack::archive_size)
            .sum();
        let result = result.and_then(|pack| {
            if kept.saturating_add(pack.archive_size()) <= self.max_bytes {
                Ok(pack)
            } else {
                Err("too many resource pack bytes".to_owned())
            }
        });
        match result {
            Ok(pack) => {
                self.entries[i].pack = Some(pack);
                self.entries[i].state = State::Applying;
                steps.push(Step::Reply(uuid, DOWNLOADED));
            }
            Err(_) => {
                let offer = self.entries.remove(i).offer;
                self.refuse(&offer, FAILED_DOWNLOAD, steps);
            }
        }
    }

    /// The assets were rebuilt. `ok` is false when the reload failed. After a reload the flow asked
    /// for, the real client reports every pack on the stack as loaded, the ones that already were
    /// too (recorded: `settled_then_second` in `traces/1.21.11-server-play/config_packs.json`).
    pub fn reloaded(&mut self, ok: bool) -> Vec<Step> {
        let mut steps = Vec::new();
        let asked = std::mem::take(&mut self.reloading);
        let loaded: Vec<u128> = self
            .entries
            .iter()
            .filter(|entry| {
                entry.state == State::Applying || (asked && ok && entry.state == State::Active)
            })
            .map(|entry| entry.offer.uuid)
            .collect();
        for id in loaded {
            let Some(i) = self.position(id) else { continue };
            if ok {
                self.entries[i].state = State::Active;
                steps.push(Step::Reply(id, LOADED));
            } else {
                let offer = self.entries.remove(i).offer;
                self.refuse(&offer, FAILED_RELOAD, &mut steps);
            }
        }
        steps
    }

    /// The server removed one pack, or all of them (`None`).
    pub fn pop(&mut self, uuid: Option<u128>) -> Vec<Step> {
        let mut steps = Vec::new();
        let before = self.active().len();
        // A pack that was only offered or still loading is discarded; one that is on the stack
        // leaves it without an answer of its own.
        let (dropped, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|entry| uuid.is_none_or(|id| entry.offer.uuid == id));
        self.entries = kept;
        for entry in dropped {
            self.forget(&entry);
            if entry.state != State::Active {
                steps.push(Step::Reply(entry.offer.uuid, DISCARDED));
            }
        }
        if self.active().len() != before {
            self.reloading = true;
            steps.push(Step::Reload);
        }
        self.reload_when_downloaded(&mut steps);
        steps
    }
}

static ACTIVE: Mutex<Vec<ResourcePack>> = Mutex::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Publishes the packs the server has on the stack now; the game reads them when it builds its
/// assets.
pub fn publish(packs: Vec<ResourcePack>) {
    *ACTIVE.lock().unwrap_or_else(PoisonError::into_inner) = packs;
    GENERATION.fetch_add(1, Ordering::SeqCst);
}

/// The server's packs, bottom to top.
pub fn active() -> Vec<ResourcePack> {
    ACTIVE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Changes every time [`publish`] runs.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn offer(forced: bool, url: &str) -> Offer {
        Offer {
            uuid: 7,
            url: url.into(),
            hash: String::new(),
            forced,
            prompt: None,
        }
    }

    fn pack() -> ResourcePack {
        ResourcePack::from_zip(
            "p".into(),
            include_bytes!("../tests/fixtures/resource-pack.zip").to_vec(),
        )
        .unwrap()
    }

    fn replies(steps: &[Step]) -> Vec<i32> {
        steps
            .iter()
            .filter_map(|step| match step {
                Step::Reply(_, status) => Some(*status),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn accept_download_reload_sends_accepted_downloaded_loaded() {
        let mut flow = Flow::new();
        let steps = flow.push(offer(false, "https://example.com/p.zip"));
        assert!(matches!(steps.as_slice(), [Step::Ask(_)]));
        let steps = flow.answer(7, true);
        assert_eq!(replies(&steps), [ACCEPTED]);
        assert!(matches!(steps[1], Step::Download(_)));
        let steps = flow.downloaded(7, Ok(pack()));
        assert_eq!(replies(&steps), [DOWNLOADED]);
        assert!(steps.contains(&Step::Reload));
        assert_eq!(flow.pending_stack().len(), 1);
        assert!(flow.active().is_empty());
        let steps = flow.reloaded(true);
        assert_eq!(replies(&steps), [LOADED]);
        assert_eq!(flow.active().len(), 1);
        // The answer counts for the rest of the connection: the next push is not asked about.
        let mut again = offer(false, "https://example.com/q.zip");
        again.uuid = 8;
        assert_eq!(replies(&flow.push(again)), [ACCEPTED]);
    }

    #[test]
    fn decline_sends_one_status_and_forced_decline_only_leaves() {
        let mut flow = Flow::new();
        flow.push(offer(false, "https://example.com/p.zip"));
        assert_eq!(replies(&flow.answer(7, false)), [DECLINED]);
        let mut flow = Flow::new();
        flow.push(offer(true, "https://example.com/p.zip"));
        let steps = flow.answer(7, false);
        assert_eq!(steps, [Step::Disconnect(REQUIRED_DISCONNECT.into())]);
    }

    #[test]
    fn bad_download_and_bad_urls_are_answered_like_the_real_client() {
        let mut flow = Flow::new();
        flow.push(offer(false, "https://example.com/p.zip"));
        flow.answer(7, true);
        assert_eq!(
            replies(&flow.downloaded(7, Err("hash".into()))),
            [FAILED_DOWNLOAD]
        );
        let mut flow = Flow::new();
        for url in [
            "not a url",
            "ftp://example.com/p.zip",
            "file:///etc/passwd",
            "",
        ] {
            assert_eq!(
                replies(&flow.push(offer(false, url))),
                [INVALID_URL],
                "{url}"
            );
        }
    }

    #[test]
    fn failed_reload_removes_the_pack_and_pop_clears_the_stack() {
        let mut flow = Flow::new();
        flow.push(offer(false, "https://example.com/p.zip"));
        flow.answer(7, true);
        flow.downloaded(7, Ok(pack()));
        assert_eq!(replies(&flow.reloaded(false)), [FAILED_RELOAD]);
        assert!(flow.pending_stack().is_empty());
        flow.push(offer(false, "https://example.com/p.zip"));
        flow.downloaded(7, Ok(pack()));
        flow.reloaded(true);
        assert_eq!(flow.pop(Some(7)), [Step::Reload]);
        assert!(flow.active().is_empty());
        assert!(flow.pop(None).is_empty());
    }

    fn numbered(uuid: u128) -> Offer {
        Offer {
            uuid,
            ..offer(false, "https://example.com/p.zip")
        }
    }

    fn allowed(mut flow: Flow) -> Flow {
        flow.push(numbered(1000));
        flow.answer(1000, true);
        flow.downloaded(1000, Err("skipped".into()));
        flow
    }

    fn downloads(steps: &[Step]) -> Vec<u128> {
        steps
            .iter()
            .filter_map(|step| match step {
                Step::Download(offer) => Some(offer.uuid),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn downloads_run_one_at_a_time_in_push_order() {
        let mut flow = allowed(Flow::new());
        let first = flow.push(numbered(1));
        assert_eq!(replies(&first), [ACCEPTED]);
        assert_eq!(downloads(&first), [1]);
        for id in [2, 3] {
            let steps = flow.push(numbered(id));
            assert_eq!(replies(&steps), [ACCEPTED]);
            assert!(downloads(&steps).is_empty());
        }
        let steps = flow.downloaded(1, Ok(pack()));
        assert_eq!(replies(&steps), [DOWNLOADED]);
        assert_eq!(downloads(&steps), [2]);
        assert_eq!(downloads(&flow.downloaded(2, Err("x".into()))), [3]);
        assert!(downloads(&flow.downloaded(3, Ok(pack()))).is_empty());
    }

    #[test]
    fn packs_asked_for_together_are_loaded_by_one_reload() {
        let mut flow = allowed(Flow::new());
        flow.push(numbered(1));
        flow.push(numbered(2));
        assert!(!flow.downloaded(1, Ok(pack())).contains(&Step::Reload));
        assert!(flow.downloaded(2, Ok(pack())).contains(&Step::Reload));
        assert_eq!(replies(&flow.reloaded(true)), [LOADED, LOADED]);
        // A reload the player caused answers nothing.
        assert!(flow.reloaded(true).is_empty());
        flow.push(numbered(3));
        flow.push(numbered(4));
        flow.downloaded(3, Ok(pack()));
        assert!(flow.pop(Some(4)).contains(&Step::Reload));
        assert_eq!(replies(&flow.reloaded(true)), [LOADED; 3]);
    }

    #[test]
    fn a_question_left_over_from_configuration_is_dropped() {
        let mut flow = Flow::new();
        flow.push(numbered(1));
        assert!(flow.enter_play().is_empty());
        assert!(matches!(flow.push(numbered(2)).as_slice(), [Step::Ask(_)]));
        assert_eq!(replies(&flow.answer(2, true)), [ACCEPTED]);
    }

    #[test]
    fn a_pack_that_arrives_during_a_reload_shows_in_the_pending_ids() {
        let mut flow = allowed(Flow::new());
        flow.push(numbered(1));
        assert!(flow.downloaded(1, Ok(pack())).contains(&Step::Reload));
        let building = flow.pending_ids();
        flow.push(numbered(2));
        assert!(!flow.downloaded(2, Ok(pack())).contains(&Step::Reload));
        assert_ne!(flow.pending_ids(), building);
        assert_eq!(replies(&flow.reloaded(true)), [LOADED, LOADED]);
        assert!(flow.reloaded(true).is_empty());
    }

    #[test]
    fn a_waiting_pack_that_is_popped_or_replaced_is_never_downloaded() {
        let mut flow = allowed(Flow::new());
        flow.push(numbered(1));
        flow.push(numbered(2));
        flow.push(numbered(3));
        assert_eq!(replies(&flow.pop(Some(2))), [DISCARDED]);
        assert!(!flow.download_abandoned());
        let steps = flow.push(numbered(3));
        assert_eq!(replies(&steps), [DISCARDED, ACCEPTED]);
        assert!(downloads(&steps).is_empty());
        assert_eq!(downloads(&flow.downloaded(1, Ok(pack()))), [3]);
    }

    #[test]
    fn a_running_download_that_is_popped_is_abandoned_and_its_result_dropped() {
        let mut flow = allowed(Flow::new());
        flow.push(numbered(1));
        flow.push(numbered(2));
        assert_eq!(replies(&flow.pop(Some(1))), [DISCARDED]);
        assert!(flow.download_abandoned());
        let steps = flow.downloaded(1, Ok(pack()));
        assert!(replies(&steps).is_empty());
        assert_eq!(downloads(&steps), [2]);
        assert!(!flow.download_abandoned());
        assert!(flow.pending_stack().is_empty());
    }

    #[test]
    fn a_running_download_that_is_replaced_restarts_after_the_old_one_ends() {
        let mut flow = allowed(Flow::new());
        flow.push(numbered(1));
        let steps = flow.push(numbered(1));
        assert_eq!(replies(&steps), [DISCARDED, ACCEPTED]);
        assert!(downloads(&steps).is_empty());
        assert!(flow.download_abandoned());
        let steps = flow.downloaded(1, Err("cancelled".into()));
        assert!(replies(&steps).is_empty());
        assert_eq!(downloads(&steps), [1]);
        assert!(!flow.download_abandoned());
        assert_eq!(replies(&flow.downloaded(1, Ok(pack()))), [DOWNLOADED]);
    }

    #[test]
    fn the_number_of_packs_is_limited() {
        let mut flow = allowed(Flow::with_limits(3, MAX_PACK_BYTES));
        for id in 1..=3 {
            assert_eq!(replies(&flow.push(numbered(id))), [ACCEPTED]);
        }
        assert_eq!(replies(&flow.push(numbered(4))), [FAILED_DOWNLOAD]);
        assert_eq!(replies(&flow.push(numbered(2))), [DISCARDED, ACCEPTED]);
        assert_eq!(replies(&flow.pop(Some(1))), [DISCARDED]);
        assert_eq!(replies(&flow.push(numbered(4))), [ACCEPTED]);
    }

    #[test]
    fn the_total_size_of_kept_packs_is_limited() {
        let size = pack().archive_size();
        assert!(size > 0);
        let mut flow = allowed(Flow::with_limits(MAX_PACKS, size * 2));
        flow.push(numbered(1));
        flow.push(numbered(2));
        flow.push(numbered(3));
        assert_eq!(replies(&flow.downloaded(1, Ok(pack()))), [DOWNLOADED]);
        assert_eq!(replies(&flow.downloaded(2, Ok(pack()))), [DOWNLOADED]);
        assert_eq!(replies(&flow.downloaded(3, Ok(pack()))), [FAILED_DOWNLOAD]);
        assert_eq!(flow.pending_stack().len(), 2);

        let mut flow = allowed(Flow::with_limits(MAX_PACKS, size - 1));
        flow.push(numbered(1));
        assert_eq!(replies(&flow.downloaded(1, Ok(pack()))), [FAILED_DOWNLOAD]);
        assert!(flow.pending_stack().is_empty());
    }

    #[test]
    fn publishing_changes_the_generation() {
        let before = generation();
        publish(vec![pack()]);
        assert_eq!(active().len(), 1);
        assert_ne!(generation(), before);
        publish(Vec::new());
    }
}
