//! The 1.21.11 spectator menu, built from recordings of the real client
//! (`scenarios/1.21.11-spectator-menu`): nine slots over the hotbar's place, opened by a number key
//! or the middle button, with teleport to a player and to a team's member.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mako_protocol::v774::login::ProfileProperty;
use mako_world_v774::{PlayerInfo, World};

use crate::v774_chat::{FlatSpan, flatten};

type Lang = HashMap<String, String>;

pub const SLOTS: usize = 9;
pub const PREVIOUS_SLOT: usize = 0;
pub const NEXT_SLOT: usize = 7;
pub const CLOSE_SLOT: usize = 8;
const FIRST_PAGE: usize = 7;
const LATER_PAGE: usize = 6;
/// The menu stays as it is for this long after its last input, then fades out.
const HOLD: Duration = Duration::from_millis(3000);
const FADE: Duration = Duration::from_millis(2000);
const SPECTATOR: i32 = 3;
const TEAM_TABLE: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub uuid: u128,
    pub name: String,
    pub properties: Vec<ProfileProperty>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TeamEntry {
    pub title: Vec<FlatSpan>,
    /// The team's formatting colour, if it has one.
    pub color: Option<i32>,
    /// The member whose face stands for the team.
    pub face: usize,
    pub members: Vec<Member>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Root,
    Players,
    Teams,
    Members(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Entry<'a> {
    Empty,
    /// Dark and without a number while there is nobody to list.
    Teleport {
        enabled: bool,
    },
    TeamTeleport {
        enabled: bool,
    },
    Player(&'a Member),
    Team(&'a TeamEntry),
    Previous,
    Next {
        enabled: bool,
    },
    Close,
}

impl Entry<'_> {
    /// Whether the wheel stops on it.
    pub fn enabled(self) -> bool {
        !matches!(
            self,
            Self::Empty
                | Self::Next { enabled: false }
                | Self::Teleport { enabled: false }
                | Self::TeamTeleport { enabled: false }
        )
    }
}

/// What a menu shows: gathered when it opens and left as it is while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    players: Vec<Member>,
    teams: Vec<TeamEntry>,
    category: Category,
    page: usize,
    selected: Option<usize>,
    used: Instant,
}

impl Menu {
    pub fn category(&self) -> Category {
        self.category
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The line over the bar: the selected entry's name, or what to do.
    pub fn title(&self, lang: &Lang) -> Vec<FlatSpan> {
        let key = match self.selected.map(|slot| self.entry(slot)) {
            Some(Entry::Player(member)) => return vec![white(member.name.clone())],
            Some(Entry::Team(team)) => return team.title.clone(),
            Some(Entry::Teleport { .. }) => "spectatorMenu.teleport",
            Some(Entry::TeamTeleport { .. }) => "spectatorMenu.team_teleport",
            Some(Entry::Previous) => "spectatorMenu.previous_page",
            Some(Entry::Next { .. }) => "spectatorMenu.next_page",
            Some(Entry::Close) => "spectatorMenu.close",
            Some(Entry::Empty) | None => match self.category {
                Category::Root => "spectatorMenu.root.prompt",
                Category::Players | Category::Members(_) => "spectatorMenu.teleport.prompt",
                Category::Teams => "spectatorMenu.team_teleport.prompt",
            },
        };
        vec![white(
            lang.get(key).cloned().unwrap_or_else(|| key.to_string()),
        )]
    }

    fn len(&self) -> usize {
        match self.category {
            Category::Root => 2,
            Category::Players => self.players.len(),
            Category::Teams => self.teams.len(),
            Category::Members(team) => self.teams.get(team).map_or(0, |t| t.members.len()),
        }
    }

    fn item(&self, index: usize) -> Entry<'_> {
        let member = |list: &'_ [Member]| list.get(index).map(|m| m.uuid);
        match self.category {
            Category::Root => match index {
                0 => Entry::Teleport {
                    enabled: !self.players.is_empty(),
                },
                1 => Entry::TeamTeleport {
                    enabled: !self.teams.is_empty(),
                },
                _ => Entry::Empty,
            },
            Category::Players => match member(&self.players) {
                Some(_) => Entry::Player(&self.players[index]),
                None => Entry::Empty,
            },
            Category::Teams => self.teams.get(index).map_or(Entry::Empty, Entry::Team),
            Category::Members(team) => self
                .teams
                .get(team)
                .and_then(|t| t.members.get(index))
                .map_or(Entry::Empty, Entry::Player),
        }
    }

    pub fn entry(&self, slot: usize) -> Entry<'_> {
        let first = if self.page == 0 {
            0
        } else {
            FIRST_PAGE + (self.page - 1) * LATER_PAGE
        };
        match slot {
            CLOSE_SLOT => Entry::Close,
            NEXT_SLOT => Entry::Next {
                enabled: self.len()
                    > first
                        + if self.page == 0 {
                            FIRST_PAGE
                        } else {
                            LATER_PAGE
                        },
            },
            PREVIOUS_SLOT if self.page > 0 => Entry::Previous,
            _ if slot < NEXT_SLOT => self.item(first + slot - usize::from(self.page > 0)),
            _ => Entry::Empty,
        }
    }

    /// How opaque it is `now`; `None` once it is gone.
    pub fn alpha(&self, now: Instant) -> Option<f32> {
        let age = now.saturating_duration_since(self.used);
        let left = (HOLD + FADE).checked_sub(age)?;
        (!left.is_zero()).then(|| (left.as_secs_f32() / FADE.as_secs_f32()).min(1.0))
    }
}

#[derive(Debug, Default)]
pub struct SpectatorMenu {
    menu: Option<Menu>,
}

impl SpectatorMenu {
    pub fn menu(&self, now: Instant) -> Option<(&Menu, f32)> {
        let menu = self.menu.as_ref()?;
        Some((menu, menu.alpha(now)?))
    }

    pub fn is_open(&self, now: Instant) -> bool {
        self.menu(now).is_some()
    }

    pub fn close(&mut self) {
        self.menu = None;
    }

    fn open(&mut self, world: &World, lang: &Lang, now: Instant) {
        self.menu = Some(Menu {
            players: players(world),
            teams: teams(world, lang),
            category: Category::Root,
            page: 0,
            selected: None,
            used: now,
        });
    }

    /// A number key, `slot` 0 to 8. Returns the player to teleport to.
    pub fn key(&mut self, slot: usize, world: &World, lang: &Lang, now: Instant) -> Option<u128> {
        if !self.is_open(now) {
            self.open(world, lang, now);
            return None;
        }
        let menu = self.menu.as_mut()?;
        menu.used = now;
        if menu.entry(slot) == Entry::Empty {
            return None;
        }
        if menu.selected != Some(slot) {
            menu.selected = Some(slot);
            return None;
        }
        self.activate()
    }

    /// The spectator hotbar bind (the middle button): opens the menu or uses the selected entry.
    pub fn use_selected(&mut self, world: &World, lang: &Lang, now: Instant) -> Option<u128> {
        if !self.is_open(now) {
            self.open(world, lang, now);
            return None;
        }
        self.menu.as_mut()?.used = now;
        self.activate()
    }

    /// Wheel notches with the menu open, positive away from the user: the selection moves left,
    /// over empty slots, and stops at the ends.
    pub fn scroll(&mut self, notches: i32, now: Instant) {
        if !self.is_open(now) {
            return;
        }
        let Some(menu) = self.menu.as_mut() else {
            return;
        };
        menu.used = now;
        for _ in 0..notches.unsigned_abs().min(SLOTS as u32) {
            let from = menu.selected.map_or(-1, |slot| slot as isize);
            let step = if notches > 0 { -1 } else { 1 };
            let mut slot = from + step;
            while (0..SLOTS as isize).contains(&slot) && !menu.entry(slot as usize).enabled() {
                slot += step;
            }
            if (0..SLOTS as isize).contains(&slot) {
                menu.selected = Some(slot as usize);
            }
        }
    }

    fn activate(&mut self) -> Option<u128> {
        let menu = self.menu.as_mut()?;
        let slot = menu.selected?;
        let (mut category, mut page, mut teleport) = (menu.category, menu.page, None);
        if !menu.entry(slot).enabled() {
            return None;
        }
        match menu.entry(slot) {
            Entry::Empty => return None,
            Entry::Close => {
                self.menu = None;
                return None;
            }
            Entry::Previous => page = page.saturating_sub(1),
            Entry::Next { .. } => page += 1,
            Entry::Teleport { .. } => category = Category::Players,
            Entry::TeamTeleport { .. } => category = Category::Teams,
            Entry::Team(_) => {
                let first = if page == 0 {
                    0
                } else {
                    FIRST_PAGE + (page - 1) * LATER_PAGE
                };
                category = Category::Members(first + slot - usize::from(page > 0));
            }
            Entry::Player(member) => teleport = Some(member.uuid),
        }
        if category != menu.category {
            (menu.category, menu.page, menu.selected) = (category, 0, None);
        } else {
            menu.page = page;
        }
        teleport
    }
}

fn white(text: String) -> FlatSpan {
    FlatSpan {
        events: None,
        text,
        color: 0x00ff_ffff,
        bold: false,
        marks: 0,
    }
}

fn member(info: &PlayerInfo) -> Member {
    Member {
        uuid: info.uuid,
        name: info.name.clone(),
        properties: info.properties.clone(),
    }
}

fn listed(info: &PlayerInfo) -> bool {
    info.listed && info.game_mode != SPECTATOR
}

/// The order of Java's `UUID.compareTo`: both halves as signed numbers.
fn uuid_order(uuid: u128) -> (i64, i64) {
    ((uuid >> 64) as i64, uuid as i64)
}

fn players(world: &World) -> Vec<Member> {
    let mut players: Vec<Member> = world
        .players
        .iter()
        .filter(|info| listed(info))
        .map(member)
        .collect();
    players.sort_by_key(|m| uuid_order(m.uuid));
    players
}

/// Where a team lands in the real client's list, fitted to its recordings: an open-addressed
/// table of 32 names (doubled while more than three quarters full), the slot from the name's
/// Java string hash times the golden ratio, high bits folded down.
fn team_order(mut names: Vec<&str>) -> Vec<&str> {
    names.sort_unstable();
    let mut size = TEAM_TABLE;
    while names.len() > size * 3 / 4 {
        size *= 2;
    }
    let mut table: Vec<Option<&str>> = vec![None; size];
    for name in names {
        let hash = name.encode_utf16().fold(0u32, |hash, unit| {
            hash.wrapping_mul(31).wrapping_add(u32::from(unit))
        });
        let mixed = hash.wrapping_mul(0x9E37_79B9);
        let mut slot = (mixed ^ (mixed >> 16)) as usize & (size - 1);
        while table[slot].is_some() {
            slot = (slot + 1) & (size - 1);
        }
        table[slot] = Some(name);
    }
    table.into_iter().flatten().collect()
}

fn teams(world: &World, lang: &Lang) -> Vec<TeamEntry> {
    let players = players(world);
    let board = &world.ui.scoreboard;
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as usize);
    team_order(board.team_names().collect())
        .into_iter()
        .filter_map(|name| board.team(name))
        .filter_map(|team| {
            let members: Vec<Member> = players
                .iter()
                .filter(|m| team.members.contains(&m.name))
                .cloned()
                .collect();
            (!members.is_empty()).then(|| TeamEntry {
                title: flatten(&team.display_name, lang),
                color: (0..16).contains(&team.color).then_some(team.color),
                face: (seed / 1000).wrapping_add(team.name.len()) % members.len(),
                members,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teams_are_listed_in_the_order_the_real_client_showed() {
        // `r3_teams`, oracle run 51054661144: the first page's names and, on the second page,
        // the place of the dark blue team.
        let order = team_order(vec![
            "Team1", "zz", "abc", "Q", "lorem", "ipsum", "dolor", "sit", "amet", "consect",
            "adipis", "elit", "sed", "eius",
        ]);
        assert_eq!(
            order[..7],
            ["zz", "sed", "Q", "adipis", "eius", "elit", "consect"]
        );
        assert_eq!(order[12], "Team1");
    }

    #[test]
    fn the_menu_holds_for_three_seconds_and_fades_in_two() {
        let used = Instant::now();
        let menu = Menu {
            players: Vec::new(),
            teams: Vec::new(),
            category: Category::Root,
            page: 0,
            selected: None,
            used,
        };
        let at = |millis| menu.alpha(used + Duration::from_millis(millis));
        assert_eq!(at(0), Some(1.0));
        assert_eq!(at(3000), Some(1.0));
        assert_eq!(at(4000), Some(0.5));
        assert_eq!(at(5000), None);
    }
}
