use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use mako_auth::{Auth, AuthError, Endpoints, GameSession, PlayerCertificates};
use mako_protocol::v774::{self, ChatKeys, ConnectOptions, PlayEvent, PlaySession};

use crate::net_types::{Target, parse_uuid, recording_file};

const RETRY_AFTER_FAILURE_MS: i64 = 5 * 60 * 1000;
const MIN_REFRESH_GAP_MS: i64 = 60 * 1000;

type Fetcher = dyn Fn(&GameSession) -> Result<PlayerCertificates, AuthError> + Send + Sync;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn fetch_certificates(session: &GameSession) -> Result<PlayerCertificates, AuthError> {
    Auth::new(Endpoints::default())?.fetch_certificates(&session.access_token)
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

pub struct ChatSigning {
    session: GameSession,
    fetcher: Arc<Fetcher>,
    refresh_after_ms: i64,
    pending: Option<Receiver<Result<PlayerCertificates, AuthError>>>,
}

impl ChatSigning {
    fn new(session: GameSession, fetcher: Arc<Fetcher>, refresh_after_ms: i64) -> Self {
        Self {
            session,
            fetcher,
            refresh_after_ms,
            pending: None,
        }
    }

    pub fn poll(&mut self, now_ms: i64, expired: bool) -> Option<ChatKeys> {
        if let Some(receiver) = &self.pending {
            return match receiver.try_recv() {
                Ok(result) => {
                    self.pending = None;
                    self.finish(result, now_ms)
                }
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.refresh_after_ms = now_ms.saturating_add(RETRY_AFTER_FAILURE_MS);
                    None
                }
            };
        }
        if expired || now_ms >= self.refresh_after_ms {
            self.start(now_ms);
        }
        None
    }

    fn start(&mut self, now_ms: i64) {
        let (sender, receiver) = mpsc::channel();
        let session = self.session.clone();
        let fetcher = Arc::clone(&self.fetcher);
        let spawned = std::thread::Builder::new()
            .name("v774-certificates".into())
            .spawn(move || {
                let _ = sender.send(fetcher(&session));
            });
        match spawned {
            Ok(_) => self.pending = Some(receiver),
            Err(error) => {
                log::warn!("cannot start the chat certificate refresh: {error}");
                self.refresh_after_ms = now_ms.saturating_add(RETRY_AFTER_FAILURE_MS);
            }
        }
    }

    fn finish(
        &mut self,
        result: Result<PlayerCertificates, AuthError>,
        now_ms: i64,
    ) -> Option<ChatKeys> {
        match result {
            Ok(certificates) => {
                self.refresh_after_ms = certificates
                    .refresh_after_ms
                    .max(now_ms.saturating_add(MIN_REFRESH_GAP_MS));
                Some(certificates.to_chat_keys())
            }
            Err(error) => {
                log::warn!("chat signing stays as it is, cannot refresh the certificates: {error}");
                self.refresh_after_ms = now_ms.saturating_add(RETRY_AFTER_FAILURE_MS);
                None
            }
        }
    }
}

pub fn connect_options(target: &Target) -> (ConnectOptions, Option<ChatSigning>) {
    connect_options_with(target, Arc::new(fetch_certificates), now_ms())
}

fn connect_options_with(
    target: &Target,
    fetcher: Arc<Fetcher>,
    now_ms: i64,
) -> (ConnectOptions, Option<ChatSigning>) {
    let mut options = ConnectOptions::default();
    let Some(session) = target
        .session
        .as_ref()
        .filter(|_| !is_loopback(&target.host))
    else {
        return (options, None);
    };
    let refresh_after_ms = match fetcher(session) {
        Ok(certificates) => {
            options.chat_keys = Some(certificates.to_chat_keys());
            certificates.refresh_after_ms
        }
        Err(error) => {
            log::warn!("chat will be sent unsigned, cannot fetch the chat certificates: {error}");
            now_ms.saturating_add(RETRY_AFTER_FAILURE_MS)
        }
    };
    (
        options,
        Some(ChatSigning::new(session.clone(), fetcher, refresh_after_ms)),
    )
}

pub fn apply_refresh(play: &mut PlaySession, signing: Option<&mut ChatSigning>) {
    let Some(signing) = signing else {
        return;
    };
    let now = now_ms();
    if let Some(keys) = signing.poll(now, play.needs_certificate_refresh(now))
        && let Err(error) = play.update_chat_keys(&keys)
    {
        log::warn!("cannot switch to the new chat certificates: {error}");
    }
}

pub fn connect(target: &Target, options: &ConnectOptions) -> Result<PlaySession> {
    let endpoint =
        mako_protocol::resolve::resolve(&target.host, target.explicit_port.then_some(target.port));
    let configured = match &target.session {
        Some(session) => {
            let auth = Auth::new(Endpoints::default())?;
            let join = |server_hash: &str| {
                auth.join_server(session, server_hash)
                    .map_err(|error| error.to_string())
            };
            let uuid = parse_uuid(&session.uuid).context("the session has an invalid UUID")?;
            v774::connect(
                &endpoint.host,
                endpoint.port,
                &session.name,
                uuid,
                Some(&join),
                options,
            )
        }
        None => v774::connect(
            &endpoint.host,
            endpoint.port,
            &target.name,
            0,
            None,
            options,
        ),
    }
    .with_context(|| format!("cannot configure {}:{}", target.host, target.port))?;
    let mut play = configured.play().context("cannot enter the play state")?;
    if target.record_packets {
        start_recording(&mut play, target);
    }
    Ok(play)
}

fn start_recording(play: &mut PlaySession, target: &Target) {
    let Some(path) = recording_file(&target.host, target.port, "-1.21.11") else {
        log::warn!("packet recording could not start: no data folder");
        return;
    };
    match play.record_to(&path) {
        Ok(()) => log::info!("recording 1.21.11 packets to the recordings folder"),
        Err(error) => log::warn!("packet recording could not start: {error}"),
    }
}

pub fn run(target: &Target, seconds: u64) -> Result<()> {
    let (options, mut signing) = connect_options(target);
    let mut play = connect(target, &options)?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut chunks = 0usize;
    let mut result = Ok(());
    while Instant::now() < deadline {
        apply_refresh(&mut play, signing.as_mut());
        match play.next_event(&options) {
            Ok(PlayEvent::Joined(login)) => log::info!(
                "joined 1.21.11: entity {}, view distance {}, game mode {}",
                login.entity_id,
                login.view_distance,
                login.spawn.game_mode
            ),
            Ok(PlayEvent::ChunkBatch(size)) => chunks += usize::try_from(size).unwrap_or(0),
            Ok(PlayEvent::Chat { text, .. }) => log::info!("chat: {text}"),
            Ok(PlayEvent::PlayerChat(chat)) => log::info!("chat: {}", chat.plain_text()),
            Ok(_) => {}
            Err(error) => {
                result = Err(error).context("the 1.21.11 connection ended");
                break;
            }
        }
    }
    log::info!("1.21.11 session finished, {chunks} chunks received");
    play.close();
    result
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use mako_auth::{Secret, SecretBytes};

    use super::*;

    fn certificates(refresh_after_ms: i64, tag: u8) -> PlayerCertificates {
        PlayerCertificates {
            private_key_der: SecretBytes::new(vec![tag; 8]),
            public_key_der: vec![tag; 4],
            signature_v1: vec![1],
            signature_v2: vec![tag, 2],
            expires_at_ms: refresh_after_ms + 10_000,
            refresh_after_ms,
        }
    }

    fn target(host: &str, with_session: bool) -> Target {
        let target = Target::parse(host, "guest").unwrap();
        target.with_session(with_session.then(|| GameSession {
            name: "Steve".into(),
            uuid: "00000000-0000-0000-0000-000000000001".into(),
            access_token: Secret::new("fake-token".into()),
        }))
    }

    fn counting(
        calls: &Arc<AtomicUsize>,
        reply: impl Fn(usize) -> Result<PlayerCertificates, AuthError> + Send + Sync + 'static,
    ) -> Arc<Fetcher> {
        let calls = Arc::clone(calls);
        Arc::new(move |_| reply(calls.fetch_add(1, Ordering::SeqCst)))
    }

    fn wait_for(signing: &mut ChatSigning, now: i64) -> Option<ChatKeys> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(keys) = signing.poll(now, false) {
                return Some(keys);
            }
            signing.pending.as_ref()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn loopback_hosts_are_recognised() {
        for host in [
            "localhost",
            "LOCALHOST",
            "127.0.0.1",
            "127.9.9.9",
            "::1",
            "[::1]",
        ] {
            assert!(is_loopback(host), "{host}");
        }
        for host in ["mc.example.com", "192.168.1.5", "8.8.8.8"] {
            assert!(!is_loopback(host), "{host}");
        }
    }

    #[test]
    fn a_session_gets_keys_from_the_fetched_certificates() {
        let calls = Arc::new(AtomicUsize::new(0));
        let fetcher = counting(&calls, |_| Ok(certificates(5_000, 7)));
        let (options, signing) = connect_options_with(&target("mc.example.com", true), fetcher, 0);
        let keys = options.chat_keys.expect("keys");
        assert_eq!(keys.public_key_der, vec![7; 4]);
        assert_eq!(keys.key_signature, vec![7, 2]);
        assert_eq!(keys.expires_at_ms, 15_000);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(signing.expect("refresh").refresh_after_ms, 5_000);
    }

    #[test]
    fn a_failed_fetch_falls_back_to_unsigned_chat_and_retries_later() {
        let calls = Arc::new(AtomicUsize::new(0));
        let fetcher = counting(&calls, |_| Err(AuthError::Offline));
        let (options, signing) =
            connect_options_with(&target("mc.example.com", true), fetcher, 1_000);
        assert!(options.chat_keys.is_none());
        assert_eq!(
            signing.expect("refresh").refresh_after_ms,
            1_000 + RETRY_AFTER_FAILURE_MS
        );
    }

    #[test]
    fn offline_and_loopback_targets_never_fetch() {
        let calls = Arc::new(AtomicUsize::new(0));
        for target in [
            target("mc.example.com", false),
            target("127.0.0.1:25565", true),
            target("localhost", true),
        ] {
            let fetcher = counting(&calls, |_| Ok(certificates(5_000, 7)));
            let (options, signing) = connect_options_with(&target, fetcher, 0);
            assert!(options.chat_keys.is_none());
            assert!(signing.is_none());
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn nothing_is_fetched_before_the_refresh_time() {
        let calls = Arc::new(AtomicUsize::new(0));
        let fetcher = counting(&calls, |_| Ok(certificates(9_000, 3)));
        let (_, signing) = connect_options_with(&target("mc.example.com", true), fetcher, 0);
        let mut signing = signing.unwrap();
        assert!(signing.poll(4_999, false).is_none());
        assert!(signing.pending.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_due_refresh_runs_once_and_delivers_new_keys() {
        let calls = Arc::new(AtomicUsize::new(0));
        let fetcher = counting(&calls, |call| {
            Ok(certificates(
                if call == 0 { 100 } else { 900_000 },
                call as u8,
            ))
        });
        let (_, signing) = connect_options_with(&target("mc.example.com", true), fetcher, 0);
        let mut signing = signing.unwrap();
        assert!(signing.poll(200, false).is_none());
        assert!(signing.pending.is_some());
        let keys = wait_for(&mut signing, 200).expect("new keys");
        assert_eq!(keys.public_key_der, vec![1; 4]);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(signing.refresh_after_ms, 900_000);
        assert!(signing.poll(300, false).is_none());
        assert!(signing.pending.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn expired_keys_refresh_before_the_refresh_time() {
        let calls = Arc::new(AtomicUsize::new(0));
        let fetcher = counting(&calls, |_| Ok(certificates(900_000, 4)));
        let (_, signing) = connect_options_with(&target("mc.example.com", true), fetcher, 0);
        let mut signing = signing.unwrap();
        assert!(signing.poll(10, true).is_none());
        assert!(signing.pending.is_some());
        assert!(wait_for(&mut signing, 10).is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failed_refresh_keeps_the_old_state_and_backs_off() {
        let calls = Arc::new(AtomicUsize::new(0));
        let fetcher = counting(&calls, |call| {
            if call == 0 {
                Ok(certificates(100, 1))
            } else {
                Err(AuthError::Offline)
            }
        });
        let (_, signing) = connect_options_with(&target("mc.example.com", true), fetcher, 0);
        let mut signing = signing.unwrap();
        assert!(signing.poll(200, false).is_none());
        assert!(wait_for(&mut signing, 200).is_none());
        assert!(signing.pending.is_none());
        assert_eq!(signing.refresh_after_ms, 200 + RETRY_AFTER_FAILURE_MS);
        assert!(signing.poll(201, false).is_none());
        assert!(signing.pending.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
