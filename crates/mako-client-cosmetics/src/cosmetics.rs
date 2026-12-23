use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{
    Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::store::{Item, Offer, Pixel};

const MAX_CAPES: usize = 1024;
const MAX_ITEM_LEN: usize = 64;
const MAX_OWNED: usize = 4096;
const MAX_WANTS: usize = 32;
const HD_SLOTS: usize = mako_render::HD_CAPES as usize;
const BUILTIN_FRAME: Duration = Duration::from_millis(125);
const PROFILE_LABEL: &str = "Profile cape";
const PROFILE_HINT: &str = "Use the cape from your Minecraft profile";
const LEGACY_NAMES: [(&str, &str); 1] = [("contributor", "mako_contributor")];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CapeChoice(u16);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HdArt {
    pub frames: Arc<[u8]>,
    pub frame: Duration,
}

impl HdArt {
    /// Whether the PNG holds more than one cape front, read from its header.
    pub fn animated(&self) -> bool {
        let side = |at: usize| {
            let bytes = self.frames.get(at..at + 4)?;
            Some(u32::from_be_bytes(bytes.try_into().ok()?))
        };
        let (front_w, front_h) = mako_render::HD_CAPE_FRONT;
        matches!(
            (side(16), side(20)),
            (Some(width), Some(height)) if (width / front_w) * (height / front_h) > 1
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapeArt {
    pub label: Arc<str>,
    pub hint: Arc<str>,
    pub locked: Arc<str>,
    pub about: Arc<str>,
    pub order: i64,
    pub key: Arc<str>,
    pub png: Arc<[u8]>,
    pub hd: Option<HdArt>,
    pub meta: ItemMeta,
}

pub const CATEGORY_CAPE: &str = "cape";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Code,
    Coins,
    Free,
    /// Made for one person: only a claim code or a grant gives it, and it is
    /// neither in the Store nor in the Locker until the player owns it.
    Private,
}

#[allow(
    dead_code,
    reason = "read by the new Store page, which builds on this API"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemMeta {
    pub category: Arc<str>,
    pub tags: Arc<[Arc<str>]>,
    pub added: Option<Arc<str>>,
    pub creator: Option<Arc<str>>,
    pub collection: Option<Arc<str>>,
    pub price_coins: Option<u32>,
    pub source: Source,
}

impl Default for ItemMeta {
    fn default() -> Self {
        Self {
            category: CATEGORY_CAPE.into(),
            tags: Arc::from([]),
            added: None,
            creator: None,
            collection: None,
            price_coins: None,
            source: Source::Code,
        }
    }
}

#[allow(
    dead_code,
    reason = "read by the new Store page, which builds on this API"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub id: Arc<str>,
    pub title: Arc<str>,
    pub subtitle: Arc<str>,
    pub banner: Option<Arc<[u8]>>,
    pub items: Arc<[Arc<str>]>,
    pub order: i64,
}

#[allow(
    dead_code,
    reason = "read by the new Store page, which builds on this API"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreatorLinks {
    pub youtube: Option<Arc<str>>,
    pub tiktok: Option<Arc<str>>,
    pub twitch: Option<Arc<str>>,
    pub discord: Option<Arc<str>>,
}

#[allow(
    dead_code,
    reason = "read by the new Store page, which builds on this API"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Creator {
    pub id: Arc<str>,
    pub name: Arc<str>,
    pub avatar: Option<Arc<[u8]>>,
    pub banner: Option<Arc<[u8]>>,
    pub links: CreatorLinks,
    pub since: Option<Arc<str>>,
    pub items: Arc<[Arc<str>]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog {
    pub capes: Vec<(String, CapeArt)>,
    pub collections: Vec<Collection>,
    pub creators: Vec<Creator>,
    pub models: Vec<crate::model_cosmetics::ModelItem>,
}

struct Builtin {
    item: &'static str,
    label: &'static str,
    hint: &'static str,
    locked: &'static str,
    about: &'static str,
    key: &'static str,
    png: &'static [u8],
    hd: Option<&'static [u8]>,
    private: bool,
}

static BUILTIN: [Builtin; 4] = [
    Builtin {
        item: "mako_beta",
        label: "Mako Beta",
        hint: "For players who report a bug",
        locked: "Report a bug to get a code for it",
        about: "The cape of the first Mako players. Found a bug? Report it on GitHub or in our Discord with the steps to see it, and we send you a code for this cape.",
        key: "mako-beta",
        png: include_bytes!("../assets/capes/mako-beta.png"),
        hd: Some(include_bytes!("../assets/capes/mako-beta-hd.png")),
        private: false,
    },
    Builtin {
        item: "mako_contributor",
        label: "Contributor",
        hint: "For people with 100 merged commits",
        locked: "Get 100 commits merged into Mako to earn it",
        about: "For people who help build Mako. Get at least 100 commits merged into makoclient/makoclient and you earn a code for this cape.",
        key: "contributor",
        png: include_bytes!("../assets/capes/contributor.png"),
        hd: Some(include_bytes!("../assets/capes/contributor-hd.png")),
        private: false,
    },
    Builtin {
        item: "pizza_orbit",
        label: "Pizza Orbit",
        hint: "Designed by M00nNeo",
        locked: "Only M00nNeo can wear this cape",
        about: "An astronaut with a slice of pizza on a ringed planet, under a moving aurora. Designed by M00nNeo and made only for them.",
        key: "pizza-orbit",
        png: include_bytes!("../assets/capes/pizza-orbit.png"),
        hd: Some(include_bytes!("../assets/capes/pizza-orbit-hd.png")),
        private: false,
    },
    Builtin {
        item: "ember_crown",
        label: "Ember Crown",
        hint: "Made for one player",
        locked: "Made for one player",
        about: "A crowned figure in gold and orange over a dark cape with a red hem. Made for one player.",
        key: "ember-crown",
        png: include_bytes!("../assets/capes/ember-crown.png"),
        hd: None,
        private: true,
    },
];

impl Builtin {
    fn art(&self, order: usize) -> CapeArt {
        CapeArt {
            label: self.label.into(),
            hint: self.hint.into(),
            locked: self.locked.into(),
            about: self.about.into(),
            order: i64::try_from(order).unwrap_or(i64::MAX).saturating_mul(10),
            key: self.key.into(),
            png: self.png.into(),
            hd: self.hd.map(|frames| HdArt {
                frames: frames.into(),
                frame: BUILTIN_FRAME,
            }),
            meta: ItemMeta {
                source: if self.private {
                    Source::Private
                } else {
                    Source::Code
                },
                ..ItemMeta::default()
            },
        }
    }
}

#[derive(Clone)]
struct Entry {
    item: Arc<str>,
    art: Option<Arc<CapeArt>>,
    thumbnail: Arc<[Pixel]>,
}

impl Entry {
    fn new(item: Arc<str>, art: Option<CapeArt>) -> Self {
        let thumbnail = art
            .as_ref()
            .map(|art| crate::store::cape_back(&art.png))
            .unwrap_or_default();
        Self {
            item,
            art: art.map(Arc::new),
            thumbnail: thumbnail.into(),
        }
    }
}

struct Registry {
    entries: Vec<Entry>,
    index: HashMap<Arc<str>, CapeChoice>,
    builtins: Vec<Entry>,
    listed: Arc<[CapeChoice]>,
    store: Arc<[Item]>,
    profile_label: Arc<str>,
    profile_hint: Arc<str>,
    empty: Arc<str>,
    no_pixels: Arc<[Pixel]>,
    collections: Arc<[Collection]>,
    creators: Arc<[Creator]>,
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

impl Registry {
    fn new() -> Self {
        let builtins: Vec<Entry> = BUILTIN
            .iter()
            .enumerate()
            .map(|(order, builtin)| Entry::new(builtin.item.into(), Some(builtin.art(order + 1))))
            .collect();
        let mut registry = Self {
            entries: vec![Entry::new("".into(), None)],
            index: HashMap::new(),
            builtins: builtins.clone(),
            listed: Arc::from([]),
            store: Arc::from([]),
            profile_label: PROFILE_LABEL.into(),
            profile_hint: PROFILE_HINT.into(),
            empty: "".into(),
            no_pixels: Arc::from([]),
            collections: Arc::from([]),
            creators: Arc::from([]),
        };
        for entry in builtins {
            registry.add(entry);
        }
        registry.relist();
        registry
    }

    fn entry(&self, choice: CapeChoice) -> Option<&Entry> {
        if choice == CapeChoice::NONE {
            return None;
        }
        self.entries.get(usize::from(choice.0))
    }

    fn add(&mut self, entry: Entry) -> Option<CapeChoice> {
        if self.entries.len() >= MAX_CAPES {
            return None;
        }
        let choice = CapeChoice(u16::try_from(self.entries.len()).ok()?);
        self.index.insert(entry.item.clone(), choice);
        self.entries.push(entry);
        Some(choice)
    }

    fn apply(&mut self, remote: Vec<Entry>) -> bool {
        let mut next = self.builtins.clone();
        for entry in remote {
            match next.iter_mut().find(|known| known.item == entry.item) {
                Some(known) => *known = entry,
                None => next.push(entry),
            }
        }
        let mut changed = false;
        for entry in self.entries.iter_mut().skip(1) {
            let fresh = next
                .iter()
                .position(|candidate| candidate.item == entry.item)
                .map(|at| next.swap_remove(at));
            let (art, thumbnail) = match fresh {
                Some(fresh) => (fresh.art, fresh.thumbnail),
                None => (None, Arc::from([])),
            };
            if entry.art != art {
                entry.art = art;
                entry.thumbnail = thumbnail;
                changed = true;
            }
        }
        for entry in next {
            changed |= self.add(entry).is_some();
        }
        if changed {
            self.relist();
        }
        changed
    }

    fn relist(&mut self) {
        let mut listed: Vec<(i64, CapeChoice)> = self
            .entries
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(at, entry)| {
                let order = entry.art.as_ref()?.order;
                Some((order, CapeChoice(u16::try_from(at).ok()?)))
            })
            .collect();
        listed.sort_unstable();
        self.store = listed
            .iter()
            .filter_map(|&(_, choice)| {
                let entry = self.entry(choice)?;
                let art = entry.art.as_ref()?;
                if art.meta.source == Source::Private {
                    return None;
                }
                Some(Item {
                    name: format!("{} cape", art.label).into(),
                    about: art.about.clone(),
                    offer: offer(&art.meta),
                    cape: Some(choice),
                    grant: entry.item.clone(),
                })
            })
            .collect();
        self.listed = std::iter::once(CapeChoice::NONE)
            .chain(listed.into_iter().map(|(_, choice)| choice))
            .collect();
        GENERATION.fetch_add(1, Ordering::Relaxed);
    }
}

fn registry() -> &'static RwLock<Registry> {
    static REGISTRY: OnceLock<RwLock<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(Registry::new()))
}

fn read() -> RwLockReadGuard<'static, Registry> {
    registry().read().unwrap_or_else(PoisonError::into_inner)
}

fn write() -> RwLockWriteGuard<'static, Registry> {
    registry().write().unwrap_or_else(PoisonError::into_inner)
}

/// The owner's account carries this item: it unlocks every cosmetic, present and future.
pub const EVERYTHING: &str = "*";

pub fn valid_item(item: &str) -> bool {
    (1..=MAX_ITEM_LEN).contains(&item.len())
        && item != BETA
        && item != "none"
        && item
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

pub fn apply_catalog(catalog: Catalog) {
    crate::model_cosmetics::apply(catalog.models);
    let entries: Vec<Entry> = catalog
        .capes
        .into_iter()
        .map(|(item, art)| Entry::new(item.into(), Some(art)))
        .collect();
    let changed = {
        let mut registry = write();
        registry.collections = catalog.collections.into();
        registry.creators = catalog.creators.into();
        registry.apply(entries)
    };
    if changed {
        log::info!("cape catalog loaded: {} capes", read().store.len());
    }
}

pub fn store_items() -> Arc<[Item]> {
    read().store.clone()
}

fn offer(meta: &ItemMeta) -> Offer {
    match (meta.source, meta.price_coins) {
        (Source::Coins, Some(price)) => Offer::Coins(price),
        (Source::Free, _) => Offer::Free,
        _ => Offer::Code,
    }
}

#[allow(
    dead_code,
    reason = "read by the new Store page, which builds on this API"
)]
pub fn collections() -> Arc<[Collection]> {
    read().collections.clone()
}

#[allow(
    dead_code,
    reason = "read by the new Store page, which builds on this API"
)]
pub fn creators() -> Arc<[Creator]> {
    read().creators.clone()
}

impl CapeChoice {
    pub const NONE: Self = Self(0);
    pub const MAKO_BETA: Self = Self(1);
    pub const CONTRIBUTOR: Self = Self(2);

    pub fn listed() -> Arc<[Self]> {
        read().listed.clone()
    }

    /// The capes the Locker shows: private ones only for players who own them.
    pub fn visible() -> Arc<[Self]> {
        let owned = owned();
        let registry = read();
        registry
            .listed
            .iter()
            .copied()
            .filter(|&choice| {
                let private = registry
                    .entry(choice)
                    .and_then(|entry| entry.art.as_ref())
                    .is_some_and(|art| art.meta.source == Source::Private);
                !private || unlocked_in(choice, owned.as_ref())
            })
            .collect()
    }

    fn art(self) -> Option<Arc<CapeArt>> {
        read().entry(self)?.art.clone()
    }

    pub fn known(self) -> bool {
        read().entry(self).is_some_and(|entry| entry.art.is_some())
    }

    pub fn label(self) -> Arc<str> {
        let registry = read();
        match registry.entry(self) {
            None => registry.profile_label.clone(),
            Some(entry) => entry
                .art
                .as_ref()
                .map_or_else(|| entry.item.clone(), |art| art.label.clone()),
        }
    }

    pub fn hint(self) -> Arc<str> {
        let registry = read();
        match registry.entry(self) {
            None => registry.profile_hint.clone(),
            Some(entry) => entry
                .art
                .as_ref()
                .map_or_else(|| registry.empty.clone(), |art| art.hint.clone()),
        }
    }

    pub fn locked_hint(self) -> Arc<str> {
        let registry = read();
        registry
            .entry(self)
            .and_then(|entry| entry.art.as_ref())
            .map_or_else(|| registry.empty.clone(), |art| art.locked.clone())
    }

    pub fn item(self) -> Option<Arc<str>> {
        read().entry(self).map(|entry| entry.item.clone())
    }

    pub fn from_item(item: &str) -> Option<Self> {
        read().index.get(item).copied()
    }

    pub fn intern(item: &str) -> Option<Self> {
        if !valid_item(item) {
            return None;
        }
        if let Some(found) = Self::from_item(item) {
            return Some(found);
        }
        let mut registry = write();
        match registry.index.get(item) {
            Some(&found) => Some(found),
            None => registry.add(Entry::new(item.into(), None)),
        }
    }

    fn from_name(name: &str) -> Self {
        let item = LEGACY_NAMES
            .iter()
            .find(|(legacy, _)| *legacy == name)
            .map_or(name, |&(_, item)| item);
        Self::intern(item).unwrap_or_default()
    }

    pub fn hd(self) -> Option<HdArt> {
        self.art()?.hd.clone()
    }

    pub fn texture(self) -> Option<(Arc<str>, Arc<[u8]>)> {
        let art = self.art()?;
        Some((art.key.clone(), art.png.clone()))
    }

    pub fn thumbnail(self) -> Arc<[Pixel]> {
        let registry = read();
        registry.entry(self).map_or_else(
            || registry.no_pixels.clone(),
            |entry| entry.thumbnail.clone(),
        )
    }

    pub fn offer(self) -> Option<Offer> {
        self.art().map(|art| offer(&art.meta))
    }

    #[allow(
        dead_code,
        reason = "read by the new Store page, which builds on this API"
    )]
    pub fn meta(self) -> Option<ItemMeta> {
        self.art().map(|art| art.meta.clone())
    }
}

impl Serialize for CapeChoice {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.item() {
            None => serializer.serialize_str("none"),
            Some(item) => {
                let name = LEGACY_NAMES
                    .iter()
                    .find(|(_, known)| *known == &*item)
                    .map_or(&*item, |&(legacy, _)| legacy);
                serializer.serialize_str(name)
            }
        }
    }
}

impl<'de> Deserialize<'de> for CapeChoice {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Ok(Self::from_name(&name))
    }
}

static CHOICE: AtomicU16 = AtomicU16::new(0);

struct HdSlots {
    slots: [Option<CapeChoice>; HD_SLOTS],
    used: [u64; HD_SLOTS],
    revoked: [bool; HD_SLOTS],
    hard: Vec<CapeChoice>,
    soft: Vec<CapeChoice>,
    broken: Vec<CapeChoice>,
    frame: u64,
    generation: u64,
}

static HD: Mutex<HdSlots> = Mutex::new(HdSlots::new());

fn hd_slots() -> MutexGuard<'static, HdSlots> {
    HD.lock().unwrap_or_else(PoisonError::into_inner)
}

impl HdSlots {
    const fn new() -> Self {
        Self {
            slots: [None; HD_SLOTS],
            used: [0; HD_SLOTS],
            revoked: [false; HD_SLOTS],
            hard: Vec::new(),
            soft: Vec::new(),
            broken: Vec::new(),
            frame: 0,
            generation: u64::MAX,
        }
    }

    fn want(&mut self, choice: CapeChoice, hard: bool) -> Option<u16> {
        if choice == CapeChoice::NONE {
            return None;
        }
        let list = if hard { &mut self.hard } else { &mut self.soft };
        if list.len() < MAX_WANTS && !list.contains(&choice) {
            list.push(choice);
        }
        self.slot_of(choice)
    }

    fn slot_of(&self, choice: CapeChoice) -> Option<u16> {
        (0..HD_SLOTS)
            .find(|&at| self.slots[at] == Some(choice) && !self.revoked[at])
            .and_then(|at| u16::try_from(at).ok())
    }

    fn revoke_all(&mut self) {
        for (slot, revoked) in self.slots.iter().zip(&mut self.revoked) {
            *revoked |= slot.is_some();
        }
        self.broken.clear();
    }

    fn assign(
        &mut self,
        mut budget: usize,
        has_hd: impl Fn(CapeChoice) -> bool,
        mut upload: impl FnMut(u16, CapeChoice) -> bool,
    ) {
        self.frame += 1;
        let hard = std::mem::take(&mut self.hard);
        let soft = std::mem::take(&mut self.soft);
        for at in 0..HD_SLOTS {
            if self.revoked[at] {
                self.slots[at] = None;
                self.revoked[at] = false;
            }
            if self.slots[at].is_some_and(|c| hard.contains(&c) || soft.contains(&c)) {
                self.used[at] = self.frame;
            }
        }
        let wants = hard.iter().map(|&choice| (choice, true)).chain(
            soft.iter()
                .filter(|choice| !hard.contains(choice))
                .map(|&choice| (choice, false)),
        );
        for (choice, hard_want) in wants {
            if self.slot_of(choice).is_some() || self.broken.contains(&choice) || !has_hd(choice) {
                continue;
            }
            let free = (0..HD_SLOTS)
                .filter(|&at| !self.revoked[at] && self.used[at] != self.frame)
                .min_by_key(|&at| (self.slots[at].is_some(), self.used[at]));
            match free {
                Some(at) if budget > 0 => {
                    budget -= 1;
                    let uploaded = u16::try_from(at).is_ok_and(|index| upload(index, choice));
                    if uploaded {
                        self.slots[at] = Some(choice);
                        self.used[at] = self.frame;
                    } else {
                        self.slots[at] = None;
                        if self.broken.len() < MAX_CAPES {
                            self.broken.push(choice);
                        }
                    }
                }
                None if hard_want => {
                    let victim = (0..HD_SLOTS).find(|&at| {
                        !self.revoked[at] && self.slots[at].is_some_and(|c| !hard.contains(&c))
                    });
                    if let Some(at) = victim {
                        self.revoked[at] = true;
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn hd_face(choice: CapeChoice) -> Option<u16> {
    hd_slots().want(choice, false)
}

pub fn hd_slot(choice: CapeChoice) -> Option<u16> {
    hd_slots().want(choice, true).map(mako_render::hd_cape_slot)
}

struct HdImages {
    base: mako_assets::Image,
    frames: mako_assets::Image,
    frame: std::time::Duration,
}

/// The listed HD capes, decoded ahead of [`install_hd`].
pub struct DecodedHd(Vec<(CapeChoice, HdSource, HdImages)>);

type HdSource = (Arc<[u8]>, Arc<[u8]>);

fn hd_source(choice: CapeChoice) -> Option<HdSource> {
    Some((choice.hd()?.frames, choice.texture()?.1))
}

pub fn decode_hd() -> DecodedHd {
    let capes = CapeChoice::listed();
    DecodedHd(
        capes
            .iter()
            .filter_map(|&choice| Some((choice, hd_source(choice)?)))
            .take(HD_SLOTS)
            .filter_map(|(choice, source)| Some((choice, source, hd_images(choice)?)))
            .collect(),
    )
}

/// Capes whose art changed since [`decode_hd`] are left to [`pump_hd`].
pub fn install_hd(renderer: &mut mako_render::Renderer, decoded: DecodedHd) {
    let current: Vec<_> = decoded
        .0
        .into_iter()
        .filter(|(choice, source, _)| hd_source(*choice).as_ref() == Some(source))
        .map(|(choice, _, images)| (choice, images))
        .collect();
    let mut hd = hd_slots();
    for &(choice, _) in &current {
        hd.want(choice, false);
    }
    pump(&mut hd, renderer, HD_SLOTS, current);
}

pub fn pump_hd(renderer: &mut mako_render::Renderer) {
    pump(&mut hd_slots(), renderer, 1, Vec::new());
}

fn pump(
    hd: &mut HdSlots,
    renderer: &mut mako_render::Renderer,
    budget: usize,
    mut decoded: Vec<(CapeChoice, HdImages)>,
) {
    let generation = GENERATION.load(Ordering::Relaxed);
    if hd.generation != generation {
        hd.generation = generation;
        hd.revoke_all();
    }
    hd.assign(
        budget,
        |choice| choice.hd().is_some(),
        |index, choice| {
            let ready = decoded.iter().position(|(cape, _)| *cape == choice);
            ready
                .map(|at| decoded.swap_remove(at).1)
                .or_else(|| hd_images(choice))
                .is_some_and(|hd| renderer.set_hd_cape(index, &hd.base, hd.frames, hd.frame))
        },
    );
}

fn hd_images(choice: CapeChoice) -> Option<HdImages> {
    let (hd, (_, png)) = choice.hd().zip(choice.texture())?;
    let images = mako_assets::decode_png(&hd.frames)
        .and_then(|frames| Ok((frames, mako_assets::player_cape(&png)?)));
    match images {
        Ok((frames, small)) => {
            let base = hd_base(&small, &frames);
            Some(HdImages {
                base,
                frames,
                frame: hd.frame,
            })
        }
        Err(error) => {
            log::warn!("cannot read the HD cape {}: {error}", choice.label());
            None
        }
    }
}

fn hd_base(small: &mako_assets::Image, frames: &mako_assets::Image) -> mako_assets::Image {
    let scale = mako_render::HD_CAPE_SCALE as usize;
    let (width, height) = (
        mako_render::HD_CAPE_WIDTH as usize,
        mako_render::HD_CAPE_HEIGHT as usize,
    );
    let (front_w, front_h) = mako_render::HD_CAPE_FRONT;
    let (front_w, front_h) = (front_w as usize, front_h as usize);
    let framed = frames.width as usize >= front_w && frames.height as usize >= front_h;
    let mut rgba = vec![0u8; width * height * 4];
    for (i, target) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (i % width, i / width);
        let in_front = framed
            && (scale..scale + front_w).contains(&x)
            && (scale..scale + front_h).contains(&y);
        let (source, at) = if in_front {
            (
                &frames.rgba,
                ((y - scale) * frames.width as usize + x - scale) * 4,
            )
        } else {
            (
                &small.rgba,
                ((y / scale) * small.width as usize + x / scale) * 4,
            )
        };
        if let Some(texel) = source.get(at..at + 4) {
            target.copy_from_slice(texel);
        }
    }
    mako_assets::Image {
        width: width as u32,
        height: height as u32,
        rgba,
    }
}

pub const BETA: &str = "beta";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim {
    Idle,
    Requested(String),
    Sending,
    Done(String),
    Failed(&'static str),
}

static CLAIM: Mutex<Claim> = Mutex::new(Claim::Idle);

fn claim_slot() -> MutexGuard<'static, Claim> {
    CLAIM.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn claim() -> Claim {
    claim_slot().clone()
}

pub fn set_claim(claim: Claim) {
    *claim_slot() = claim;
}

pub fn request_claim(code: &str) -> bool {
    let code = code.trim();
    let mut slot = claim_slot();
    if code.is_empty() || matches!(*slot, Claim::Requested(_) | Claim::Sending) {
        return false;
    }
    *slot = Claim::Requested(code.to_string());
    true
}

pub fn take_claim() -> Option<String> {
    let mut slot = claim_slot();
    if !matches!(*slot, Claim::Requested(_)) {
        return None;
    }
    match std::mem::replace(&mut *slot, Claim::Sending) {
        Claim::Requested(code) => Some(code),
        _ => None,
    }
}

pub fn item_label(item: &str) -> Option<Arc<str>> {
    if item == BETA {
        return Some("Beta access".into());
    }
    CapeChoice::from_item(item)
        .filter(|choice| choice.known())
        .map(CapeChoice::label)
}

pub fn current() -> CapeChoice {
    CapeChoice(CHOICE.load(Ordering::Relaxed))
}

pub fn set(choice: CapeChoice) {
    CHOICE.store(choice.0, Ordering::Relaxed);
}

pub fn effective() -> CapeChoice {
    let choice = current();
    if unlocked(choice) {
        choice
    } else {
        CapeChoice::NONE
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Owned(Arc<BTreeSet<Box<str>>>);

impl Owned {
    pub fn from_items<'a>(items: impl IntoIterator<Item = &'a str>) -> Self {
        Self(Arc::new(
            items
                .into_iter()
                .filter(|item| (1..=MAX_ITEM_LEN).contains(&item.len()))
                .take(MAX_OWNED)
                .map(Box::from)
                .collect(),
        ))
    }

    pub fn has(&self, item: &str) -> bool {
        self.0.contains(item) || self.0.contains(EVERYTHING)
    }
}

static OWNED: Mutex<Option<Owned>> = Mutex::new(None);

fn owned_slot() -> MutexGuard<'static, Option<Owned>> {
    OWNED.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set_owned(owned: Owned) {
    *owned_slot() = Some(owned);
    crate::model_cosmetics::refresh_listed();
}

pub fn owned() -> Option<Owned> {
    owned_slot().clone()
}

pub fn unlocked(choice: CapeChoice) -> bool {
    unlocked_in(choice, owned().as_ref())
}

pub fn unlocked_in(choice: CapeChoice, owned: Option<&Owned>) -> bool {
    match (choice.item(), owned) {
        (None, _) | (_, None) => true,
        (Some(item), Some(owned)) => owned.has(&item),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn art(label: &str, order: i64, png: &[u8], hd: Option<&[u8]>) -> CapeArt {
        CapeArt {
            label: label.into(),
            hint: "hint".into(),
            locked: "locked".into(),
            about: "about".into(),
            order,
            key: format!("test-{label}").into(),
            png: png.into(),
            hd: hd.map(|frames| HdArt {
                frames: frames.into(),
                frame: BUILTIN_FRAME,
            }),
            meta: ItemMeta::default(),
        }
    }

    #[test]
    fn collections_and_creators_are_shared_through_the_registry() {
        let collection = Collection {
            id: "winter".into(),
            title: "Winter".into(),
            subtitle: "".into(),
            banner: None,
            items: Arc::from([Arc::from("mako_beta")]),
            order: 1,
        };
        let creator = Creator {
            id: "neo".into(),
            name: "Neo".into(),
            avatar: None,
            banner: None,
            links: CreatorLinks::default(),
            since: None,
            items: Arc::from([]),
        };
        apply_catalog(Catalog {
            capes: Vec::new(),
            collections: vec![collection.clone()],
            creators: vec![creator.clone()],
            models: Vec::new(),
        });
        assert_eq!(&*collections(), [collection]);
        assert_eq!(&*creators(), [creator]);
        assert!(CapeChoice::MAKO_BETA.known());
        assert_eq!(CapeChoice::MAKO_BETA.meta(), Some(ItemMeta::default()));
    }

    #[test]
    fn the_offer_follows_the_source_and_price() {
        let meta = |source, price_coins| ItemMeta {
            source,
            price_coins,
            ..ItemMeta::default()
        };
        assert_eq!(offer(&ItemMeta::default()), Offer::Code);
        assert_eq!(offer(&meta(Source::Coins, Some(250))), Offer::Coins(250));
        assert_eq!(offer(&meta(Source::Coins, None)), Offer::Code);
        assert_eq!(offer(&meta(Source::Free, None)), Offer::Free);
        assert_eq!(CapeChoice::MAKO_BETA.offer(), Some(Offer::Code));
        assert_eq!(CapeChoice::NONE.offer(), None);
    }

    #[test]
    fn every_builtin_cape_is_a_valid_cape_with_its_own_key_and_item() {
        let mut keys = std::collections::HashSet::new();
        let mut items = std::collections::HashSet::new();
        for (at, builtin) in BUILTIN.iter().enumerate() {
            let choice = CapeChoice::from_item(builtin.item).unwrap();
            assert_eq!(usize::from(choice.0), at + 1);
            let (key, bytes) = choice.texture().unwrap();
            let image = mako_assets::player_cape(&bytes).unwrap();
            assert_eq!((image.width, image.height), (64, 32), "{key}");
            assert!(keys.insert(key));
            assert!(items.insert(choice.item().unwrap()));
            assert!(valid_item(builtin.item));
        }
        assert!(CapeChoice::NONE.texture().is_none());
        assert_eq!(
            CapeChoice::from_item("mako_beta"),
            Some(CapeChoice::MAKO_BETA)
        );
        assert_eq!(
            CapeChoice::from_item("mako_contributor"),
            Some(CapeChoice::CONTRIBUTOR)
        );
    }

    #[test]
    fn the_hd_base_keeps_the_small_cape_and_puts_the_first_frame_on_the_front() {
        let (front_w, front_h) = mako_render::HD_CAPE_FRONT;
        let scale = mako_render::HD_CAPE_SCALE;
        let small = mako_assets::Image {
            width: 64,
            height: 32,
            rgba: [10, 20, 30, 255].repeat(64 * 32),
        };
        let frames = mako_assets::Image {
            width: front_w,
            height: front_h,
            rgba: [200, 100, 50, 255].repeat((front_w * front_h) as usize),
        };
        let base = hd_base(&small, &frames);
        assert_eq!(
            (base.width, base.height),
            (mako_render::HD_CAPE_WIDTH, mako_render::HD_CAPE_HEIGHT)
        );
        let at = |x: u32, y: u32| {
            let i = ((y * base.width + x) * 4) as usize;
            &base.rgba[i..i + 4]
        };
        assert_eq!(at(0, 0), [10, 20, 30, 255]);
        assert_eq!(at(scale, scale), [200, 100, 50, 255]);
        assert_eq!(
            at(scale + front_w - 1, scale + front_h - 1),
            [200, 100, 50, 255]
        );
        assert_eq!(at(scale + front_w, scale), [10, 20, 30, 255]);
    }

    #[test]
    fn every_builtin_hd_cape_has_whole_front_faces() {
        let (front_w, front_h) = mako_render::HD_CAPE_FRONT;
        for builtin in BUILTIN.iter().filter(|builtin| builtin.hd.is_some()) {
            let hd = CapeChoice::from_item(builtin.item).unwrap().hd().unwrap();
            let frames = mako_assets::decode_png(&hd.frames).unwrap();
            assert_eq!(frames.width % front_w, 0);
            assert_eq!(frames.height % front_h, 0);
            assert!((frames.width / front_w) * (frames.height / front_h) > 1);
            assert!(!hd.frame.is_zero());
        }
        assert!(CapeChoice::NONE.hd().is_none());
    }

    #[test]
    fn each_owned_item_is_its_own_and_any_number_fit() {
        let items: Vec<String> = (0..100).map(|n| format!("cape_{n}")).collect();
        for item in &items {
            let owned = Owned::from_items([item.as_str()]);
            for other in &items {
                assert_eq!(owned.has(other), other == item, "{item} {other}");
            }
        }
        let all = Owned::from_items(items.iter().map(String::as_str));
        assert!(items.iter().all(|item| all.has(item)));
        assert!(!all.has(BETA));
        assert!(item_label(BETA).is_some() && item_label("future").is_none());
    }

    #[test]
    fn owned_items_lock_capes_only_once_known() {
        let none = Owned::from_items([]);
        assert!(!none.has("mako_beta"));
        assert!(!none.has(BETA));
        let beta = Owned::from_items(["beta", "mako_beta"]);
        assert!(beta.has(BETA) && beta.has("mako_beta"));
        assert!(!beta.has("mako_contributor"));

        assert!(unlocked_in(CapeChoice::MAKO_BETA, None));
        assert!(!unlocked_in(CapeChoice::MAKO_BETA, Some(&none)));
        assert!(unlocked_in(CapeChoice::NONE, Some(&none)));
        assert!(unlocked_in(CapeChoice::MAKO_BETA, Some(&beta)));
    }

    #[test]
    fn capes_have_thumbnails() {
        assert!(!CapeChoice::MAKO_BETA.thumbnail().is_empty());
        assert!(CapeChoice::NONE.thumbnail().is_empty());
    }

    #[test]
    fn names_round_trip_and_old_names_still_load() {
        for &choice in CapeChoice::listed().iter() {
            let text = serde_json::to_string(&choice).unwrap();
            assert_eq!(serde_json::from_str::<CapeChoice>(&text).unwrap(), choice);
        }
        let read = |text: &str| serde_json::from_str::<CapeChoice>(text).unwrap();
        assert_eq!(read("\"none\""), CapeChoice::NONE);
        assert_eq!(read("\"mako_beta\""), CapeChoice::MAKO_BETA);
        assert_eq!(read("\"contributor\""), CapeChoice::CONTRIBUTOR);
        assert_eq!(
            serde_json::to_string(&CapeChoice::CONTRIBUTOR).unwrap(),
            "\"contributor\""
        );
        assert_eq!(read("\"Not An Item!\""), CapeChoice::NONE);
    }

    #[test]
    fn an_unknown_saved_cape_is_kept_until_its_art_arrives() {
        let choice = serde_json::from_str::<CapeChoice>("\"test_saved_later\"").unwrap();
        assert_ne!(choice, CapeChoice::NONE);
        assert!(!choice.known());
        assert!(choice.texture().is_none());
        assert_eq!(&*choice.item().unwrap(), "test_saved_later");
        assert_eq!(
            serde_json::to_string(&choice).unwrap(),
            "\"test_saved_later\""
        );
        assert!(!CapeChoice::listed().contains(&choice));
        assert!(CapeChoice::intern("beta").is_none());
        assert!(CapeChoice::intern("none").is_none());
    }

    #[test]
    fn a_catalog_adds_replaces_and_removes_capes() {
        let png = BUILTIN[0].png;
        let mut registry = Registry::new();
        let builtins = registry.listed.len();
        let remote = |item: &str, label: &str, order: i64| {
            Entry::new(item.into(), Some(art(label, order, png, None)))
        };
        assert!(registry.apply(vec![
            remote("test_new", "New", 5),
            remote("mako_beta", "Beta Two", 100),
        ]));
        let new = *registry.index.get("test_new").unwrap();
        assert_eq!(registry.listed.len(), builtins + 1);
        assert_eq!(registry.listed.get(1), Some(&new));
        // the private cape is not in the Store
        assert_eq!(registry.store.len(), builtins - 1);
        assert_eq!(&*registry.store[0].name, "New cape");
        let beta = registry.entry(CapeChoice::MAKO_BETA).unwrap();
        assert_eq!(&*beta.art.as_ref().unwrap().label, "Beta Two");
        assert!(!registry.apply(vec![
            remote("test_new", "New", 5),
            remote("mako_beta", "Beta Two", 100),
        ]));

        assert!(registry.apply(Vec::new()));
        assert_eq!(registry.listed.len(), builtins);
        assert!(registry.entry(new).unwrap().art.is_none());
        assert_eq!(*registry.index.get("test_new").unwrap(), new);
        let beta = registry.entry(CapeChoice::MAKO_BETA).unwrap();
        assert_eq!(&*beta.art.as_ref().unwrap().label, "Mako Beta");
    }

    fn capes(n: u16) -> Vec<CapeChoice> {
        (1..=n).map(CapeChoice).collect()
    }

    fn frame(hd: &mut HdSlots, hard: &[CapeChoice], soft: &[CapeChoice], uploads: &mut Vec<u16>) {
        for &choice in hard {
            hd.want(choice, true);
        }
        for &choice in soft {
            hd.want(choice, false);
        }
        hd.assign(
            1,
            |choice| choice.0 != 99,
            |index, choice| {
                uploads.push(choice.0);
                usize::from(index) < HD_SLOTS
            },
        );
    }

    #[test]
    fn hd_slots_go_to_the_capes_on_screen() {
        let mut hd = HdSlots::new();
        let mut uploads = Vec::new();
        let all = capes(5);
        for _ in 0..HD_SLOTS {
            frame(&mut hd, &[], &all, &mut uploads);
        }
        assert_eq!(uploads, [1, 2, 3]);
        assert!(hd.want(all[3], false).is_none());

        frame(&mut hd, &[all[4]], &all, &mut uploads);
        assert_eq!(uploads.len(), 3);
        assert_eq!(hd.revoked.iter().filter(|&&r| r).count(), 1);
        assert_eq!(hd.slot_of(all[0]), None);

        frame(&mut hd, &[all[4]], &all, &mut uploads);
        assert_eq!(uploads.last(), Some(&5));
        assert!(hd.want(all[4], true).is_some());

        uploads.clear();
        for _ in 0..4 {
            frame(&mut hd, &[all[4]], &all, &mut uploads);
        }
        assert!(uploads.is_empty());
    }

    #[test]
    fn hd_slots_never_steal_from_capes_drawn_in_the_world() {
        let mut hd = HdSlots::new();
        let mut uploads = Vec::new();
        let all = capes(4);
        for _ in 0..4 {
            frame(&mut hd, &all, &[], &mut uploads);
        }
        assert_eq!(uploads, [1, 2, 3]);
        assert!(!hd.revoked.contains(&true));
        frame(&mut hd, &all[3..], &[], &mut uploads);
        assert_eq!(uploads.last(), Some(&4));
        assert!(hd.want(all[3], true).is_some());
    }

    #[test]
    fn capes_without_hd_art_or_that_fail_take_no_slot() {
        let mut hd = HdSlots::new();
        let mut uploads = Vec::new();
        frame(&mut hd, &[CapeChoice(99)], &[], &mut uploads);
        assert!(uploads.is_empty());
        hd.want(CapeChoice(7), true);
        hd.assign(1, |_| true, |_, _| false);
        hd.want(CapeChoice(7), true);
        hd.assign(1, |_| true, |_, _| panic!("a broken cape is tried again"));
        assert!(hd.slots.iter().all(Option::is_none));
        hd.revoke_all();
        assert!(hd.broken.is_empty());
    }

    #[test]
    fn the_owner_item_unlocks_everything_and_a_private_cape_stays_hidden_until_owned() {
        let owner = Owned::from_items([EVERYTHING]);
        assert!(owner.has("anything_future") && owner.has("ember_crown"));
        assert!(!Owned::from_items(["mako_beta"]).has("ember_crown"));
        let choice = CapeChoice::intern("ember_crown").unwrap();
        assert!(choice.meta().is_some_and(|m| m.source == Source::Private));
        assert!(
            !store_items()
                .iter()
                .any(|item| &*item.grant == "ember_crown")
        );
        assert!(CapeChoice::listed().contains(&choice));
        assert!(!unlocked_in(
            choice,
            Some(&Owned::from_items(["mako_beta"]))
        ));
        assert!(unlocked_in(choice, Some(&owner)));
    }
}
