use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_auth::CoinStatus;
use mako_render::{Color, Renderer, Ui, Weight, rgb, rgba};

use super::locker::{
    COIN, COIN_RIM, CapeRow, Pill, PillIcon, ROW_GAP, TILE_H, TILE_RADIUS, TILE_W, category_icon,
    pill_width, tile,
};
use super::{
    CLAIM_ERROR, Hit, ModMenu, STORE_BUTTON_H, STORE_CLAIM_H, STORE_CLAIM_W, StoreField, StoreView,
    TEXT, TextBox, alpha, centered_text, close_icon, contains_query, fit, search_icon,
    search_query, wrap,
};
use crate::coins::Buy;
use crate::cosmetics::{CapeChoice, CreatorLinks, ItemMeta, Source};
use crate::mod_preview::LockerPreview;
use crate::store::{Item, Offer};
use crate::widgets::Rect;

struct Entry {
    name: Arc<str>,
    about: Arc<str>,
    offer: Offer,
    cape: Option<CapeChoice>,
    hat: Option<Arc<str>>,
    owned: bool,
    equipped: bool,
    meta: Option<ItemMeta>,
    how: Arc<str>,
    id: Arc<str>,
    sub: Cow<'static, str>,
}

fn entry_total(items: &[Item]) -> usize {
    items.len() + crate::model_cosmetics::items().len()
}

fn creator_name(meta: &ItemMeta) -> Option<Arc<str>> {
    let id = meta.creator.clone()?;
    let creators = crate::cosmetics::creators();
    Some(
        creators
            .iter()
            .find(|creator| creator.id == id)
            .map_or(id, |creator| creator.name.clone()),
    )
}

fn sub_line(meta: Option<&ItemMeta>, hat: bool) -> Cow<'static, str> {
    match meta.and_then(creator_name) {
        Some(name) => Cow::Owned(format!("by {name}")),
        None if hat => Cow::Borrowed("Hat"),
        None => Cow::Borrowed("Cape"),
    }
}

fn entry_at(items: &[Item], index: usize) -> Option<Entry> {
    if let Some(item) = items.get(index) {
        let owned = item.owned();
        let how = match item.cape {
            Some(cape) if owned => cape.hint(),
            Some(cape) => cape.locked_hint(),
            None => Arc::from(item.note()),
        };
        let meta = item.cape.and_then(|cape| cape.meta());
        return Some(Entry {
            name: item.name.clone(),
            about: item.about.clone(),
            offer: item.offer,
            cape: item.cape,
            hat: None,
            owned,
            equipped: owned && item.cape.is_some_and(|c| crate::cosmetics::current() == c),
            sub: sub_line(meta.as_ref(), false),
            meta,
            how,
            id: item.grant.clone(),
        });
    }
    let hats = crate::model_cosmetics::items();
    let hat = hats.get(index.checked_sub(items.len())?)?;
    let owned = crate::cosmetics::owned().is_some_and(|owned| owned.has(&hat.item));
    let offer = match (hat.meta.source, hat.meta.price_coins) {
        (Source::Coins, Some(price)) => Offer::Coins(price),
        (Source::Free, _) => Offer::Free,
        _ => Offer::Code,
    };
    Some(Entry {
        name: hat.label.clone(),
        about: hat.about.clone(),
        offer,
        cape: None,
        hat: Some(hat.item.clone()),
        owned,
        equipped: crate::model_cosmetics::effective_hat().as_deref() == Some(&*hat.item),
        sub: sub_line(Some(&hat.meta), true),
        meta: Some(hat.meta.clone()),
        id: hat.item.clone(),
        how: if owned {
            hat.hint.clone()
        } else {
            hat.locked.clone()
        },
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    Newest,
    Price,
    Name,
}

impl Sort {
    pub(super) fn next(self) -> Self {
        match self {
            Self::Newest => Self::Price,
            Self::Price => Self::Name,
            Self::Name => Self::Newest,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Newest => "Sort: Newest",
            Self::Price => "Sort: Price",
            Self::Name => "Sort: Name",
        }
    }

    fn order(self, a: &Entry, b: &Entry) -> Ordering {
        match self {
            Self::Newest => b.added().cmp(&a.added()),
            Self::Price => a.price().cmp(&b.price()),
            Self::Name => a.name.cmp(&b.name),
        }
    }
}

impl Entry {
    fn added(&self) -> Option<&str> {
        self.meta.as_ref()?.added.as_deref()
    }

    /// Free first, then by coins, then what only a code unlocks.
    fn price(&self) -> u32 {
        match self.offer {
            Offer::Free => 0,
            Offer::Coins(amount) => amount,
            Offer::Code => u32::MAX,
        }
    }

    fn animated(&self) -> bool {
        self.cape
            .and_then(CapeChoice::hd)
            .is_some_and(|hd| hd.animated())
    }
}

fn plural(count: u32, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 { one } else { many }
}

fn streak_line(status: &CoinStatus) -> String {
    let next = crate::coins::label(status.next_daily_coins);
    if status.daily_claimed {
        let days = plural(status.streak, "day", "days");
        format!("{} {days} in a row, +{next} tomorrow", status.streak)
    } else {
        format!("+{next} waiting for you")
    }
}

/// The server's own amounts for the first two rows of `EARN`, so they are right without a client update.
fn earn_text(row: usize, status: &CoinStatus) -> Option<String> {
    let rule = |id: &str| status.earn.iter().find(|rule| rule.id == id);
    match row {
        0 => {
            let rule = rule("daily")?;
            let (coins, step, max) = (rule.coins?, rule.step?, rule.max?);
            Some(format!(
                "Open Mako every day: {coins} coins, {step} more for each day in a row, up to {max}."
            ))
        }
        1 => {
            let rule = rule("playtime")?;
            let (coins, minutes, cap) = (rule.coins?, rule.per_minutes?, rule.max_per_day?);
            Some(format!(
                "{coins} coins for every {minutes} minutes you play, up to {cap} a day."
            ))
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Footer {
    Equip,
    TakeOff,
    Redeem,
    Buying,
    Bought,
    Confirm(u32),
    Buy(u32),
    Short { price: u32, balance: u64 },
    SignIn,
    Included,
}

fn footer(entry: &Entry, confirm: bool, buy: &Buy, balance: Option<u64>) -> Footer {
    if entry.owned {
        return if entry.equipped {
            Footer::TakeOff
        } else {
            Footer::Equip
        };
    }
    let price = match entry.offer {
        Offer::Code => return Footer::Redeem,
        Offer::Free => return Footer::Included,
        Offer::Coins(price) => price,
    };
    match buy {
        Buy::Requested(item) | Buy::Sending(item) if **item == *entry.id => return Footer::Buying,
        Buy::Done { item, .. } if **item == *entry.id => return Footer::Bought,
        _ => {}
    }
    match balance {
        None => Footer::SignIn,
        Some(balance) if balance < u64::from(price) => Footer::Short { price, balance },
        Some(_) if confirm => Footer::Confirm(price),
        Some(_) => Footer::Buy(price),
    }
}

/// Too soon after the question to be an answer to it.
fn is_double_click(since_asked: Duration) -> bool {
    since_asked < CONFIRM_GUARD
}

fn buy_message(buy: &Buy) -> Option<Cow<'static, str>> {
    match buy {
        Buy::NotEnough { price, balance } => Some(Cow::Owned(format!(
            "That costs {} coins and you have {}.",
            crate::coins::label(*price),
            crate::coins::label(*balance)
        ))),
        Buy::NotForSale => Some(Cow::Borrowed("This item is not for sale right now.")),
        Buy::Owned => Some(Cow::Borrowed("You already own this item.")),
        Buy::Failed(text) => Some(Cow::Borrowed(text)),
        Buy::Idle | Buy::Requested(_) | Buy::Sending(_) | Buy::Done { .. } => None,
    }
}

fn matches_chip(entry: &Entry, chip: usize) -> bool {
    match chip {
        CHIP_CAPES => entry.hat.is_none(),
        CHIP_HATS => entry.hat.is_some(),
        CHIP_ANIMATED => entry.animated(),
        CHIP_LIMITED => entry.meta.as_ref().is_some_and(|meta| {
            meta.tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case("limited"))
        }),
        CHIP_OWNED => entry.owned,
        _ => true,
    }
}

fn matches_query(entry: &Entry, query: &str) -> bool {
    query.split(' ').all(|word| {
        contains_query(&entry.name, word)
            || contains_query(&entry.sub, word)
            || contains_query(if entry.hat.is_some() { "hat" } else { "cape" }, word)
            || entry
                .meta
                .as_ref()
                .is_some_and(|meta| meta.tags.iter().any(|tag| contains_query(tag, word)))
    })
}

pub(super) fn open_creator_link(creator: usize, link: usize) {
    let creators = crate::cosmetics::creators();
    let Some(url) = creators
        .get(creator)
        .and_then(|creator| creator_links(&creator.links)[link.min(3)].1.clone())
    else {
        return;
    };
    open_link(&url);
}

pub(super) fn open_discord() {
    open_link(DISCORD_URL);
}

fn open_link(url: &str) {
    if let Err(error) = crate::links::open(url) {
        log::warn!("cannot open the link: {error}");
    }
}

fn creator_links(links: &CreatorLinks) -> [(&'static str, Option<Arc<str>>); 4] {
    [
        ("YouTube", links.youtube.clone()),
        ("TikTok", links.tiktok.clone()),
        ("Twitch", links.twitch.clone()),
        ("Discord", links.discord.clone()),
    ]
}

pub(super) const SLIDE_SECONDS: f32 = 5.0;
const OK: u32 = 0x3fcf8e;
const CONFIRM_GUARD: Duration = Duration::from_millis(500);
const HERO_H: f32 = 112.0;
const PRICE_SIZE: f32 = 10.0;
const CAT_H: f32 = 52.0;
const STRIP_H: f32 = 38.0;
const COLLECTION_H: f32 = 36.0;
const CHIPS: [&str; 6] = ["All", "Capes", "Hats", "Animated", "Limited", "Owned"];
const CHIP_CAPES: usize = 1;
pub(super) const CHIP_HATS: usize = 2;
const CHIP_ANIMATED: usize = 3;
const CHIP_LIMITED: usize = 4;
const CHIP_OWNED: usize = 5;
const SEARCH_W: f32 = 130.0;
const SEARCH_H: f32 = 12.0;
const SORT_W: f32 = 52.0;
const TRAIL_MAX: usize = 16;
const HERO_PLAYER_FADE: f32 = 24.0;
const DISCORD_URL: &str = "https://discord.gg/nRaSdfs26F";
const BAR_H: f32 = 14.0;
const TABS: [&str; 4] = ["Home", "Explore", "Collections", "Creators"];
const SOON: [(&str, usize); 5] = [
    ("Wings", 1),
    ("Bodywear", 5),
    ("Pets", 6),
    ("Emotes", 8),
    ("Auras", 7),
];
const EARN: [(&str, &str); 5] = [
    (
        "Daily reward",
        "Open Mako every day. Your streak grows, and so does the reward.",
    ),
    (
        "Playing time",
        "Earn coins while you play. A daily cap keeps it fair for everyone.",
    ),
    (
        "Bug reports",
        "Report a bug on GitHub or Discord and we send you coins.",
    ),
    (
        "Creator codes",
        "Use the code of a creator you like to get coins and support them.",
    ),
    (
        "Events",
        "Join Mako events for bonus coins and limited capes.",
    ),
];

pub(super) fn faint_corner_edge(ui: &mut Ui, rect: Rect, color: Color, radius: f32) {
    const ARM_STEPS: usize = 4;
    const ARC_STEPS: usize = 4;
    const REACH: f32 = 0.35;
    const WIDTH: f32 = 0.6;
    const POINTS: usize = 2 * ARM_STEPS + ARC_STEPS + 1;
    let half = WIDTH / 2.0;
    let r = radius - half;
    let arm_x = (rect.w - 2.0 * radius) * REACH;
    let arm_y = (rect.h - 2.0 * radius) * REACH;
    let (cx, cy) = (rect.x + radius, rect.y + radius);
    let mut path = [(0.0_f32, 0.0_f32); POINTS];
    for (i, point) in path.iter_mut().enumerate().take(ARM_STEPS + 1) {
        *point = (
            cx + arm_x * (1.0 - i as f32 / ARM_STEPS as f32),
            rect.y + half,
        );
    }
    for j in 1..=ARC_STEPS {
        let angle = -std::f32::consts::FRAC_PI_2 * (1.0 + j as f32 / ARC_STEPS as f32);
        path[ARM_STEPS + j] = (cx + r * angle.cos(), cy + r * angle.sin());
    }
    for i in 1..=ARM_STEPS {
        path[ARM_STEPS + ARC_STEPS + i] = (rect.x + half, cy + arm_y * i as f32 / ARM_STEPS as f32);
    }
    let mid = (POINTS - 1) as f32 / 2.0;
    let mirror = |(x, y): (f32, f32)| {
        (
            2.0 * cx + (rect.w - 2.0 * radius) - x,
            2.0 * cy + (rect.h - 2.0 * radius) - y,
        )
    };
    for k in 0..POINTS - 1 {
        let fade = 1.0 - ((k as f32 + 0.5 - mid).abs() / mid);
        let c = alpha(color, fade);
        ui.line(path[k], path[k + 1], WIDTH, c);
        ui.line(mirror(path[k]), mirror(path[k + 1]), WIDTH, c);
    }
}

const AVATAR_SLOTS: usize = 12;
const AVATAR_BASE: u16 = crate::importer::PEAKSTONE_ICON_BASE - AVATAR_SLOTS as u16;
const NO_SLOT: u16 = u16::MAX;
const HOP_SECONDS: f32 = 2.4;
const HOP_LIFT: f32 = 2.4;
const HOP_KEYS: [(f32, f32, f32, f32); 6] = [
    (0.0, 0.0, 1.0, 1.0),
    (0.6, 0.0, 1.0, 1.0),
    (0.7, 0.0, 1.06, 0.94),
    (0.8, -HOP_LIFT, 0.97, 1.03),
    (0.9, 0.0, 1.03, 0.97),
    (1.0, 0.0, 1.0, 1.0),
];

fn hop(time: f32) -> (f32, f32, f32) {
    let t = (time % HOP_SECONDS) / HOP_SECONDS;
    for pair in HOP_KEYS.windows(2) {
        let ((t0, l0, x0, y0), (t1, l1, x1, y1)) = (pair[0], pair[1]);
        if t >= t0 && t <= t1 {
            let k = (t - t0) / (t1 - t0);
            return (l0 + (l1 - l0) * k, x0 + (x1 - x0) * k, y0 + (y1 - y0) * k);
        }
    }
    (0.0, 1.0, 1.0)
}

fn share_bar(ui: &mut Ui, bar: Rect, share: f32) {
    ui.rect(bar.x, bar.y, bar.w, bar.h, rgba(0xffffff, 0.1), bar.h / 2.0);
    let filled = bar.w * share.clamp(0.0, 1.0);
    if filled >= bar.h {
        ui.rect(bar.x, bar.y, filled, bar.h, rgb(COIN), bar.h / 2.0);
    }
}

fn coin(ui: &mut Ui, (cx, cy): (f32, f32), d: f32) {
    ui.rect(cx - d / 2.0, cy - d / 2.0, d, d, rgb(COIN), d / 2.0);
    let inner = d * 0.5;
    ui.rect(
        cx - inner / 2.0,
        cy - inner / 2.0,
        inner,
        inner,
        rgb(COIN_RIM),
        inner / 2.0,
    );
}

impl ModMenu {
    pub(super) fn draw_store(&mut self, ui: &mut Ui, body: Rect, gui_scale: f32) {
        let items = crate::store::items();
        self.draw_store_bar(ui, Rect::new(body.x, body.y, body.w, BAR_H));
        let view = Rect::new(
            body.x,
            body.y + BAR_H + 10.0,
            body.w,
            (body.h - BAR_H - 10.0).max(0.0),
        );
        match self.store_view {
            StoreView::Home => self.draw_store_home(ui, view, &items, gui_scale),
            StoreView::Explore => self.draw_store_explore(ui, view, &items, gui_scale),
            StoreView::Collections => self.draw_store_collections(ui, view),
            StoreView::Collection(index) => {
                self.draw_store_collection(ui, view, &items, index, gui_scale)
            }
            StoreView::Creators => self.draw_store_creators(ui, view),
            StoreView::Creator(index) => {
                self.draw_store_creator(ui, view, &items, index, gui_scale)
            }
            StoreView::Detail(index) => {
                self.draw_store_detail(ui, view, &items, index, gui_scale);
            }
            StoreView::Coins => self.draw_store_coins(ui, view),
        }
        ui.split_for_models();
    }

    fn draw_store_bar(&mut self, ui: &mut Ui, bar: Rect) {
        let size = 5.8;
        let ty = bar.y + (bar.h - ui.line_height(size)) / 2.0;
        let mut x = bar.x + 7.0;
        let active = match self.store_view {
            StoreView::Home => Some(0),
            StoreView::Explore => Some(1),
            StoreView::Collections | StoreView::Collection(_) => Some(2),
            StoreView::Creators | StoreView::Creator(_) => Some(3),
            _ => None,
        };
        let no_collections = crate::cosmetics::collections().is_empty();
        for (i, label) in TABS.into_iter().enumerate() {
            if i == 2 && no_collections {
                continue;
            }
            let hit = Hit::StoreTab(i);
            let w = ui.text_width(label, size, Weight::SemiBold);
            let rect = Rect::new(x - 7.0, bar.y, w + 14.0, bar.h);
            let on = active == Some(i);
            if on {
                ui.rect(rect.x, rect.y, rect.w, rect.h, self.palette.control, 5.0);
            }
            let color = if on || self.is_hovered(hit) {
                rgb(TEXT)
            } else {
                self.palette.muted
            };
            ui.text(x, ty, label, size, Weight::SemiBold, color);
            if self.is_focused(hit) {
                super::outline(ui, rect, self.palette.accent, 5.0);
            }
            self.push(rect, hit);
            x += w + 17.0;
        }
        let coins = crate::coins::balance();
        let balance = coins.map_or(Cow::Borrowed("Not signed in"), |coins| {
            Cow::Owned(crate::coins::label(coins))
        });
        let balance_w = ui.text_width(&balance, size, Weight::SemiBold);
        let plus_w = if coins.is_some() { 7.0 } else { 0.0 };
        let text_w = balance_w + plus_w;
        let d = 8.0;
        let pill_w = d + text_w + 15.0;
        let pill = Rect::new(bar.x + bar.w - pill_w, bar.y, pill_w, bar.h);
        let hit = Hit::StoreCoins;
        let fill = if self.is_hovered(hit) {
            self.palette.control_hover
        } else {
            self.palette.control
        };
        ui.rect(pill.x, pill.y, pill.w, pill.h, fill, pill.h / 2.0);
        coin(ui, (pill.x + 5.0 + d / 2.0, pill.y + pill.h / 2.0), d);
        ui.text(
            pill.x + 8.0 + d,
            pill.y + (pill.h - ui.line_height(size)) / 2.0,
            &balance,
            size,
            Weight::SemiBold,
            rgb(TEXT),
        );
        if coins.is_some() {
            let (px, py) = (pill.x + 8.0 + d + balance_w + 5.5, pill.y + pill.h / 2.0);
            let muted = self.palette.muted;
            ui.line((px - 2.0, py), (px + 2.0, py), 0.9, muted);
            ui.line((px, py - 2.0), (px, py + 2.0), 0.9, muted);
        }
        if self.is_focused(hit) {
            super::outline(ui, pill, self.palette.accent, pill.h / 2.0);
        }
        self.push(pill, hit);
        let room = pill.x - 8.0 - x - 8.0;
        let claim_w = STORE_CLAIM_W.min(150.0).min(room);
        if claim_w >= 90.0 {
            let claim = Rect::new(
                pill.x - 8.0 - claim_w,
                bar.y + (bar.h - STORE_CLAIM_H) / 2.0,
                claim_w,
                STORE_CLAIM_H,
            );
            self.draw_claim(ui, claim);
        }
    }

    fn finish_scroll(&mut self, ui: &mut Ui, view: Rect, end: f32, offset: f32) {
        self.set_clip(ui, None);
        let content = end + offset - view.y;
        self.list_scroll.set_max(content - view.h);
        self.scrollbar(
            ui,
            Rect::new(view.x + view.w - 2.5, view.y, 2.5, view.h),
            self.list_scroll,
            content,
        );
    }

    fn label(&self, ui: &mut Ui, x: f32, y: f32, text: &str) -> f32 {
        ui.text(x + 1.0, y, text, 6.0, Weight::SemiBold, rgb(TEXT));
        y + ui.line_height(6.0) + 4.0
    }

    pub(super) fn reset_store(&mut self) {
        self.store_view = StoreView::Home;
        self.store_zoom = 1.0;
        self.store_chip = 0;
        self.store_field = StoreField::Idle;
        self.store_trail.clear();
        self.store_confirm = None;
        self.store_search.clear();
        self.refresh_store_search();
        crate::coins::clear_buy();
    }

    pub(super) fn refresh_store_search(&mut self) {
        self.store_search_text = self.store_search.text();
        self.store_query = search_query(&self.store_search_text);
        self.list_scroll.reset();
        self.focus = None;
    }

    pub(super) fn enter_store(&mut self, view: StoreView) {
        self.leave_item();
        let tab = matches!(
            view,
            StoreView::Home | StoreView::Explore | StoreView::Collections | StoreView::Creators
        );
        if tab {
            self.store_trail.clear();
        }
        if view != StoreView::Home && self.store_view != view {
            let from = if tab {
                (StoreView::Home, 0.0)
            } else {
                (self.store_view, self.list_scroll.offset())
            };
            if self.store_trail.len() >= TRAIL_MAX {
                self.store_trail.remove(0);
            }
            self.store_trail.push(from);
        }
        self.store_view = view;
        self.list_scroll.reset();
    }

    /// One step back inside the Store. `false` on its first page, where the menu itself goes back.
    pub(super) fn store_back(&mut self) -> bool {
        self.leave_item();
        let listed = matches!(self.store_view, StoreView::Home | StoreView::Explore);
        if listed && !self.store_search.is_empty() {
            self.store_search.clear();
            self.store_field = StoreField::Idle;
            self.refresh_store_search();
            return true;
        }
        if self.store_view == StoreView::Home {
            return false;
        }
        let (view, offset) = self.store_trail.pop().unwrap_or((StoreView::Home, 0.0));
        self.store_view = view;
        self.list_scroll.jump(offset);
        true
    }

    fn leave_item(&mut self) {
        self.store_confirm = None;
        crate::coins::clear_buy();
    }

    pub(super) fn cancel_store_buy(&mut self) {
        self.store_confirm = None;
    }

    fn confirms(&self, index: usize) -> bool {
        self.store_confirm.is_some_and(|(asked, _)| asked == index)
    }

    pub(super) fn open_store_item(&mut self, index: usize) {
        self.enter_store(StoreView::Detail(index));
        self.reset_store_preview();
    }

    /// Capes are shown from behind, hats from the front.
    pub(super) fn reset_store_preview(&mut self) {
        let hat = matches!(self.store_view, StoreView::Detail(index)
            if index >= crate::store::items().len());
        self.store_zoom = 1.0;
        self.locker_yaw = super::locker::start_yaw(hat);
    }

    pub fn set_store_query(&mut self, query: &str) {
        self.store_search.set(query);
        self.store_field = StoreField::Search;
        self.refresh_store_search();
    }

    pub fn open_store_hat(&mut self, item: &str, confirm: bool) {
        let hats = crate::model_cosmetics::items();
        if let Some(at) = hats.iter().position(|hat| &*hat.item == item) {
            let index = crate::store::items().len() + at;
            self.open_store_item(index);
            if confirm {
                self.buy_store_item(index);
            }
        }
    }

    /// The first press asks, the second one buys. A double click only asks.
    pub(super) fn buy_store_item(&mut self, index: usize) {
        let Some(entry) = entry_at(&crate::store::items(), index) else {
            return;
        };
        let confirm = self.confirms(index);
        match footer(
            &entry,
            confirm,
            &crate::coins::buy_state(),
            crate::coins::balance(),
        ) {
            Footer::Buy(_) => {
                crate::coins::clear_buy();
                self.store_confirm = Some((index, Instant::now()));
            }
            Footer::Confirm(_) => {
                let asked = self.store_confirm.map(|(_, at)| at.elapsed());
                if asked.is_some_and(is_double_click) {
                    return;
                }
                self.store_confirm = None;
                crate::coins::request_buy(&entry.id);
            }
            _ => {}
        }
    }

    fn draw_store_home(&mut self, ui: &mut Ui, view: Rect, items: &[Item], gui_scale: f32) {
        let offset = self.list_scroll.offset();
        let mut y = view.y - offset;
        let w = view.w - 4.0;
        self.set_clip(ui, Some(view));
        if !self.store_query.is_empty() {
            let end = self.draw_store_listing(ui, view, y, items, gui_scale);
            self.finish_scroll(ui, view, end + 4.0, offset);
            return;
        }
        self.draw_store_hero(ui, Rect::new(view.x, y, w, HERO_H), view, items, gui_scale);
        y += HERO_H + 6.0;
        y = self.draw_store_listing(ui, view, y, items, gui_scale) + 10.0;
        y = self.draw_coins_strip(ui, Rect::new(view.x, y, w, STRIP_H)) + 10.0;
        y = self.label(ui, view.x, y, "Categories");
        y = self.draw_store_categories(ui, Rect::new(view.x, y, w, CAT_H), view, items, gui_scale);
        y += 10.0;
        y = self.label(ui, view.x, y, "Creators");
        y = self.draw_creators(ui, view, y);
        self.finish_scroll(ui, view, y + 4.0, offset);
    }

    /// Filters, sorting and search over the grid of items, as Home and Explore show them.
    fn draw_store_listing(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        y: f32,
        items: &[Item],
        gui_scale: f32,
    ) -> f32 {
        let w = view.w - 4.0;
        let search_w = SEARCH_W.min(w);
        let search = Rect::new(view.x + w - search_w, y, search_w, SEARCH_H);
        self.draw_store_search(ui, view, search);
        let sort = Rect::new(search.x - 4.0 - SORT_W, y, SORT_W, SEARCH_H);
        let chips_end = self.draw_store_chips(ui, y, view, items, sort.x - 4.0);
        if chips_end <= sort.x && sort.x >= view.x {
            let hit = Hit::StoreSort;
            let hot = self.is_hovered(hit);
            ui.rect(sort.x, sort.y, sort.w, sort.h, tile(hot), 5.0);
            centered_text(
                ui,
                sort,
                self.store_sort.label(),
                4.8,
                Weight::SemiBold,
                self.palette.muted,
            );
            if self.is_focused(hit) {
                super::outline(ui, sort, self.palette.accent, 5.0);
            }
            self.push(sort, hit);
        }
        let chip = self.store_chip;
        self.draw_store_rows(ui, view, y + SEARCH_H + 6.0, items, (chip, None), gui_scale)
    }

    fn draw_store_search(&mut self, ui: &mut Ui, view: Rect, rect: Rect) {
        if rect.y + rect.h <= view.y || rect.y >= view.y + view.h {
            return;
        }
        let hit = Hit::StoreSearch;
        TextBox {
            edit: &self.store_search,
            text: &self.store_search_text,
            hint: "Search the Store",
            hovered: self.is_hovered(hit),
            left: 15.0,
            caret: self.store_field == StoreField::Search,
        }
        .draw(ui, rect, &self.palette);
        let cy = rect.y + rect.h / 2.0;
        search_icon(ui, (rect.x + 8.0, cy - 0.5), 2.3, self.palette.muted);
        self.push(rect, hit);
        if !self.store_search.is_empty() {
            let clear = Rect::new(rect.x + rect.w - rect.h, rect.y, rect.h, rect.h);
            let hit = Hit::StoreSearchClear;
            let color = if self.is_hovered(hit) || self.is_focused(hit) {
                rgb(TEXT)
            } else {
                self.palette.muted
            };
            close_icon(ui, (clear.x + clear.w / 2.0, cy), 2.0, color);
            self.push(clear, hit);
        }
    }

    fn draw_store_hero(
        &mut self,
        ui: &mut Ui,
        hero: Rect,
        view: Rect,
        items: &[Item],
        gui_scale: f32,
    ) {
        if hero.y + hero.h <= view.y || hero.y >= view.y + view.h {
            return;
        }
        let capes = items
            .iter()
            .filter(|item| item.cape.is_some())
            .count()
            .min(3);
        if capes == 0 {
            return;
        }
        let slide = self.store_slide % capes;
        let Some((index, item)) = items
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, item)| item.cape.is_some())
            .nth(slide)
        else {
            return;
        };
        ui.rect(hero.x, hero.y, hero.w, hero.h, tile(false), 10.0);
        let pad = 14.0;
        let text_w = hero.w * 0.5 - pad;
        let eyebrow = if slide == 0 { "NEW" } else { "FEATURED" };
        let meta = item.cape.and_then(|cape| cape.meta());
        let by = meta.as_ref().and_then(creator_name);
        let mut y = hero.y + 14.0;
        ui.text(
            hero.x + pad,
            y,
            eyebrow,
            4.4,
            Weight::SemiBold,
            self.palette.muted,
        );
        y += ui.line_height(4.4) + 2.0;
        let name = fit(ui, &item.name, 13.0, Weight::SemiBold, text_w);
        ui.text(hero.x + pad, y, &name, 13.0, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(13.0) + 1.0;
        if let Some(by) = by {
            let line = fit(ui, &format!("by {by}"), 5.0, Weight::Regular, text_w);
            ui.text(hero.x + pad, y, &line, 5.0, Weight::Regular, rgb(0xcfd9ea));
            y += ui.line_height(5.0);
        }
        y += 3.0;
        for line in wrap(ui, &item.about, 5.2, text_w).iter().take(3) {
            ui.text(
                hero.x + pad,
                y,
                line,
                5.2,
                Weight::Regular,
                self.palette.muted,
            );
            y += ui.line_height(5.2);
        }
        let button = Rect::new(hero.x + pad, hero.y + hero.h - 25.0, 40.0, 12.0);
        let hit = Hit::StoreCard(index);
        let fill = if self.is_hovered(hit) {
            self.palette.action_hover
        } else {
            self.palette.action
        };
        ui.rect(button.x, button.y, button.w, button.h, fill, 6.0);
        centered_text(ui, button, "View", 5.2, Weight::SemiBold, rgb(TEXT));
        self.push(button, hit);
        if let Some(entry) = entry_at(items, index) {
            let cy = button.y + button.h / 2.0;
            self.draw_offer(ui, button.x + button.w + 6.0, cy, &entry);
        }
        let h = hero.h - 8.0;
        let rect = Rect::new(
            hero.x + hero.w * 0.82 - h * 0.4,
            hero.y + (hero.h - h) / 2.0,
            h * 0.8,
            h,
        );
        if let Some(cape) = item.cape {
            self.cape_thumb(ui, cape, rect);
            self.draw_hero_player(ui, hero, view, cape, gui_scale);
        }
        for n in 0..capes {
            let shown = if n == slide { 0.95 } else { 0.25 };
            let dot = Rect::new(
                hero.x + hero.w - pad - (capes - n) as f32 * 7.0,
                hero.y + hero.h - 12.0,
                3.0,
                3.0,
            );
            ui.rect(dot.x, dot.y, dot.w, dot.h, rgba(0xffffff, shown), 1.5);
            self.push(
                Rect::new(dot.x - 2.0, dot.y - 3.0, 7.0, 9.0),
                Hit::StoreSlide(n),
            );
        }
    }

    /// The player's own character with the cape on. It is drawn over the whole menu and cannot be clipped,
    /// so it shrinks away while the banner scrolls out.
    fn draw_hero_player(
        &mut self,
        ui: &Ui,
        hero: Rect,
        view: Rect,
        cape: CapeChoice,
        gui_scale: f32,
    ) {
        let hidden = (view.y - hero.y).max(hero.y + hero.h - view.y - view.h);
        let shown = 1.0 - (hidden.max(0.0) / HERO_PLAYER_FADE);
        if shown <= 0.0 {
            return;
        }
        let hat = crate::model_cosmetics::effective_hat();
        let room = if hat.is_some() { 0.68 } else { 0.86 };
        let sway = (self.cape_clock * 0.5).sin() * 16.0;
        self.locker_preview = Some(LockerPreview::new(
            ui,
            (
                hero.x + hero.w * 0.64,
                (hero.y + hero.h * 0.94).min(view.y + view.h),
            ),
            hero.h * room * shown,
            super::locker::START_YAW + sway,
            cape,
            gui_scale,
        ));
        self.preview_hat = hat;
    }

    fn draw_store_categories(
        &mut self,
        ui: &mut Ui,
        row: Rect,
        view: Rect,
        items: &[Item],
        gui_scale: f32,
    ) -> f32 {
        let gap = 4.0;
        let cell_w = (row.w - 6.0 * gap) / 7.0;
        let cape = items.iter().rev().find_map(|item| item.cape);
        let hats = crate::model_cosmetics::items();
        let names = [
            "Capes", "Hats", "Wings", "Bodywear", "Pets", "Emotes", "Auras",
        ];
        for (n, label) in names.into_iter().enumerate() {
            let cell = Rect::new(row.x + n as f32 * (cell_w + gap), row.y, cell_w, row.h);
            let live = n == 0 || (n == 1 && !hats.is_empty());
            let hit = Hit::StoreCategory(if n == 0 { CHIP_CAPES } else { CHIP_HATS });
            let hot = live && self.is_hovered(hit);
            let fill = if hot { tile(true) } else { tile(false) };
            ui.rect(cell.x, cell.y, cell.w, cell.h, fill, 8.0);
            let pic = Rect::new(cell.x + 4.0, cell.y + 3.0, cell.w - 8.0, 28.0);
            let dim = alpha(self.palette.muted, 0.45);
            if n == 0 {
                if let Some(cape) = cape {
                    self.cape_thumb(ui, cape, pic);
                }
            } else if n == 1 {
                if let Some(hat) = hats.first() {
                    let key = hat.item.clone();
                    self.hat_thumb(ui, &key, pic, view, (2.2, false), gui_scale);
                } else {
                    category_icon(ui, 2, (pic.x + pic.w / 2.0, pic.y + 14.0), 8.0, dim);
                }
            } else {
                let kind = SOON[n - 2].1;
                category_icon(ui, kind, (pic.x + pic.w / 2.0, pic.y + 14.0), 8.0, dim);
            }
            let color = if live { rgb(TEXT) } else { dim };
            let label_w = ui.text_width(label, 5.0, Weight::SemiBold);
            let ty = cell.y + 33.0;
            ui.text(
                cell.x + (cell.w - label_w) / 2.0,
                ty,
                label,
                5.0,
                Weight::SemiBold,
                color,
            );
            let count = match n {
                0 => items.len() as u32,
                1 => hats.len() as u32,
                _ => 0,
            };
            let sub = if live {
                Cow::Owned(format!("{count} {}", plural(count, "item", "items")))
            } else {
                Cow::Borrowed("Soon")
            };
            let sub_w = ui.text_width(&sub, 4.0, Weight::Regular);
            ui.text(
                cell.x + (cell.w - sub_w) / 2.0,
                ty + ui.line_height(5.0),
                &sub,
                4.0,
                Weight::Regular,
                if live { self.palette.muted } else { dim },
            );
            if live {
                self.push(cell, hit);
            }
        }
        row.y + row.h
    }

    fn draw_coins_strip(&mut self, ui: &mut Ui, strip: Rect) -> f32 {
        ui.rect(strip.x, strip.y, strip.w, strip.h, tile(false), 10.0);
        let cy = strip.y + strip.h / 2.0;
        coin(ui, (strip.x + 16.0, cy), 14.0);
        let x = strip.x + 30.0;
        let button = Rect::new(strip.x + strip.w - 58.0, cy - 6.0, 50.0, 12.0);
        let status = crate::coins::status();
        let title = if status.is_some() {
            "Your coins"
        } else {
            "Free coins"
        };
        ui.text(x, strip.y + 6.0, title, 6.2, Weight::SemiBold, rgb(TEXT));
        let muted = self.palette.muted;
        let room = (button.x - 8.0 - x).max(20.0);
        if let Some(status) = &status {
            let column = (room * 0.5).min(110.0);
            let today = format!("{} coins", crate::coins::label(status.earned_today));
            let streak = streak_line(status);
            for (n, (label, value)) in [("Daily reward", &streak), ("Earned today", &today)]
                .into_iter()
                .enumerate()
            {
                let bx = x + n as f32 * column;
                let value = fit(ui, value, 4.6, Weight::SemiBold, column - 8.0);
                ui.text(bx, strip.y + 15.5, label, 4.2, Weight::Regular, muted);
                ui.text(bx, strip.y + 21.5, &value, 4.6, Weight::SemiBold, rgb(TEXT));
            }
        } else {
            let line = fit(
                ui,
                "Open Mako every day and play to earn them. Sign in with your Minecraft account to start.",
                4.6,
                Weight::Regular,
                room,
            );
            ui.text(x, strip.y + 17.0, &line, 4.6, Weight::Regular, muted);
        }
        let hit = Hit::StoreCoins;
        let fill = if self.is_hovered(hit) {
            rgba(COIN, 0.85)
        } else {
            rgb(COIN)
        };
        ui.rect(button.x, button.y, button.w, button.h, fill, 6.0);
        centered_text(
            ui,
            button,
            "How to earn",
            5.0,
            Weight::SemiBold,
            rgb(0x2a1d00),
        );
        self.push(button, hit);
        strip.y + strip.h
    }

    /// Filters that would show nothing are left out. Returns the right edge of the last one.
    fn draw_store_chips(
        &mut self,
        ui: &mut Ui,
        y: f32,
        view: Rect,
        items: &[Item],
        limit: f32,
    ) -> f32 {
        let size = 4.8;
        let mut used = [false; CHIPS.len()];
        for entry in (0..entry_total(items)).filter_map(|n| entry_at(items, n)) {
            for (chip, used) in used.iter_mut().enumerate() {
                *used |= matches_chip(&entry, chip);
            }
        }
        let mut x = view.x;
        for (n, label) in CHIPS.into_iter().enumerate() {
            if !used[n] && self.store_chip != n && n != 0 {
                continue;
            }
            let width = ui.text_width(label, size, Weight::SemiBold) + 14.0;
            if x + width > limit && x > view.x {
                break;
            }
            let chip = Rect::new(x, y, width, SEARCH_H);
            let hit = Hit::StoreChip(n);
            let on = self.store_chip == n;
            let (fill, color) = if on {
                (self.palette.accent_soft, rgb(TEXT))
            } else {
                (tile(self.is_hovered(hit)), self.palette.muted)
            };
            ui.rect(chip.x, chip.y, chip.w, chip.h, fill, 5.0);
            centered_text(ui, chip, label, size, Weight::SemiBold, color);
            if self.is_focused(hit) {
                super::outline(ui, chip, self.palette.accent, 5.0);
            }
            self.push(chip, hit);
            x += width + 4.0;
        }
        x - 4.0
    }

    fn draw_creators(&mut self, ui: &mut Ui, view: Rect, y: f32) -> f32 {
        let creators = crate::cosmetics::creators();
        let gap = 5.0;
        let card_w = 92.0;
        let card_h = 64.0;
        let columns = (((view.w - 4.0 + gap) / (card_w + gap)).floor() as usize).max(1);
        let total = creators.len().min(8) + 1;
        for n in 0..total {
            let card = Rect::new(
                view.x + (n % columns) as f32 * (card_w + gap),
                y + (n / columns) as f32 * (card_h + gap),
                card_w,
                card_h,
            );
            if card.y + card.h < view.y || card.y > view.y + view.h {
                continue;
            }
            let creator = if n < creators.len().min(8) {
                creators.get(n)
            } else {
                None
            };
            let Some(creator) = creator else {
                let hit = Hit::StoreJoin;
                let hot = self.is_hovered(hit) || self.is_focused(hit);
                ui.rect(card.x, card.y, card.w, card.h, tile(hot), 10.0);
                let mut ty = card.y + card.h / 2.0 - ui.line_height(5.2);
                for (text, size, weight, color) in [
                    ("Become a creator", 5.2, Weight::SemiBold, rgb(TEXT)),
                    (
                        "Ask us on Discord",
                        4.4,
                        Weight::Regular,
                        self.palette.muted,
                    ),
                ] {
                    let w = ui.text_width(text, size, weight);
                    ui.text(card.x + (card.w - w) / 2.0, ty, text, size, weight, color);
                    ty += ui.line_height(size) + 1.0;
                }
                self.push(card, hit);
                continue;
            };
            let hit = Hit::StoreCreator(n);
            let hot = self.is_hovered(hit);
            ui.rect(card.x, card.y, card.w, card.h, tile(hot), 10.0);
            let size = 19.0;
            let slot = self
                .avatar_slots
                .iter()
                .find(|(id, _)| *id == creator.id)
                .map(|entry| entry.1)
                .filter(|slot| *slot != NO_SLOT);
            let speed = if hot { 2.0 } else { 1.0 };
            let time = self.cape_clock * speed + n as f32 * 0.9;
            self.draw_avatar(
                ui,
                (card.x + 6.0 + size / 2.0, card.y + 24.0),
                size,
                slot,
                time,
                false,
            );
            let name = fit(ui, &creator.name, 5.8, Weight::SemiBold, card.w - 12.0);
            ui.text(
                card.x + 6.0,
                card.y + 36.0,
                &name,
                5.8,
                Weight::SemiBold,
                rgb(TEXT),
            );
            ui.text(
                card.x + 6.0,
                card.y + 43.0,
                "Official creator",
                4.2,
                Weight::Regular,
                self.palette.muted,
            );
            let count = creator.items.len() as u32;
            let count = format!("{count} {}", plural(count, "item", "items"));
            ui.text(
                card.x + 6.0,
                card.y + 50.0,
                &count,
                4.2,
                Weight::Regular,
                self.palette.muted,
            );
            self.push(card, hit);
        }
        y + total.div_ceil(columns) as f32 * (card_h + gap) - gap
    }

    fn draw_avatar(
        &self,
        ui: &mut Ui,
        (cx, cy): (f32, f32),
        size: f32,
        slot: Option<u16>,
        time: f32,
        still: bool,
    ) {
        let lift = if still { 0.0 } else { hop(time).0 };
        let (w, h) = (size, size);
        let (x, y) = (cx - w / 2.0, cy - h / 2.0 + lift);
        let ring = 1.2;
        ui.rect(
            x - ring,
            y - ring,
            w + 2.0 * ring,
            h + 2.0 * ring,
            rgb(super::SHOP_BACK),
            (w + 2.0 * ring) / 2.0,
        );
        if let Some(slot) = slot {
            ui.rounded_icon(x, y, w, h, slot, rgb(0xffffff), w / 2.0);
            return;
        }
        let tone = rgba(0xffffff, 0.12);
        ui.rect(x, y, w, h, tone, w / 2.0);
        let head = w * 0.32;
        ui.rect(
            x + (w - head) / 2.0,
            y + h * 0.2,
            head,
            head,
            rgba(0xffffff, 0.28),
            head / 2.0,
        );
        ui.rect(
            x + w * 0.2,
            y + h * 0.6,
            w * 0.6,
            h * 0.22,
            rgba(0xffffff, 0.28),
            w * 0.11,
        );
    }

    pub(super) fn pump_avatars(&mut self, renderer: &Renderer) {
        let creators = crate::cosmetics::creators();
        for creator in creators.iter().take(AVATAR_SLOTS) {
            if self.avatar_slots.len() >= AVATAR_SLOTS {
                break;
            }
            if self.avatar_slots.iter().any(|(id, _)| *id == creator.id) {
                continue;
            }
            let Some(bytes) = &creator.avatar else {
                continue;
            };
            let slot = AVATAR_BASE + self.avatar_slots.len() as u16;
            let placed = mako_assets::decode_png(bytes)
                .ok()
                .and_then(|image| crate::importer::fit_icon(&image))
                .is_some_and(|image| renderer.set_server_icon(slot, &image));
            self.avatar_slots
                .push((creator.id.clone(), if placed { slot } else { NO_SLOT }));
        }
    }

    fn draw_store_creator(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        items: &[Item],
        index: usize,
        gui_scale: f32,
    ) {
        self.back_link(ui, view.x + 1.0, view.y);
        let creators = crate::cosmetics::creators();
        let Some(creator) = creators.get(index) else {
            return;
        };
        let area = Rect::new(
            view.x,
            view.y + ui.line_height(5.4) + 6.0,
            view.w,
            (view.h - ui.line_height(5.4) - 6.0).max(0.0),
        );
        let offset = self.list_scroll.offset();
        self.set_clip(ui, Some(area));
        let mut y = area.y - offset;
        let w = area.w - 4.0;
        let size = 30.0;
        let slot = self
            .avatar_slots
            .iter()
            .find(|(id, _)| *id == creator.id)
            .map(|entry| entry.1)
            .filter(|slot| *slot != NO_SLOT);
        self.draw_avatar(
            ui,
            (area.x + 2.0 + size / 2.0, y + 3.0 + size / 2.0),
            size,
            slot,
            self.cape_clock,
            true,
        );
        let text_x = area.x + 2.0 + size + 9.0;
        let name = fit(ui, &creator.name, 10.0, Weight::SemiBold, w - 120.0);
        ui.text(text_x, y + 7.0, &name, 10.0, Weight::SemiBold, rgb(TEXT));
        let sub_y = y + 7.0 + ui.line_height(10.0);
        let mut sub = String::from("Official creator");
        if let Some(since) = &creator.since {
            sub.push_str(&format!("  |  Creator since {since}"));
        }
        ui.text(
            text_x,
            sub_y,
            &sub,
            4.8,
            Weight::Regular,
            self.palette.muted,
        );
        let mut right = area.x + w - 4.0;
        let links = creator_links(&creator.links);
        for (n, (label, url)) in links.iter().enumerate().rev() {
            if url.is_none() {
                continue;
            }
            let hit = Hit::StoreLink(index, n);
            let pill = Pill {
                text: label,
                color: if self.is_hovered(hit) || self.is_focused(hit) {
                    rgb(TEXT)
                } else {
                    self.palette.muted
                },
                icon: PillIcon::None,
            };
            let width = self.draw_pill(ui, right, y + 18.0, &pill);
            self.push(Rect::new(right - width, y + 12.5, width, 11.0), hit);
            right -= width + 4.0;
        }
        y += size + 14.0;
        let ids: &[Arc<str>] = &creator.items;
        let end = self.draw_store_rows(ui, area, y, items, (0, Some(ids)), gui_scale);
        self.finish_scroll(ui, area, end + 4.0, offset);
    }

    fn draw_store_creators(&mut self, ui: &mut Ui, view: Rect) {
        let offset = self.list_scroll.offset();
        self.set_clip(ui, Some(view));
        let end = self.draw_creators(ui, view, view.y - offset);
        self.finish_scroll(ui, view, end + 4.0, offset);
    }

    fn draw_store_explore(&mut self, ui: &mut Ui, view: Rect, items: &[Item], gui_scale: f32) {
        let offset = self.list_scroll.offset();
        self.set_clip(ui, Some(view));
        let end = self.draw_store_listing(ui, view, view.y - offset, items, gui_scale);
        self.finish_scroll(ui, view, end + 4.0, offset);
    }

    fn draw_store_collections(&mut self, ui: &mut Ui, view: Rect) {
        let collections = crate::cosmetics::collections();
        if collections.is_empty() {
            self.draw_store_empty(
                ui,
                view,
                "No collections yet",
                "Themed sets of capes will show up here.",
            );
            return;
        }
        let offset = self.list_scroll.offset();
        self.set_clip(ui, Some(view));
        let w = view.w - 4.0;
        let mut y = view.y - offset;
        for (n, collection) in collections.iter().enumerate() {
            let card = Rect::new(view.x, y, w, COLLECTION_H);
            y += COLLECTION_H + 6.0;
            if card.y + card.h < view.y || card.y > view.y + view.h {
                continue;
            }
            let hit = Hit::StoreCollection(n);
            let hot = self.is_hovered(hit);
            ui.rect(card.x, card.y, card.w, card.h, tile(hot), 10.0);
            let text_w = card.w - 80.0;
            let title = fit(ui, &collection.title, 8.0, Weight::SemiBold, text_w);
            ui.text(
                card.x + 12.0,
                card.y + 9.0,
                &title,
                8.0,
                Weight::SemiBold,
                rgb(TEXT),
            );
            let sub = fit(ui, &collection.subtitle, 5.0, Weight::Regular, text_w);
            let sub_y = card.y + 10.0 + ui.line_height(8.0);
            ui.text(
                card.x + 12.0,
                sub_y,
                &sub,
                5.0,
                Weight::Regular,
                rgb(0xcfd9ea),
            );
            let count = collection.items.len() as u32;
            let count = format!("{count} {}", plural(count, "item", "items"));
            let count_w = ui.text_width(&count, 5.0, Weight::SemiBold);
            ui.text(
                card.x + card.w - 12.0 - count_w,
                card.y + (card.h - ui.line_height(5.0)) / 2.0,
                &count,
                5.0,
                Weight::SemiBold,
                rgb(TEXT),
            );
            if self.is_focused(hit) {
                super::outline(ui, card, self.palette.accent, 10.0);
            }
            self.push(card, hit);
        }
        self.finish_scroll(ui, view, y, offset);
    }

    fn draw_store_collection(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        items: &[Item],
        index: usize,
        gui_scale: f32,
    ) {
        self.back_link(ui, view.x + 1.0, view.y);
        let collections = crate::cosmetics::collections();
        let Some(collection) = collections.get(index) else {
            return;
        };
        let head = ui.line_height(5.4) + 6.0;
        let area = Rect::new(view.x, view.y + head, view.w, (view.h - head).max(0.0));
        let offset = self.list_scroll.offset();
        self.set_clip(ui, Some(area));
        let mut y = area.y - offset;
        let w = area.w - 4.0;
        let title = fit(ui, &collection.title, 12.0, Weight::SemiBold, w);
        ui.text(area.x + 1.0, y, &title, 12.0, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(12.0) + 1.0;
        let sub = fit(ui, &collection.subtitle, 5.2, Weight::Regular, w);
        ui.text(
            area.x + 1.0,
            y,
            &sub,
            5.2,
            Weight::Regular,
            self.palette.muted,
        );
        y += ui.line_height(5.2) + 8.0;
        let ids: &[Arc<str>] = &collection.items;
        let end = self.draw_store_rows(ui, area, y, items, (0, Some(ids)), gui_scale);
        self.finish_scroll(ui, area, end + 4.0, offset);
    }

    fn draw_store_empty(&self, ui: &mut Ui, view: Rect, title: &str, text: &str) {
        let cx = view.x + view.w / 2.0;
        let mut y = view.y + view.h * 0.3;
        for (line, size, weight, color) in [
            (title, 7.4, Weight::SemiBold, rgb(TEXT)),
            (text, 5.2, Weight::Regular, self.palette.muted),
        ] {
            let line = fit(ui, line, size, weight, view.w);
            let w = ui.text_width(&line, size, weight);
            ui.text(cx - w / 2.0, y, &line, size, weight, color);
            y += ui.line_height(size) + 3.0;
        }
    }

    fn offer_pill(&self, entry: &Entry) -> (Cow<'static, str>, Color, PillIcon) {
        let accent = rgb(OK);
        if entry.equipped {
            return (Cow::Borrowed("Equipped"), accent, PillIcon::Check);
        }
        if entry.owned {
            return (Cow::Borrowed("Owned"), accent, PillIcon::Check);
        }
        match entry.offer {
            Offer::Code => (
                Cow::Borrowed("Code only"),
                self.palette.muted,
                PillIcon::Lock,
            ),
            Offer::Free => (Cow::Borrowed("Free"), accent, PillIcon::Check),
            Offer::Coins(amount) => (Cow::Owned(amount.to_string()), rgb(COIN), PillIcon::Coin),
        }
    }

    fn draw_store_rows(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        y: f32,
        items: &[Item],
        (chip, only): (usize, Option<&[Arc<str>]>),
        gui_scale: f32,
    ) -> f32 {
        let columns = (((view.w - 4.0 + ROW_GAP) / (TILE_W + ROW_GAP)).floor() as usize).max(1);
        let row_w = (view.w - 4.0 - (columns - 1) as f32 * ROW_GAP) / columns as f32;
        let mut entries: Vec<(usize, Entry)> = (0..entry_total(items))
            .filter_map(|n| Some((n, entry_at(items, n)?)))
            .filter(|(_, entry)| match only {
                Some(ids) => ids.contains(&entry.id),
                None => matches_chip(entry, chip) && matches_query(entry, &self.store_query),
            })
            .collect();
        entries.sort_by(|(_, a), (_, b)| self.store_sort.order(a, b));
        let total = entries.len();
        let home = self.store_view == StoreView::Home;
        if home && chip == 0 && only.is_none() && self.store_query.is_empty() {
            entries.truncate(columns);
        }
        let shown = entries.len();
        if shown == 0 {
            let empty = Rect::new(view.x, y, view.w - 4.0, TILE_H);
            let text = if self.store_query.is_empty() {
                "Nothing here yet."
            } else {
                "Nothing matches your search."
            };
            centered_text(ui, empty, text, 6.0, Weight::Regular, self.palette.muted);
            return y + TILE_H;
        }
        for (k, (n, entry)) in entries.into_iter().enumerate() {
            let row = Rect::new(
                view.x + (k % columns) as f32 * (row_w + ROW_GAP),
                y + (k / columns) as f32 * (TILE_H + ROW_GAP),
                row_w,
                TILE_H,
            );
            if row.y + row.h < view.y || row.y > view.y + view.h {
                continue;
            }
            self.draw_store_card(ui, row, view, n, &entry, gui_scale);
        }
        let end = y + shown.div_ceil(columns) as f32 * (TILE_H + ROW_GAP) - ROW_GAP;
        if shown == total {
            return end;
        }
        let label = format!("See all {total}");
        let size = 5.2;
        let link_w = ui.text_width(&label, size, Weight::SemiBold) + 20.0;
        let link = Rect::new(
            view.x + (view.w - 4.0 - link_w) / 2.0,
            end + ROW_GAP,
            link_w,
            SEARCH_H,
        );
        let hit = Hit::StoreAll;
        let hot = self.is_hovered(hit);
        ui.rect(link.x, link.y, link.w, link.h, tile(hot), 5.0);
        centered_text(ui, link, &label, size, Weight::SemiBold, rgb(TEXT));
        if self.is_focused(hit) {
            super::outline(ui, link, self.palette.accent, 5.0);
        }
        self.push(link, hit);
        link.y + link.h
    }

    fn draw_store_card(
        &mut self,
        ui: &mut Ui,
        card: Rect,
        view: Rect,
        n: usize,
        entry: &Entry,
        gui_scale: f32,
    ) {
        let (text, color, icon) = self.offer_pill(entry);
        let spec = CapeRow {
            hit: Hit::StoreCard(n),
            choice: entry.cape.unwrap_or(CapeChoice::NONE),
            name: &entry.name,
            status: &entry.sub,
            status_color: alpha(self.palette.muted, 0.8),
            pill: Some(Pill {
                text: &text,
                color,
                icon,
            }),
            hat: entry.hat.clone(),
            selected: false,
            equipped: entry.equipped,
            open: entry.owned || entry.offer != Offer::Code,
            phase: n as f32 * 1.7,
        };
        self.draw_cape_row(ui, card, view, &spec, gui_scale);
    }

    /// The price or the state of an item as a pill that starts at `x`.
    fn draw_offer(&self, ui: &mut Ui, x: f32, cy: f32, entry: &Entry) {
        let (text, color, icon) = self.offer_pill(entry);
        let pill = Pill {
            text: &text,
            color,
            icon,
        };
        let right = x + pill_width(ui, &pill);
        self.draw_pill(ui, right, cy, &pill);
    }

    fn back_link(&mut self, ui: &mut Ui, x: f32, y: f32) {
        let hit = Hit::StoreBack;
        let size = 5.4;
        let w = ui.text_width("< Back", size, Weight::SemiBold);
        let rect = Rect::new(x - 2.0, y - 1.0, w + 4.0, ui.line_height(size) + 2.0);
        let color = if self.is_hovered(hit) {
            rgb(TEXT)
        } else {
            self.palette.muted
        };
        ui.text(x, y, "< Back", size, Weight::SemiBold, color);
        if self.is_focused(hit) {
            super::outline(ui, rect, self.palette.accent, 3.0);
        }
        self.push(rect, hit);
    }

    fn draw_store_detail(
        &mut self,
        ui: &mut Ui,
        view: Rect,
        items: &[Item],
        index: usize,
        gui_scale: f32,
    ) {
        self.back_link(ui, view.x + 1.0, view.y);
        let Some(item) = entry_at(items, index) else {
            return;
        };
        let top = view.y + ui.line_height(5.4) + 6.0;
        let left_w = (view.w * 0.42).floor();
        let toolbar_h = 12.0;
        let model = Rect::new(
            view.x,
            top,
            left_w,
            (view.y + view.h - top - toolbar_h - 14.0).max(0.0),
        );
        ui.rect(
            model.x,
            model.y,
            model.w,
            view.y + view.h - top,
            tile(false),
            TILE_RADIUS,
        );
        if item.cape.is_some() || item.hat.is_some() {
            let hatted = item.hat.is_some() || crate::model_cosmetics::effective_hat().is_some();
            let room = if hatted { 0.68 } else { 0.9 };
            let model_h = (model.h * room).min(model.w * 1.6) * self.store_zoom;
            self.push(model, Hit::LockerStage);
            self.locker_preview = Some(LockerPreview::new(
                ui,
                (model.x + model.w / 2.0, model.y + model.h * 0.96),
                model_h,
                self.locker_yaw,
                item.cape.unwrap_or_else(crate::cosmetics::effective),
                gui_scale,
            ));
            self.preview_hat = item
                .hat
                .clone()
                .or_else(crate::model_cosmetics::effective_hat);
        }
        let buttons = [
            (Hit::PreviewZoom(-1), "-", 14.0),
            (Hit::PreviewZoom(1), "+", 14.0),
            (Hit::PreviewReset, "Reset", 30.0),
        ];
        let total: f32 =
            buttons.iter().map(|b| b.2).sum::<f32>() + 4.0 * (buttons.len() - 1) as f32;
        let mut bx = model.x + (model.w - total) / 2.0;
        let by = model.y + model.h + 6.0;
        for (hit, label, w) in buttons {
            self.button(ui, Rect::new(bx, by, w, toolbar_h), hit, label, false);
            bx += w + 4.0;
        }
        let card_x = view.x + left_w + 10.0;
        let card = Rect::new(
            card_x,
            top,
            view.x + view.w - 4.0 - card_x,
            view.y + view.h - top,
        );
        ui.rect(card.x, card.y, card.w, card.h, tile(false), TILE_RADIUS);
        let x = card.x + 9.0;
        let w = (card.w - 18.0).max(60.0);
        let mut y = top + 8.0;
        let owned = item.owned;
        let meta = item.meta.clone();
        let name = fit(ui, &item.name, 12.0, Weight::SemiBold, w);
        ui.text(x, y, &name, 12.0, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(12.0) + 2.0;
        let sub = fit(ui, &item.sub, 5.0, Weight::Regular, w);
        ui.text(x, y, &sub, 5.0, Weight::Regular, self.palette.muted);
        y += ui.line_height(5.0) + 5.0;
        if let (false, Offer::Coins(amount)) = (owned, item.offer) {
            let price_h = ui.line_height(PRICE_SIZE);
            coin(ui, (x + 5.0, y + price_h / 2.0), 10.0);
            let price = crate::coins::label(u64::from(amount));
            let color = rgb(COIN);
            ui.text(x + 14.0, y, &price, PRICE_SIZE, Weight::SemiBold, color);
            y += price_h + 6.0;
        } else {
            self.draw_offer(ui, x, y + 5.5, &item);
            y += 11.0 + 7.0;
        }

        let foot = view.y + view.h - STORE_BUTTON_H - 8.0;
        let content_end = foot - ui.line_height(5.0) - 11.0;
        let line = ui.line_height(5.0);
        let about = wrap(ui, &item.about, 5.0, w);
        for text in about.iter().take(4) {
            ui.text(x, y, text, 5.0, Weight::Regular, self.palette.muted);
            y += line;
        }
        y += 8.0;

        let how = match item.offer {
            Offer::Coins(_) if !owned => "With Mako Coins, right here",
            _ => &item.how,
        };
        let how = fit(ui, how, 4.8, Weight::SemiBold, (w - 46.0).max(20.0));
        if let Some(added) = meta.as_ref().and_then(|meta| meta.added.as_deref()) {
            y = self.detail_row(ui, x, y, "Released", added);
        }
        y = self.detail_row(ui, x, y, "How to get", &how);
        let tags = meta.as_ref().map_or(&[][..], |meta| &meta.tags[..]);
        let muted = self.palette.muted;
        let mut px = x;
        let tag_texts = item
            .animated()
            .then_some("Animated")
            .into_iter()
            .chain(tags.iter().map(|tag| &**tag));
        for tag in tag_texts.take(6) {
            let pill = Pill {
                text: tag,
                color: muted,
                icon: PillIcon::None,
            };
            let width = pill_width(ui, &pill);
            if px + width > x + w {
                break;
            }
            self.draw_pill(ui, px + width, y + 6.0, &pill);
            px += width + 4.0;
        }
        if px > x {
            y += 11.0 + 6.0;
        }
        y += 6.0;

        let columns = (((w + ROW_GAP) / (TILE_W + ROW_GAP)).floor() as usize).min(4);
        let head = ui.line_height(5.4) + 4.0;
        let mut shown = 0;
        for other in 0..entry_total(items) {
            if shown >= columns || y + head + TILE_H > content_end {
                break;
            }
            if other == index {
                continue;
            }
            let Some(entry) = entry_at(items, other) else {
                continue;
            };
            if entry.hat.is_some() != item.hat.is_some() {
                continue;
            }
            if shown == 0 {
                ui.text(x, y, "More like this", 5.4, Weight::SemiBold, rgb(TEXT));
            }
            let at = x + shown as f32 * (TILE_W + ROW_GAP);
            let card = Rect::new(at, y + head, TILE_W, TILE_H);
            self.draw_store_card(ui, card, view, other, &entry, gui_scale);
            shown += 1;
        }

        self.draw_store_footer(ui, Rect::new(x, foot, w, STORE_BUTTON_H), &item, index);
    }

    fn draw_store_footer(&mut self, ui: &mut Ui, button: Rect, item: &Entry, index: usize) {
        let buy = crate::coins::buy_state();
        let confirm = self.confirms(index);
        let state = footer(item, confirm, &buy, crate::coins::balance());
        let price = |amount: u32| crate::coins::label(u64::from(amount));
        let line_h = ui.line_height(5.0);
        let above = button.y - line_h - 3.0;
        let note = |menu: &Self, ui: &mut Ui, y: f32, text: &str, color: Option<Color>| {
            let text = fit(ui, text, 5.0, Weight::Regular, button.w);
            let w = ui.text_width(&text, 5.0, Weight::Regular);
            let color = color.unwrap_or(menu.palette.muted);
            let x = button.x + (button.w - w) / 2.0;
            ui.text(x, y, &text, 5.0, Weight::Regular, color);
        };
        let middle = button.y + (button.h - line_h) / 2.0;
        match &state {
            Footer::Equip | Footer::TakeOff => {
                let equip = state == Footer::Equip;
                let label = if equip { "Equip" } else { "Take off" };
                self.button(ui, button, Hit::StoreEquip(index), label, equip);
            }
            Footer::Redeem => self.button(ui, button, Hit::Redeem, "Redeem a code", true),
            Footer::Included => note(self, ui, middle, "Free for everyone", None),
            Footer::Buying => note(self, ui, middle, "Getting it for you...", None),
            Footer::Bought => note(self, ui, middle, "It is yours.", Some(rgb(OK))),
            Footer::SignIn => note(
                self,
                ui,
                middle,
                "Sign in with your Minecraft account to get it with coins.",
                None,
            ),
            Footer::Buy(amount) => {
                let label = format!("Get for {} coins", price(*amount));
                self.button(ui, button, Hit::StoreBuy(index), &label, true);
            }
            Footer::Confirm(amount) => {
                let cancel = Rect::new(button.x, button.y, button.w * 0.3, button.h);
                self.button(ui, cancel, Hit::StoreBuyCancel, "Cancel", false);
                let left = cancel.w + 6.0;
                let spend = Rect::new(button.x + left, button.y, button.w - left, button.h);
                let label = format!("Spend {} coins", price(*amount));
                self.button(ui, spend, Hit::StoreBuy(index), &label, true);
                let rest = crate::coins::balance()
                    .unwrap_or(0)
                    .saturating_sub(u64::from(*amount));
                let text = format!(
                    "You will have {} {} left. Coins you spend do not come back.",
                    crate::coins::label(rest),
                    if rest == 1 { "coin" } else { "coins" }
                );
                note(self, ui, above, &text, None);
            }
            Footer::Short {
                price: amount,
                balance,
            } => {
                self.button(ui, button, Hit::StoreCoins, "How to earn coins", false);
                let left = u64::from(*amount) - balance;
                let text = format!(
                    "{} more {} to go",
                    crate::coins::label(left),
                    if left == 1 { "coin" } else { "coins" }
                );
                note(self, ui, above - 4.0, &text, None);
                let share = *balance as f32 / *amount as f32;
                let bar = Rect::new(button.x, button.y - 5.0, button.w, 2.0);
                share_bar(ui, bar, share);
            }
        }
        if matches!(state, Footer::Buy(_) | Footer::Redeem)
            && let Some(text) = buy_message(&buy)
        {
            note(self, ui, above, &text, Some(rgb(CLAIM_ERROR)));
        }
    }

    fn detail_row(&self, ui: &mut Ui, x: f32, y: f32, label: &str, value: &str) -> f32 {
        let size = 4.8;
        ui.text(x, y, label, size, Weight::Regular, self.palette.muted);
        ui.text(x + 46.0, y, value, size, Weight::SemiBold, rgb(TEXT));
        y + ui.line_height(size) + 3.0
    }

    fn draw_store_coins(&mut self, ui: &mut Ui, view: Rect) {
        self.back_link(ui, view.x + 1.0, view.y);
        let x = view.x + 1.0;
        let mut y = view.y + ui.line_height(5.4) + 8.0;
        coin(ui, (x + 6.0, y + 7.0), 12.0);
        ui.text(x + 18.0, y, "Mako Coins", 12.0, Weight::SemiBold, rgb(TEXT));
        y += ui.line_height(12.0) + 1.0;
        ui.text(
            x + 18.0,
            y,
            "Everything is free. Nothing is sold.",
            5.4,
            Weight::Regular,
            self.palette.muted,
        );
        y += ui.line_height(5.4) + 10.0;
        let status = crate::coins::status();
        let row_h = ui.line_height(6.0) + ui.line_height(5.0) + 7.0;
        let line_h = ui.line_height(5.2);
        let card = Rect::new(
            view.x,
            y,
            view.w - 4.0,
            (EARN.len() as f32 * row_h + line_h + 24.0).min(view.y + view.h - y),
        );
        ui.rect(card.x, card.y, card.w, card.h, tile(false), TILE_RADIUS);
        let x = card.x + 12.0;
        let text_w = (card.w - 32.0).max(60.0);
        y += 10.0;
        let progress = status.as_ref().map_or_else(
            || Cow::Borrowed("Sign in to see your coins, today's progress and your streak."),
            |status| {
                Cow::Owned(format!(
                    "Earned today: {} coins. Daily reward: {}.",
                    crate::coins::label(status.earned_today),
                    streak_line(status)
                ))
            },
        );
        let progress = fit(ui, &progress, 5.2, Weight::SemiBold, text_w);
        ui.text(x, y, &progress, 5.2, Weight::SemiBold, rgb(COIN));
        y += line_h + 8.0;
        for (n, (title, text)) in EARN.into_iter().enumerate() {
            if y + row_h - 7.0 > card.y + card.h {
                break;
            }
            let exact = status.as_ref().and_then(|status| earn_text(n, status));
            let text = exact.as_deref().unwrap_or(text);
            ui.text(x, y, title, 6.0, Weight::SemiBold, rgb(TEXT));
            let line = fit(ui, text, 5.0, Weight::Regular, text_w);
            ui.text(
                x,
                y + ui.line_height(6.0),
                &line,
                5.0,
                Weight::Regular,
                self.palette.muted,
            );
            y += row_h;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(streak: u32, daily_claimed: bool) -> mako_auth::CoinStatus {
        mako_auth::CoinStatus {
            balance: 1_250,
            earned_today: 1_050,
            daily_cap: 60,
            streak,
            daily_claimed,
            next_daily_at: 0,
            next_daily_coins: 60,
            earn: Vec::new(),
        }
    }

    fn entry(offer: Offer, owned: bool) -> Entry {
        Entry {
            name: "Pirate Tricorn".into(),
            about: "".into(),
            offer,
            cape: None,
            hat: Some("hat_tricorn".into()),
            owned,
            equipped: false,
            meta: Some(ItemMeta {
                tags: Arc::from([Arc::<str>::from("pirate"), "Limited".into()]),
                ..ItemMeta::default()
            }),
            how: "".into(),
            id: "hat_tricorn".into(),
            sub: Cow::Borrowed("by M00nNeo"),
        }
    }

    #[test]
    fn the_streak_line_says_what_comes_next() {
        assert_eq!(
            streak_line(&status(9, true)),
            "9 days in a row, +60 tomorrow"
        );
        assert_eq!(
            streak_line(&status(1, true)),
            "1 day in a row, +60 tomorrow"
        );
        assert_eq!(streak_line(&status(1, false)), "+60 waiting for you");
    }

    #[test]
    fn the_earn_rows_use_the_amounts_of_the_server() {
        let rule = |json: &str| serde_json::from_str::<mako_auth::EarnRule>(json).unwrap();
        let mut status = status(3, true);
        assert_eq!(earn_text(0, &status), None);
        status.earn = vec![
            rule(r#"{"id":"daily","coins":25,"max":50,"step":5,"every":"day"}"#),
            rule(r#"{"id":"playtime","coins":10,"per_minutes":30,"max_per_day":60}"#),
        ];
        assert_eq!(
            earn_text(0, &status).as_deref(),
            Some("Open Mako every day: 25 coins, 5 more for each day in a row, up to 50.")
        );
        assert_eq!(
            earn_text(1, &status).as_deref(),
            Some("10 coins for every 30 minutes you play, up to 60 a day.")
        );
        assert_eq!(earn_text(2, &status), None);
    }

    #[test]
    fn coins_buy_only_after_a_confirmation_and_with_enough_of_them() {
        let hat = entry(Offer::Coins(700), false);
        let state = |confirm, buy: &Buy, balance| footer(&hat, confirm, buy, balance);
        assert_eq!(state(false, &Buy::Idle, None), Footer::SignIn);
        assert_eq!(state(true, &Buy::Idle, None), Footer::SignIn);
        let short = Footer::Short {
            price: 700,
            balance: 699,
        };
        assert_eq!(state(true, &Buy::Idle, Some(699)), short);
        assert_eq!(state(false, &Buy::Idle, Some(700)), Footer::Buy(700));
        assert_eq!(state(true, &Buy::Idle, Some(700)), Footer::Confirm(700));
        let sending = Buy::Sending("hat_tricorn".into());
        assert_eq!(state(true, &sending, Some(700)), Footer::Buying);
        let other = Buy::Sending("hat_halo".into());
        assert_eq!(state(false, &other, Some(700)), Footer::Buy(700));
        let done = Buy::Done {
            item: "hat_tricorn".into(),
            balance: 0,
        };
        assert_eq!(state(false, &done, Some(0)), Footer::Bought);
        let owned = entry(Offer::Coins(700), true);
        assert_eq!(footer(&owned, true, &done, Some(0)), Footer::Equip);
        let code = entry(Offer::Code, false);
        assert_eq!(footer(&code, true, &Buy::Idle, Some(9_999)), Footer::Redeem);
    }

    #[test]
    fn a_double_click_on_the_price_does_not_buy() {
        assert!(is_double_click(Duration::ZERO));
        assert!(is_double_click(Duration::from_millis(499)));
        assert!(!is_double_click(Duration::from_millis(500)));
    }

    #[test]
    fn search_finds_names_tags_creators_and_kinds() {
        let hat = entry(Offer::Coins(700), false);
        for query in ["", "tric", "PIRATE hat", "moon", "m00n limited"] {
            let hit = matches_query(&hat, &search_query(query));
            assert_eq!(hit, query != "moon", "{query}");
        }
        assert!(!matches_query(&hat, "cape"));
        assert!(matches_chip(&hat, CHIP_LIMITED) && matches_chip(&hat, CHIP_HATS));
        assert!(!matches_chip(&hat, CHIP_CAPES) && !matches_chip(&hat, CHIP_OWNED));
        assert!(!matches_chip(&hat, CHIP_ANIMATED));
    }

    #[test]
    fn sorting_by_price_puts_code_items_last() {
        let mut offers = [
            Offer::Code,
            Offer::Coins(900),
            Offer::Free,
            Offer::Coins(500),
        ]
        .map(|offer| entry(offer, false));
        offers.sort_by(|a, b| Sort::Price.order(a, b));
        let prices: Vec<Offer> = offers.iter().map(|entry| entry.offer).collect();
        let wanted = [
            Offer::Free,
            Offer::Coins(500),
            Offer::Coins(900),
            Offer::Code,
        ];
        assert_eq!(prices, wanted);
        assert_eq!(Sort::Newest.next().next().next(), Sort::Newest);
    }
}
