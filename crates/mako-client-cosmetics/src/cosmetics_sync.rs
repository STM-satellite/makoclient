use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use mako_auth::{
    Auth, AuthError, Daily, Endpoints, GameSession, MAX_LOOKUP, MAX_PLAY_REPORT, PlayerCosmetics,
    Purchase, Redeem, Secret,
};

use crate::coins::{self, Buy};
use crate::cosmetics::{CapeChoice, Claim, Owned, item_label, unlocked_in, valid_item};

const FRESH_FOR: Duration = Duration::from_secs(5 * 60);
const MAKO_FRESH_FOR: Duration = Duration::from_secs(30);
const RETRY_AFTER: Duration = Duration::from_secs(60);
const SCAN_EVERY: Duration = Duration::from_secs(2);
const TOKEN_REUSE: Duration = Duration::from_secs(50 * 60);
const MAX_BATCHES_PER_SCAN: usize = 2;
const MAX_KNOWN: usize = 4096;
const NO_SESSION: &str = "Sign in with your Minecraft account to claim a code.";
const NO_SERVER: &str = "The Mako server did not answer. Try again later.";
const OWNED_EVERY: Duration = Duration::from_secs(5 * 60);
const DAILY_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const PLAY_REPORT_EVERY: Duration = Duration::from_secs(10 * 60);
const PLAY_STEP_MAX: Duration = Duration::from_secs(2);
const FLUSH_WAIT: Duration = Duration::from_secs(3);
const NO_BUY: &str = "The Mako server cannot be reached. You were not charged.";
const UNSURE_BUY: &str = "No answer from the Mako server. Check your coins before you try again.";
const NO_BUY_SESSION: &str = "Sign in with your Minecraft account to use the Store.";

use crate::owner_badge::next_badge_generation;

enum Job {
    Equip(CapeChoice, Option<Arc<str>>),
    Lookup(Vec<u128>),
    Refresh,
    Redeem(String),
    Daily,
    Playtime(u32),
    Buy(String),
    Flush,
}

enum Answer {
    Capes(Found),
    Owned(Owned),
    Claim(Claim),
    Bought,
    Flushed,
    EquipFailed,
}

impl From<Found> for Answer {
    fn from(found: Found) -> Self {
        Self::Capes(found)
    }
}

struct Found {
    asked: Vec<u128>,
    players: Option<Vec<(u128, Option<CapeChoice>)>>,
}

struct Entry {
    mako: bool,
    cape: Option<CapeChoice>,
    until: Instant,
}

pub struct CosmeticsSync {
    jobs: Option<Sender<Job>>,
    found: Option<Receiver<Answer>>,
    known: HashMap<u128, Entry>,
    pending: HashSet<u128>,
    sent: Option<CapeChoice>,
    sent_hat: Option<Option<Arc<str>>>,
    equip_retry: Option<Instant>,
    next_scan: Option<Instant>,
    next_refresh: Option<Instant>,
    owned: Option<Owned>,
    badge_generation: u64,
    next_daily: Option<Instant>,
    play_last: Option<Instant>,
    played: Duration,
}

impl CosmeticsSync {
    pub fn disabled() -> Self {
        Self {
            jobs: None,
            found: None,
            known: HashMap::new(),
            pending: HashSet::new(),
            sent: None,
            sent_hat: None,
            equip_retry: None,
            next_scan: None,
            next_refresh: None,
            owned: None,
            badge_generation: next_badge_generation(),
            next_daily: None,
            play_last: None,
            played: Duration::ZERO,
        }
    }

    pub fn play(&mut self, now: Instant, playing: bool) {
        let Some(jobs) = self.jobs.clone() else {
            return;
        };
        let last = self.play_last.replace(now).unwrap_or(now);
        if !playing {
            return;
        }
        self.played += now.saturating_duration_since(last).min(PLAY_STEP_MAX);
        if self.played >= PLAY_REPORT_EVERY {
            let minutes = self.take_minutes();
            if minutes > 0 {
                let _ = jobs.send(Job::Playtime(minutes));
            }
        }
    }

    fn take_minutes(&mut self) -> u32 {
        let minutes = (self.played.as_secs() / 60).min(u64::from(MAX_PLAY_REPORT)) as u32;
        self.played = self
            .played
            .saturating_sub(Duration::from_secs(u64::from(minutes) * 60));
        if self.played >= PLAY_REPORT_EVERY {
            self.played = Duration::ZERO;
        }
        minutes
    }

    pub fn finish(&mut self) {
        let Some(jobs) = self.jobs.take() else { return };
        let minutes = self.take_minutes();
        if minutes > 0 {
            let _ = jobs.send(Job::Playtime(minutes));
        }
        if jobs.send(Job::Flush).is_err() {
            return;
        }
        let Some(found) = &self.found else { return };
        let deadline = Instant::now() + FLUSH_WAIT;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match found.recv_timeout(left) {
                Ok(Answer::Flushed) | Err(_) => return,
                Ok(_) => {}
            }
        }
    }

    pub fn badge_generation(&self) -> u64 {
        self.badge_generation.max(crate::owner_badge::generation())
    }

    fn bump_badges(&mut self) {
        self.badge_generation = next_badge_generation();
    }

    pub fn mako_players(&self, own_uuid: Option<u128>) -> impl Iterator<Item = u128> + '_ {
        self.known
            .iter()
            .filter(|(_, entry)| entry.mako)
            .map(|(&uuid, _)| uuid)
            .chain(own_uuid)
    }

    pub fn start(endpoints: Endpoints, session: Option<GameSession>) -> Self {
        coins::reset();
        let Some(session) = session else {
            return Self::disabled();
        };
        let (jobs, inbox) = mpsc::channel();
        let (outbox, found) = mpsc::channel();
        let spawned = thread::Builder::new()
            .name("mako-cosmetics".into())
            .spawn(move || worker(endpoints, session, inbox, outbox));
        match spawned {
            Ok(_) => Self {
                jobs: Some(jobs),
                found: Some(found),
                ..Self::disabled()
            },
            Err(error) => {
                log::warn!("cannot start the cosmetics thread: {error}");
                Self::disabled()
            }
        }
    }

    pub fn cape(&self, uuid: u128) -> Option<CapeChoice> {
        self.known.get(&uuid).and_then(|entry| entry.cape)
    }

    pub fn tick(
        &mut self,
        now: Instant,
        choice: CapeChoice,
        own_uuid: Option<u128>,
        players: impl Iterator<Item = u128>,
    ) {
        let Some(jobs) = self.jobs.clone() else {
            if crate::cosmetics::take_claim().is_some() {
                crate::cosmetics::set_claim(Claim::Failed(NO_SESSION));
            }
            if coins::take_buy().is_some() {
                coins::set_buy(Buy::Failed(NO_BUY_SESSION));
            }
            return;
        };
        self.receive(now);
        if let Some(code) = crate::cosmetics::take_claim()
            && jobs.send(Job::Redeem(code)).is_err()
        {
            crate::cosmetics::set_claim(Claim::Failed(NO_SERVER));
        }
        if let Some(item) = coins::take_buy()
            && jobs.send(Job::Buy(item)).is_err()
        {
            coins::set_buy(Buy::Failed(NO_BUY));
        }
        if self.next_daily.is_none_or(|at| now >= at) && jobs.send(Job::Daily).is_ok() {
            self.next_daily = Some(now + DAILY_EVERY);
        }
        if self.next_refresh.is_none_or(|at| now >= at) && jobs.send(Job::Refresh).is_ok() {
            self.next_refresh = Some(now + OWNED_EVERY);
        }
        if let Some(owned) = &self.owned {
            let own = if unlocked_in(choice, Some(owned)) {
                choice
            } else {
                CapeChoice::NONE
            };
            let hat = crate::model_cosmetics::effective_hat();
            let changed = self.sent != Some(own) || self.sent_hat.as_ref() != Some(&hat);
            let due = self.equip_retry.is_none_or(|at| now >= at);
            if changed && due && jobs.send(Job::Equip(own, hat.clone())).is_ok() {
                self.sent = Some(own);
                self.sent_hat = Some(hat);
            }
        }
        if self.next_scan.is_some_and(|at| now < at) {
            return;
        }
        self.next_scan = Some(now + SCAN_EVERY);
        let wanted = self.stale(now, own_uuid, players);
        for batch in wanted.chunks(MAX_LOOKUP) {
            if jobs.send(Job::Lookup(batch.to_vec())).is_err() {
                return;
            }
            self.pending.extend(batch);
        }
        self.trim(now);
    }

    fn stale(
        &self,
        now: Instant,
        own_uuid: Option<u128>,
        players: impl Iterator<Item = u128>,
    ) -> Vec<u128> {
        let mut wanted = Vec::new();
        let mut seen = HashSet::new();
        for uuid in players {
            if wanted.len() >= MAX_LOOKUP * MAX_BATCHES_PER_SCAN {
                break;
            }
            let fresh = self.known.get(&uuid).is_some_and(|entry| now < entry.until);
            if Some(uuid) != own_uuid
                && uuid != 0
                && !fresh
                && !self.pending.contains(&uuid)
                && seen.insert(uuid)
            {
                wanted.push(uuid);
            }
        }
        wanted
    }

    fn receive(&mut self, now: Instant) {
        let Some(found) = self.found.take() else {
            return;
        };
        loop {
            match found.try_recv() {
                Ok(Answer::Capes(found)) => self.apply(found, now),
                Ok(Answer::Owned(owned)) => {
                    crate::cosmetics::set_owned(owned.clone());
                    if self.owned.is_none() {
                        self.bump_badges();
                    }
                    self.owned = Some(owned);
                }
                Ok(Answer::Bought) => self.next_refresh = Some(now),
                Ok(Answer::Flushed) => {}
                Ok(Answer::EquipFailed) => {
                    self.sent = None;
                    self.sent_hat = None;
                    self.equip_retry = Some(now + RETRY_AFTER);
                }
                Ok(Answer::Claim(claim)) => {
                    if matches!(claim, Claim::Done(_)) {
                        self.next_refresh = Some(now);
                    }
                    crate::cosmetics::set_claim(claim);
                }
                Err(TryRecvError::Empty) => {
                    self.found = Some(found);
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.jobs = None;
                    if crate::cosmetics::claim() == Claim::Sending {
                        crate::cosmetics::set_claim(Claim::Failed(NO_SERVER));
                    }
                    return;
                }
            }
        }
    }

    fn apply(&mut self, answer: Found, now: Instant) {
        for uuid in &answer.asked {
            self.pending.remove(uuid);
        }
        match answer.players {
            Some(players) => {
                let players: HashMap<u128, Option<CapeChoice>> = players.into_iter().collect();
                for uuid in answer.asked {
                    let found = players.get(&uuid).copied();
                    let mako = found.is_some();
                    let entry = Entry {
                        mako,
                        cape: found.flatten(),
                        until: now + if mako { MAKO_FRESH_FOR } else { FRESH_FOR },
                    };
                    let was = self.known.insert(uuid, entry).is_some_and(|old| old.mako);
                    if was != mako {
                        self.bump_badges();
                    }
                }
            }
            None => {
                for uuid in answer.asked {
                    let entry = self.known.entry(uuid).or_insert(Entry {
                        mako: false,
                        cape: None,
                        until: now,
                    });
                    entry.until = now + RETRY_AFTER;
                }
            }
        }
    }

    fn trim(&mut self, now: Instant) {
        if self.known.len() <= MAX_KNOWN {
            return;
        }
        self.bump_badges();
        self.known.retain(|_, entry| now < entry.until);
        if self.known.len() > MAX_KNOWN {
            self.known.clear();
        }
    }
}

fn worker(
    endpoints: Endpoints,
    session: GameSession,
    inbox: Receiver<Job>,
    outbox: Sender<Answer>,
) {
    let auth = match Auth::new(endpoints) {
        Ok(auth) => auth,
        Err(error) => {
            log::warn!("cosmetics are off: {error}");
            return;
        }
    };
    let mut token: Option<(Secret, Instant)> = None;
    while let Ok(job) = inbox.recv() {
        match job {
            Job::Equip(cape, hat) => {
                if let Err(error) = signed_in(&auth, &session, &mut token, |secret| {
                    auth.backend_equip(secret, cape.item().as_deref(), hat.as_deref())
                }) {
                    log::info!("cannot save the equipped cosmetics: {error}");
                    if outbox.send(Answer::EquipFailed).is_err() {
                        return;
                    }
                }
            }
            Job::Refresh => {
                match signed_in(&auth, &session, &mut token, |secret| {
                    auth.backend_me(secret)
                }) {
                    Ok(me) => {
                        let items = me.entitlements.iter().chain(&me.cosmetics);
                        let everything = me.owner.then_some(crate::cosmetics::EVERYTHING);
                        let owned = Owned::from_items(items.map(String::as_str).chain(everything));
                        if let Ok(uuid) = u128::from_str_radix(&me.uuid, 16) {
                            crate::owner_badge::remember(&[uuid], &[(uuid, me.owner)]);
                        }
                        coins::set_balance(me.coins);
                        if outbox.send(Answer::Owned(owned)).is_err() {
                            return;
                        }
                    }
                    Err(error) => log::info!("cannot read owned cosmetics: {error}"),
                }
            }
            Job::Redeem(code) => {
                let answer = signed_in(&auth, &session, &mut token, |secret| {
                    auth.backend_redeem(secret, &code)
                });
                if let Ok(Redeem::GrantedCoins {
                    coins: earned,
                    balance,
                    ..
                }) = &answer
                {
                    coins::set_balance(*balance);
                    coins::push_toast(coins::code_toast(*earned));
                }
                if outbox.send(Answer::Claim(claim_text(answer))).is_err() {
                    return;
                }
            }
            Job::Daily => {
                match signed_in(&auth, &session, &mut token, |secret| {
                    auth.backend_daily(secret)
                }) {
                    Ok(Daily::Claimed {
                        coins: earned,
                        streak,
                        balance,
                    }) => {
                        coins::set_balance(balance);
                        coins::push_toast(coins::daily_toast(earned, streak));
                    }
                    Ok(Daily::Already { balance, .. }) => coins::set_balance(balance),
                    Err(error) => log::info!("cannot claim the daily reward: {error}"),
                }
                refresh_status(&auth, &session, &mut token);
            }
            Job::Playtime(minutes) => {
                match signed_in(&auth, &session, &mut token, |secret| {
                    auth.backend_playtime(secret, minutes)
                }) {
                    Ok(played) => {
                        coins::set_balance(played.balance);
                        if played.coins > 0 {
                            coins::push_toast(coins::play_toast(played.coins));
                        }
                    }
                    Err(error) => log::info!("cannot report play time: {error}"),
                }
            }
            Job::Buy(item) => {
                let answer = signed_in(&auth, &session, &mut token, |secret| {
                    auth.backend_buy(secret, &item)
                });
                // A lost answer can still be a purchase, so the coins and the owned items are read again then too.
                let changed = !matches!(
                    answer,
                    Ok(Purchase::NotEnough { .. } | Purchase::NotForSale)
                        | Err(AuthError::RateLimited | AuthError::InvalidSession)
                );
                coins::set_buy(buy_result(answer, item));
                if changed {
                    refresh_status(&auth, &session, &mut token);
                    if outbox.send(Answer::Bought).is_err() {
                        return;
                    }
                }
            }
            Job::Flush => {
                if outbox.send(Answer::Flushed).is_err() {
                    return;
                }
            }
            Job::Lookup(asked) => {
                let players = lookup(&auth, &asked);
                if outbox.send(Found { asked, players }.into()).is_err() {
                    return;
                }
            }
        }
    }
}

fn refresh_status(auth: &Auth, session: &GameSession, token: &mut Option<(Secret, Instant)>) {
    match signed_in(auth, session, token, |secret| auth.backend_coins(secret)) {
        Ok(status) => coins::set_status(status),
        Err(error) => log::info!("cannot read the coin status: {error}"),
    }
}

fn buy_result(answer: Result<Purchase, AuthError>, item: String) -> Buy {
    match answer {
        Ok(Purchase::Bought { balance }) => Buy::Done { item, balance },
        Ok(Purchase::NotEnough { price, balance }) => Buy::NotEnough { price, balance },
        Ok(Purchase::Owned) => Buy::Owned,
        Ok(Purchase::NotForSale) => Buy::NotForSale,
        Err(AuthError::RateLimited) => Buy::Failed("Too many tries. Wait a minute."),
        Err(AuthError::InvalidSession) => Buy::Failed("Restart the game and try again."),
        Err(_) => Buy::Failed(UNSURE_BUY),
    }
}

fn claim_text(answer: Result<Redeem, AuthError>) -> Claim {
    match answer {
        Ok(Redeem::Granted(items)) => {
            let names: Vec<Arc<str>> = items.iter().filter_map(|item| item_label(item)).collect();
            if names.is_empty() {
                Claim::Done("Code claimed.".into())
            } else {
                Claim::Done(format!("Claimed: {}.", names.join(", ")))
            }
        }
        Ok(Redeem::GrantedCoins { items, coins, .. }) => {
            let names: Vec<Arc<str>> = items.iter().filter_map(|item| item_label(item)).collect();
            if names.is_empty() {
                Claim::Done(format!("Claimed {coins} coins."))
            } else {
                Claim::Done(format!("Claimed {coins} coins and {}.", names.join(", ")))
            }
        }
        Ok(Redeem::Invalid) => Claim::Failed("This code is not valid."),
        Ok(Redeem::Used) => Claim::Failed("You already used this code."),
        Ok(Redeem::Owned) => Claim::Failed("You already own everything this code gives."),
        Err(AuthError::RateLimited) => Claim::Failed("Too many tries. Wait a minute."),
        Err(AuthError::InvalidSession) => Claim::Failed("Restart the game and try again."),
        Err(_) => Claim::Failed(NO_SERVER),
    }
}

fn signed_in<T>(
    auth: &Auth,
    session: &GameSession,
    token: &mut Option<(Secret, Instant)>,
    call: impl Fn(&Secret) -> Result<T, AuthError>,
) -> Result<T, AuthError> {
    for attempt in 0..2 {
        if token
            .as_ref()
            .is_none_or(|(_, at)| at.elapsed() >= TOKEN_REUSE)
        {
            *token = Some((auth.backend_login(session)?, Instant::now()));
        }
        let Some((secret, _)) = token.as_ref() else {
            break;
        };
        match call(secret) {
            Err(AuthError::InvalidSession) if attempt == 0 => *token = None,
            result => return result,
        }
    }
    Err(AuthError::InvalidSession)
}

fn lookup(auth: &Auth, asked: &[u128]) -> Option<Vec<(u128, Option<CapeChoice>)>> {
    let uuids: Vec<String> = asked.iter().map(|uuid| format!("{uuid:032x}")).collect();
    match auth.backend_lookup(&uuids) {
        Ok(players) => {
            let owners: Vec<(u128, bool)> = players
                .iter()
                .filter_map(|p| Some((u128::from_str_radix(&p.uuid, 16).ok()?, p.owner)))
                .collect();
            crate::owner_badge::remember(asked, &owners);
            crate::model_cosmetics::remember(asked, players.iter().filter_map(remote_hat));
            Some(players.iter().filter_map(remote_player).collect())
        }
        Err(error) => {
            log::debug!("cosmetics lookup failed: {error}");
            None
        }
    }
}

fn remote_player(player: &PlayerCosmetics) -> Option<(u128, Option<CapeChoice>)> {
    let uuid = u128::from_str_radix(&player.uuid, 16).ok()?;
    let cape = player.cape.as_deref().and_then(CapeChoice::intern);
    Some((uuid, cape))
}

fn remote_hat(player: &PlayerCosmetics) -> Option<(u128, Arc<str>)> {
    let uuid = u128::from_str_radix(&player.uuid, 16).ok()?;
    let hat = player.hat.as_deref().filter(|hat| valid_item(hat))?;
    Some((uuid, hat.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sync() -> (CosmeticsSync, Receiver<Job>, Sender<Answer>) {
        let (jobs, inbox) = mpsc::channel();
        let (outbox, found) = mpsc::channel();
        let sync = CosmeticsSync {
            jobs: Some(jobs),
            found: Some(found),
            owned: Some(Owned::from_items(["mako_beta"])),
            next_daily: Some(Instant::now() + Duration::from_secs(24 * 60 * 60)),
            ..CosmeticsSync::disabled()
        };
        (sync, inbox, outbox)
    }

    fn lookups(inbox: &Receiver<Job>) -> Vec<Vec<u128>> {
        inbox
            .try_iter()
            .filter_map(|job| match job {
                Job::Lookup(uuids) => Some(uuids),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn without_a_session_nothing_is_sent() {
        let mut sync = CosmeticsSync::start(Endpoints::default(), None);
        sync.tick(
            Instant::now(),
            CapeChoice::MAKO_BETA,
            None,
            [1, 2].into_iter(),
        );
        assert!(sync.jobs.is_none());
        assert_eq!(sync.cape(1), None);
    }

    #[test]
    fn equip_waits_for_the_owned_list_and_refresh_repeats() {
        let (mut sync, inbox, _outbox) = sync();
        sync.owned = None;
        let now = Instant::now();
        sync.tick(now, CapeChoice::MAKO_BETA, None, std::iter::empty());
        sync.tick(now, CapeChoice::MAKO_BETA, None, std::iter::empty());
        let jobs: Vec<Job> = inbox.try_iter().collect();
        assert_eq!(jobs.len(), 1);
        assert!(matches!(jobs.first(), Some(Job::Refresh)));
        sync.tick(
            now + OWNED_EVERY,
            CapeChoice::MAKO_BETA,
            None,
            std::iter::empty(),
        );
        assert!(matches!(inbox.try_iter().next(), Some(Job::Refresh)));
    }

    #[test]
    fn first_equip_uses_the_owned_list_that_just_arrived() {
        let (mut sync, inbox, outbox) = sync();
        sync.owned = None;
        let now = Instant::now();
        sync.tick(now, CapeChoice::MAKO_BETA, None, std::iter::empty());
        outbox
            .send(Answer::Owned(Owned::from_items([crate::cosmetics::BETA])))
            .unwrap();
        sync.tick(now, CapeChoice::MAKO_BETA, None, std::iter::empty());
        let equips: Vec<CapeChoice> = inbox
            .try_iter()
            .filter_map(|job| match job {
                Job::Equip(cape, _) => Some(cape),
                _ => None,
            })
            .collect();
        assert_eq!(equips, [CapeChoice::NONE]);
    }

    #[test]
    fn equip_is_sent_once_per_change() {
        let (mut sync, inbox, _outbox) = sync();
        let now = Instant::now();
        sync.tick(now, CapeChoice::MAKO_BETA, None, std::iter::empty());
        sync.tick(now, CapeChoice::MAKO_BETA, None, std::iter::empty());
        sync.tick(now, CapeChoice::NONE, None, std::iter::empty());
        let equips: Vec<CapeChoice> = inbox
            .try_iter()
            .filter_map(|job| match job {
                Job::Equip(cape, _) => Some(cape),
                _ => None,
            })
            .collect();
        assert_eq!(equips, [CapeChoice::MAKO_BETA, CapeChoice::NONE]);
    }

    fn equips(inbox: &Receiver<Job>) -> Vec<CapeChoice> {
        inbox
            .try_iter()
            .filter_map(|job| match job {
                Job::Equip(cape, _) => Some(cape),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_failed_equip_is_sent_again_after_a_pause() {
        let (mut sync, inbox, outbox) = sync();
        let now = Instant::now();
        sync.tick(now, CapeChoice::MAKO_BETA, None, std::iter::empty());
        assert_eq!(equips(&inbox), [CapeChoice::MAKO_BETA]);
        outbox.send(Answer::EquipFailed).unwrap();
        sync.tick(now, CapeChoice::MAKO_BETA, None, std::iter::empty());
        assert!(equips(&inbox).is_empty());
        let later = now + RETRY_AFTER;
        sync.tick(later, CapeChoice::MAKO_BETA, None, std::iter::empty());
        assert_eq!(equips(&inbox), [CapeChoice::MAKO_BETA]);
        sync.tick(later, CapeChoice::MAKO_BETA, None, std::iter::empty());
        assert!(equips(&inbox).is_empty());
    }

    #[test]
    fn mako_players_are_looked_up_again_sooner_than_others() {
        let (mut sync, inbox, outbox) = sync();
        let now = Instant::now();
        sync.tick(now, CapeChoice::NONE, None, [1, 2].into_iter());
        assert_eq!(lookups(&inbox), [vec![1, 2]]);
        outbox
            .send(Answer::Capes(Found {
                asked: vec![1, 2],
                players: Some(vec![(1, Some(CapeChoice::MAKO_BETA))]),
            }))
            .unwrap();
        sync.tick(now + SCAN_EVERY, CapeChoice::NONE, None, [1, 2].into_iter());
        assert!(lookups(&inbox).is_empty());
        let soon = now + SCAN_EVERY + MAKO_FRESH_FOR;
        sync.tick(soon, CapeChoice::NONE, None, [1, 2].into_iter());
        assert_eq!(lookups(&inbox), [vec![1]]);
    }

    #[test]
    fn lookups_skip_self_pending_and_fresh_players() {
        let (mut sync, inbox, outbox) = sync();
        let now = Instant::now();
        sync.tick(now, CapeChoice::NONE, Some(7), [7, 1, 2, 2, 0].into_iter());
        assert_eq!(lookups(&inbox), [vec![1, 2]]);

        sync.tick(
            now + SCAN_EVERY,
            CapeChoice::NONE,
            Some(7),
            [1, 2].into_iter(),
        );
        assert!(lookups(&inbox).is_empty());

        outbox
            .send(Answer::Capes(Found {
                asked: vec![1, 2],
                players: Some(vec![(1, Some(CapeChoice::MAKO_BETA))]),
            }))
            .unwrap();
        let later = now + SCAN_EVERY * 2;
        sync.tick(later, CapeChoice::NONE, Some(7), [1, 2, 3].into_iter());
        assert_eq!(sync.cape(1), Some(CapeChoice::MAKO_BETA));
        assert_eq!(sync.cape(2), None);
        assert_eq!(lookups(&inbox), [vec![3]]);

        sync.tick(
            later + FRESH_FOR,
            CapeChoice::NONE,
            Some(7),
            [1].into_iter(),
        );
        assert_eq!(lookups(&inbox), [vec![1]]);
        assert_eq!(sync.cape(1), Some(CapeChoice::MAKO_BETA));
    }

    #[test]
    fn scans_are_spaced_and_batched() {
        let (mut sync, inbox, _outbox) = sync();
        let now = Instant::now();
        let players = 1..=(MAX_LOOKUP as u128 * 3);
        sync.tick(now, CapeChoice::NONE, None, players.clone());
        let sent = lookups(&inbox);
        assert_eq!(sent.len(), MAX_BATCHES_PER_SCAN);
        assert!(sent.iter().all(|batch| batch.len() == MAX_LOOKUP));
        sync.tick(now, CapeChoice::NONE, None, players.clone());
        assert!(lookups(&inbox).is_empty());
        sync.tick(now + SCAN_EVERY, CapeChoice::NONE, None, players);
        assert_eq!(lookups(&inbox).concat().len(), MAX_LOOKUP);
    }

    #[test]
    fn a_failed_lookup_keeps_the_old_cape_and_retries_later() {
        let (mut sync, inbox, outbox) = sync();
        let now = Instant::now();
        sync.tick(now, CapeChoice::NONE, None, [1].into_iter());
        outbox
            .send(Answer::Capes(Found {
                asked: vec![1],
                players: Some(vec![(1, Some(CapeChoice::MAKO_BETA))]),
            }))
            .unwrap();
        let stale = now + FRESH_FOR + SCAN_EVERY;
        sync.tick(stale, CapeChoice::NONE, None, [1].into_iter());
        lookups(&inbox);
        outbox
            .send(Answer::Capes(Found {
                asked: vec![1],
                players: None,
            }))
            .unwrap();
        let after = stale + SCAN_EVERY;
        sync.tick(after, CapeChoice::NONE, None, [1].into_iter());
        assert_eq!(sync.cape(1), Some(CapeChoice::MAKO_BETA));
        assert!(lookups(&inbox).is_empty());
        sync.tick(after + RETRY_AFTER, CapeChoice::NONE, None, [1].into_iter());
        assert_eq!(lookups(&inbox), [vec![1]]);
    }

    #[test]
    fn claim_answers_are_clear() {
        assert_eq!(
            claim_text(Ok(Redeem::Granted(vec![
                "beta".into(),
                "mako_beta".into(),
                "future".into()
            ]))),
            Claim::Done("Claimed: Beta access, Mako Beta.".into())
        );
        assert_eq!(
            claim_text(Ok(Redeem::Granted(vec!["future".into()]))),
            Claim::Done("Code claimed.".into())
        );
        for answer in [
            Ok(Redeem::Invalid),
            Ok(Redeem::Used),
            Ok(Redeem::Owned),
            Err(AuthError::RateLimited),
            Err(AuthError::InvalidSession),
            Err(AuthError::Offline),
        ] {
            assert!(matches!(claim_text(answer), Claim::Failed(_)));
        }
    }

    #[test]
    fn remote_players_need_a_hex_uuid_and_capes_a_valid_item() {
        let player = |uuid: &str, cape: Option<&str>| PlayerCosmetics {
            uuid: uuid.into(),
            cape: cape.map(Into::into),
            hat: None,
            owner: false,
        };
        let uuid = "069a79f444e94726a5befca90e38aaf5";
        let id = 0x069a79f444e94726a5befca90e38aaf5;
        assert_eq!(
            remote_player(&player(uuid, Some("mako_beta"))),
            Some((id, Some(CapeChoice::MAKO_BETA)))
        );
        let (_, later) = remote_player(&player(uuid, Some("future_cape"))).unwrap();
        let later = later.unwrap();
        assert_eq!(later.item().as_deref(), Some("future_cape"));
        assert!(!later.known());
        assert_eq!(
            remote_player(&player(uuid, Some("Bad Cape"))),
            Some((id, None))
        );
        assert_eq!(remote_player(&player(uuid, None)), Some((id, None)));
        assert_eq!(remote_player(&player("zz", Some("mako_beta"))), None);
    }

    #[test]
    fn remote_hats_need_a_hex_uuid_and_a_valid_item() {
        let player = |uuid: &str, hat: Option<&str>| PlayerCosmetics {
            uuid: uuid.into(),
            cape: None,
            hat: hat.map(Into::into),
            owner: false,
        };
        let uuid = "069a79f444e94726a5befca90e38aaf5";
        let id = 0x069a79f444e94726a5befca90e38aaf5;
        let (found, hat) = remote_hat(&player(uuid, Some("mako_crown"))).unwrap();
        assert_eq!((found, &*hat), (id, "mako_crown"));
        assert_eq!(remote_hat(&player(uuid, Some("Bad Hat"))), None);
        assert_eq!(remote_hat(&player(uuid, None)), None);
        assert_eq!(remote_hat(&player("zz", Some("mako_crown"))), None);
    }

    #[test]
    fn every_answered_player_and_the_own_one_is_a_mako_player() {
        let (mut sync, _inbox, outbox) = sync();
        sync.owned = None;
        let now = Instant::now();
        let start = sync.badge_generation();
        assert_eq!(sync.mako_players(Some(7)).collect::<Vec<_>>(), [7]);
        assert_eq!(sync.mako_players(None).count(), 0);
        outbox
            .send(Answer::Capes(Found {
                asked: vec![1, 2, 3],
                players: Some(vec![(1, Some(CapeChoice::MAKO_BETA)), (2, None)]),
            }))
            .unwrap();
        outbox
            .send(Answer::Owned(Owned::from_items(["mako_beta"])))
            .unwrap();
        sync.tick(now, CapeChoice::NONE, Some(7), std::iter::empty());
        let mut players: Vec<u128> = sync.mako_players(Some(7)).collect();
        players.sort_unstable();
        assert_eq!(players, [1, 2, 7]);
        assert_eq!(sync.cape(2), None);
        let changed = sync.badge_generation();
        assert!(changed > start);

        outbox
            .send(Answer::Capes(Found {
                asked: vec![1, 2],
                players: Some(vec![(1, None), (2, None)]),
            }))
            .unwrap();
        sync.tick(now, CapeChoice::NONE, Some(7), std::iter::empty());
        assert_eq!(sync.badge_generation(), changed);

        outbox
            .send(Answer::Capes(Found {
                asked: vec![2],
                players: Some(Vec::new()),
            }))
            .unwrap();
        sync.tick(now, CapeChoice::NONE, Some(7), std::iter::empty());
        assert!(sync.badge_generation() > changed);
        let mut players: Vec<u128> = sync.mako_players(Some(7)).collect();
        players.sort_unstable();
        assert_eq!(players, [1, 7]);
    }

    fn playtimes(inbox: &Receiver<Job>) -> Vec<u32> {
        inbox
            .try_iter()
            .filter_map(|job| match job {
                Job::Playtime(minutes) => Some(minutes),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_daily_claim_is_sent_at_start_and_then_every_six_hours() {
        let (mut sync, inbox, _outbox) = sync();
        sync.next_daily = None;
        let now = Instant::now();
        sync.tick(now, CapeChoice::NONE, None, std::iter::empty());
        sync.tick(now, CapeChoice::NONE, None, std::iter::empty());
        let daily = |inbox: &Receiver<Job>| {
            inbox
                .try_iter()
                .filter(|job| matches!(job, Job::Daily))
                .count()
        };
        assert_eq!(daily(&inbox), 1);
        sync.tick(
            now + DAILY_EVERY,
            CapeChoice::NONE,
            None,
            std::iter::empty(),
        );
        assert_eq!(daily(&inbox), 1);
    }

    #[test]
    fn play_time_is_reported_every_ten_minutes_of_real_play() {
        let (mut sync, inbox, _outbox) = sync();
        let start = Instant::now();
        sync.play(start, true);
        let mut now = start;
        for _ in 0..(10 * 60 / 2 - 1) {
            now += PLAY_STEP_MAX;
            sync.play(now, true);
        }
        assert!(playtimes(&inbox).is_empty());
        now += PLAY_STEP_MAX;
        sync.play(now, true);
        assert_eq!(playtimes(&inbox), [10]);
        now += PLAY_STEP_MAX;
        sync.play(now, true);
        assert!(playtimes(&inbox).is_empty());
    }

    #[test]
    fn menus_and_long_stalls_do_not_count_as_play() {
        let (mut sync, inbox, _outbox) = sync();
        let start = Instant::now();
        sync.play(start, false);
        sync.play(start + Duration::from_secs(3600), false);
        assert_eq!(sync.played, Duration::ZERO);
        sync.play(start + Duration::from_secs(7200), true);
        assert_eq!(sync.played, PLAY_STEP_MAX);
        sync.play(start + Duration::from_secs(10_000), true);
        assert_eq!(sync.played, PLAY_STEP_MAX * 2);
        assert!(playtimes(&inbox).is_empty());
    }

    #[test]
    fn quitting_sends_the_rest_and_waits_for_the_worker() {
        let (mut sync, inbox, outbox) = sync();
        sync.played = Duration::from_secs(4 * 60 + 30);
        let reply = std::thread::spawn(move || {
            let mut sent = Vec::new();
            while let Ok(job) = inbox.recv() {
                match job {
                    Job::Playtime(minutes) => sent.push(minutes),
                    Job::Flush => {
                        outbox.send(Answer::Flushed).unwrap();
                        break;
                    }
                    _ => {}
                }
            }
            sent
        });
        sync.finish();
        assert_eq!(reply.join().unwrap(), [4]);
        assert!(sync.jobs.is_none());
    }

    #[test]
    fn quitting_without_a_worker_does_not_wait() {
        let mut sync = CosmeticsSync::disabled();
        sync.played = Duration::from_secs(600);
        let begun = Instant::now();
        sync.finish();
        assert!(begun.elapsed() < FLUSH_WAIT);
    }

    #[test]
    fn buy_answers_are_clear() {
        assert_eq!(
            buy_result(Ok(Purchase::Bought { balance: 5 }), "x".into()),
            Buy::Done {
                item: "x".into(),
                balance: 5
            }
        );
        assert_eq!(
            buy_result(
                Ok(Purchase::NotEnough {
                    price: 9,
                    balance: 2
                }),
                "x".into()
            ),
            Buy::NotEnough {
                price: 9,
                balance: 2
            }
        );
        assert_eq!(buy_result(Ok(Purchase::Owned), "x".into()), Buy::Owned);
        assert_eq!(
            buy_result(Ok(Purchase::NotForSale), "x".into()),
            Buy::NotForSale
        );
        for error in [
            AuthError::RateLimited,
            AuthError::InvalidSession,
            AuthError::Offline,
        ] {
            assert!(matches!(buy_result(Err(error), "x".into()), Buy::Failed(_)));
        }
    }

    #[test]
    fn a_code_with_coins_says_so() {
        assert_eq!(
            claim_text(Ok(Redeem::GrantedCoins {
                items: Vec::new(),
                coins: 100,
                balance: 130
            })),
            Claim::Done("Claimed 100 coins.".into())
        );
        assert_eq!(
            claim_text(Ok(Redeem::GrantedCoins {
                items: vec!["mako_beta".into()],
                coins: 20,
                balance: 20
            })),
            Claim::Done("Claimed 20 coins and Mako Beta.".into())
        );
    }
}
