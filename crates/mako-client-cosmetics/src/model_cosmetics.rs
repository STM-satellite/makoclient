use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock};
use std::time::Instant;

use anyhow::{Result, ensure};
use mako_render::{
    Animation, Attach, COSMETIC_TEXTURE_SIZE, COSMETIC_TEXTURES, CosmeticModel, WornModel,
};

use crate::cosmetics::{ItemMeta, valid_item};

const HALO_ITEM: &str = "hat_halo";
const SLOTS: usize = COSMETIC_TEXTURES as usize;
const MAX_ITEMS: usize = 512;
const MAX_REMOTE: usize = 4096;
const MAX_WANTS: usize = 64;
const MAX_BROKEN: usize = 64;
const UPLOADS_PER_PUMP: usize = 2;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];

#[allow(
    dead_code,
    reason = "read by the Locker and Store pages, which build on this API"
)]
#[derive(Debug, Clone, PartialEq)]
pub struct ModelItem {
    pub item: Arc<str>,
    pub label: Arc<str>,
    pub hint: Arc<str>,
    pub locked: Arc<str>,
    pub about: Arc<str>,
    pub order: i64,
    pub key: Arc<str>,
    pub attach: Attach,
    pub over_armour: bool,
    pub model: Arc<CosmeticModel>,
    pub texture: Arc<mako_assets::Image>,
    pub meta: ItemMeta,
}

fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || png[..8] != PNG_SIGNATURE {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((width, height))
}

pub fn read_art(
    item: &str,
    geometry: &[u8],
    png: &[u8],
    attach: Attach,
) -> Result<(CosmeticModel, mako_assets::Image)> {
    let side = 1..=COSMETIC_TEXTURE_SIZE;
    let sized = png_size(png).is_some_and(|(w, h)| side.contains(&w) && side.contains(&h));
    ensure!(
        sized,
        "the texture must be a PNG of at most {COSMETIC_TEXTURE_SIZE} x {COSMETIC_TEXTURE_SIZE} pixels"
    );
    let image = mako_assets::decode_png(png)?;
    let mut model = CosmeticModel::parse(geometry, attach, (image.width, image.height))?;
    model.tint_sparks(&image.rgba);
    if item == HALO_ITEM {
        model.animate_by_default(Animation::HALO);
    }
    Ok((model, image))
}

struct Registry {
    items: HashMap<Arc<str>, Arc<ModelItem>>,
    /// Every item of the catalog, in catalog order.
    all: Arc<[Arc<ModelItem>]>,
    /// What the Store and Locker list: `all` without the private items this player does not own.
    listed: Arc<[Arc<ModelItem>]>,
}

fn visible(all: &[Arc<ModelItem>]) -> Arc<[Arc<ModelItem>]> {
    let owned = crate::cosmetics::owned();
    all.iter()
        .filter(|item| {
            item.meta.source != crate::cosmetics::Source::Private
                || owned.as_ref().is_some_and(|owned| owned.has(&item.item))
        })
        .cloned()
        .collect()
}

/// Lists again after the owned items changed, so a private item shows once the player owns it.
pub fn refresh_listed() {
    let all = registry()
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .all
        .clone();
    let listed = visible(&all);
    let mut registry = registry().write().unwrap_or_else(PoisonError::into_inner);
    if Arc::ptr_eq(&registry.all, &all) {
        registry.listed = listed;
    }
}

fn registry() -> &'static RwLock<Registry> {
    static REGISTRY: OnceLock<RwLock<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        RwLock::new(Registry {
            items: HashMap::new(),
            all: Arc::from([]),
            listed: Arc::from([]),
        })
    })
}

pub fn apply(items: Vec<ModelItem>) {
    let mut listed: Vec<Arc<ModelItem>> = items.into_iter().take(MAX_ITEMS).map(Arc::new).collect();
    listed.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.item.cmp(&b.item)));
    let items = listed
        .iter()
        .map(|item| (item.item.clone(), item.clone()))
        .collect();
    let all: Arc<[Arc<ModelItem>]> = listed.into();
    let listed = visible(&all);
    {
        let mut registry = registry().write().unwrap_or_else(PoisonError::into_inner);
        registry.items = items;
        registry.all = all;
        registry.listed = listed;
    }
    slots().broken.clear();
}

pub fn get(item: &str) -> Option<Arc<ModelItem>> {
    let registry = registry().read().unwrap_or_else(PoisonError::into_inner);
    registry.items.get(item).cloned()
}

#[allow(
    dead_code,
    reason = "read by the Locker and Store pages, which build on this API"
)]
pub fn items() -> Arc<[Arc<ModelItem>]> {
    let registry = registry().read().unwrap_or_else(PoisonError::into_inner);
    registry.listed.clone()
}

static HAT: Mutex<Option<Arc<str>>> = Mutex::new(None);

fn hat_slot() -> MutexGuard<'static, Option<Arc<str>>> {
    HAT.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn set_hat(item: Option<&str>) {
    *hat_slot() = item.filter(|item| valid_item(item)).map(Arc::from);
}

pub fn hat() -> Option<Arc<str>> {
    hat_slot().clone()
}

pub fn effective_hat() -> Option<Arc<str>> {
    let item = hat()?;
    match crate::cosmetics::owned() {
        Some(owned) if !owned.has(&item) => None,
        _ => Some(item),
    }
}

fn remote() -> MutexGuard<'static, HashMap<u128, Arc<str>>> {
    static HATS: OnceLock<Mutex<HashMap<u128, Arc<str>>>> = OnceLock::new();
    HATS.get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

pub fn remember(asked: &[u128], hats: impl IntoIterator<Item = (u128, Arc<str>)>) {
    let mut known = remote();
    for uuid in asked {
        known.remove(uuid);
    }
    known.extend(hats);
    if known.len() > MAX_REMOTE {
        known.clear();
    }
}

pub fn hat_of(uuid: u128) -> Option<Arc<str>> {
    remote().get(&uuid).cloned()
}

struct Slots {
    held: [Option<Arc<str>>; SLOTS],
    used: [u64; SLOTS],
    wanted: Vec<Arc<ModelItem>>,
    broken: Vec<Arc<str>>,
    frame: u64,
}

static SLOT_STATE: Mutex<Slots> = Mutex::new(Slots::new());

fn slots() -> MutexGuard<'static, Slots> {
    SLOT_STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Slots {
    const fn new() -> Self {
        Self {
            held: [const { None }; SLOTS],
            used: [0; SLOTS],
            wanted: Vec::new(),
            broken: Vec::new(),
            frame: 1,
        }
    }

    fn slot_of(&self, key: &str) -> Option<usize> {
        self.held
            .iter()
            .position(|held| held.as_deref() == Some(key))
    }

    fn want(&mut self, item: &Arc<ModelItem>) -> Option<u16> {
        if let Some(at) = self.slot_of(&item.key) {
            self.used[at] = self.frame;
            return u16::try_from(at).ok();
        }
        let queued = self.wanted.iter().any(|wanted| wanted.key == item.key);
        if !queued && self.wanted.len() < MAX_WANTS && !self.broken.contains(&item.key) {
            self.wanted.push(item.clone());
        }
        None
    }

    fn pump(&mut self, mut budget: usize, mut upload: impl FnMut(u16, &ModelItem) -> bool) {
        let mut wanted = std::mem::take(&mut self.wanted);
        for item in &wanted {
            if budget == 0 {
                break;
            }
            if self.slot_of(&item.key).is_some() {
                continue;
            }
            let free = (0..SLOTS)
                .filter(|&at| self.used[at] != self.frame)
                .min_by_key(|&at| (self.held[at].is_some(), self.used[at]));
            let Some(at) = free else { break };
            budget -= 1;
            let uploaded = u16::try_from(at).is_ok_and(|index| upload(index, item.as_ref()));
            if uploaded {
                self.held[at] = Some(item.key.clone());
                self.used[at] = self.frame;
            } else if self.broken.len() < MAX_BROKEN {
                self.broken.push(item.key.clone());
            }
        }
        self.frame += 1;
        wanted.clear();
        self.wanted = wanted;
    }
}

static HATS_REPLACE_HELMETS: AtomicBool = AtomicBool::new(true);

pub fn set_hats_replace_helmets(on: bool) {
    HATS_REPLACE_HELMETS.store(on, Ordering::Relaxed);
}

pub fn hats_replace_helmets() -> bool {
    HATS_REPLACE_HELMETS.load(Ordering::Relaxed)
}

fn phase_of(model: &CosmeticModel, owner: u128) -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    model.animation().map_or(0.0, |animation| {
        let seconds = START.get_or_init(Instant::now).elapsed().as_secs_f64();
        animation.phase(seconds, owner)
    })
}

pub fn worn(item: &str) -> Option<WornModel> {
    worn_by(item, 0)
}

fn worn_by(item: &str, owner: u128) -> Option<WornModel> {
    let item = get(item)?;
    let texture = slots().want(&item)?;
    Some(WornModel {
        model: item.model.clone(),
        texture,
        over_armour: item.over_armour,
        replaces_helmet: hats_replace_helmets(),
        phase: phase_of(&item.model, owner),
    })
}

/// `owner` is the other player wearing the item, or 0 for the own player and previews.
pub fn wear(mesh: &mut mako_render::EntityMesh, item: Option<&str>, owner: u128) {
    if let Some(worn) = item.and_then(|item| worn_by(item, owner)) {
        mesh.wear(worn);
    }
}

pub fn pump(renderer: &mako_render::Renderer) {
    slots().pump(UPLOADS_PER_PUMP, |index, item| {
        renderer.set_cosmetic_texture(index, &item.texture)
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const GEOMETRY: &str = r#"{"format_version":"1.12.0","minecraft:geometry":[{"description":{"identifier":"geometry.t","texture_width":32,"texture_height":32},"bones":[{"name":"hat","cubes":[{"origin":[-4,32,-4],"size":[8,2,8],"uv":[0,0]}]}]}]}"#;

    fn item(key: &str) -> Arc<ModelItem> {
        let model = CosmeticModel::parse(GEOMETRY.as_bytes(), Attach::Head, (32, 32)).unwrap();
        Arc::new(ModelItem {
            item: key.into(),
            label: key.into(),
            hint: "".into(),
            locked: "".into(),
            about: "".into(),
            order: 0,
            key: key.into(),
            attach: Attach::Head,
            over_armour: false,
            model: Arc::new(model),
            texture: Arc::new(mako_assets::Image {
                width: 32,
                height: 32,
                rgba: vec![255; 32 * 32 * 4],
            }),
            meta: ItemMeta::default(),
        })
    }

    fn pump_all(slots: &mut Slots, budget: usize) -> Vec<(u16, Arc<str>)> {
        let mut uploads = Vec::new();
        slots.pump(budget, |index, item| {
            uploads.push((index, item.key.clone()));
            true
        });
        uploads
    }

    fn round(slots: &mut Slots, items: &[Arc<ModelItem>], budget: usize) -> Vec<(u16, Arc<str>)> {
        for item in items {
            slots.want(item);
        }
        pump_all(slots, budget)
    }

    fn full_house() -> (Slots, Vec<Arc<ModelItem>>) {
        let mut slots = Slots::new();
        let items: Vec<_> = (0..=SLOTS).map(|n| item(&format!("hat_{n}"))).collect();
        for _ in 0..SLOTS {
            round(&mut slots, &items[..SLOTS], 1);
        }
        (slots, items)
    }

    #[test]
    fn a_texture_is_uploaded_once_and_then_found() {
        let mut slots = Slots::new();
        let crown = item("crown");
        assert_eq!(slots.want(&crown), None);
        assert_eq!(slots.want(&crown), None);
        assert_eq!(slots.wanted.len(), 1);
        let uploads = pump_all(&mut slots, 2);
        assert_eq!(uploads, [(0u16, Arc::<str>::from("crown"))]);
        assert_eq!(slots.want(&crown), Some(0));
        assert!(pump_all(&mut slots, 2).is_empty());
    }

    #[test]
    fn the_budget_limits_uploads_and_the_rest_wait_for_the_next_round() {
        let mut slots = Slots::new();
        let items: Vec<_> = (0..3).map(|n| item(&format!("hat_{n}"))).collect();
        assert_eq!(round(&mut slots, &items, 2).len(), 2);
        assert_eq!(round(&mut slots, &items, 2).len(), 1);
        assert!(items.iter().all(|item| slots.want(item).is_some()));
    }

    #[test]
    fn the_slot_least_recently_drawn_is_reused() {
        let (mut slots, items) = full_house();
        for item in &items[1..SLOTS] {
            assert!(slots.want(item).is_some());
        }
        assert_eq!(slots.want(&items[SLOTS]), None);
        let uploads = pump_all(&mut slots, 1);
        assert_eq!(uploads, [(0u16, items[SLOTS].key.clone())]);
        assert_eq!(slots.want(&items[0]), None);
        assert_eq!(slots.want(&items[SLOTS]), Some(0));
    }

    #[test]
    fn a_slot_drawn_this_frame_is_never_taken() {
        let (mut slots, items) = full_house();
        for item in &items[..SLOTS] {
            assert!(slots.want(item).is_some());
        }
        assert_eq!(slots.want(&items[SLOTS]), None);
        assert!(pump_all(&mut slots, 1).is_empty());
    }

    #[test]
    fn a_failed_upload_is_not_tried_again() {
        let mut slots = Slots::new();
        let bad = item("bad");
        slots.want(&bad);
        slots.pump(1, |_, _| false);
        assert_eq!(slots.want(&bad), None);
        assert!(slots.wanted.is_empty());
    }

    #[test]
    fn remote_hats_follow_the_latest_answer() {
        let (a, b, c) = (0xa1_u128 << 100, 0xb2_u128 << 100, 0xc3_u128 << 100);
        remember(&[a, b], [(a, Arc::from("crown"))]);
        assert_eq!(hat_of(a).as_deref(), Some("crown"));
        assert_eq!(hat_of(b), None);
        remember(&[a, c], [(c, Arc::from("halo"))]);
        assert_eq!(hat_of(a), None);
        assert_eq!(hat_of(c).as_deref(), Some("halo"));
        remember(&[c], []);
        assert_eq!(hat_of(c), None);
    }

    #[test]
    fn the_chosen_hat_must_be_a_valid_item() {
        set_hat(Some("Bad Hat"));
        assert_eq!(hat(), None);
        set_hat(Some("mako_crown"));
        assert_eq!(hat().as_deref(), Some("mako_crown"));
        set_hat(None);
        assert_eq!(hat(), None);
    }

    #[test]
    fn art_needs_a_small_png_that_matches_the_geometry() {
        let mut big = PNG_SIGNATURE.to_vec();
        big.extend_from_slice(&[0; 8]);
        big.extend_from_slice(&65u32.to_be_bytes());
        big.extend_from_slice(&8u32.to_be_bytes());
        assert_eq!(png_size(&big), Some((65, 8)));
        assert!(read_art("hat", GEOMETRY.as_bytes(), &big, Attach::Head).is_err());
        assert_eq!(png_size(b"not a png at all, but long enough to read"), None);
        assert!(read_art("hat", GEOMETRY.as_bytes(), b"", Attach::Head).is_err());
    }

    #[test]
    fn a_private_hat_is_listed_only_once_the_player_owns_it() {
        let private = |key: &str| {
            let mut hat = Arc::unwrap_or_clone(item(key));
            hat.meta.source = crate::cosmetics::Source::Private;
            hat
        };
        let public = Arc::unwrap_or_clone(item("hat_public"));
        crate::cosmetics::set_owned(crate::cosmetics::Owned::from_items(["mako_beta"]));
        apply(vec![public, private("hat_mine"), private("hat_theirs")]);
        let names = || {
            items()
                .iter()
                .map(|hat| hat.item.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(), ["hat_public"]);
        assert!(
            get("hat_theirs").is_some(),
            "others wearing it still need the model"
        );
        crate::cosmetics::set_owned(crate::cosmetics::Owned::from_items(["hat_mine"]));
        assert!(names().contains(&"hat_mine".to_owned()));
        assert!(!names().contains(&"hat_theirs".to_owned()));
    }
}
