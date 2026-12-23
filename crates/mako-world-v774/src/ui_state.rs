use mako_protocol::v774::hud::NumberFormat;
use mako_protocol::v774::hud::clientbound::{
    BossBarAction, BossEvent, ChangeDifficulty, ClearTitles, InitializeBorder, ObjectiveAction,
    ResetScore, ServerData, SetActionBarText, SetBorderCenter, SetBorderLerpSize, SetBorderSize,
    SetBorderWarningDelay, SetBorderWarningDistance, SetDisplayObjective, SetObjective,
    SetPlayerTeam, SetScore, SetSubtitleText, SetTitleText, SetTitlesAnimation, TabList,
    TeamAction, TeamParameters, TickingState as TickingStatePacket, TickingStep,
};
use mako_protocol::v774::nbt::Nbt;
use rustc_hash::FxHashMap;

pub const DISPLAY_SLOT_LIST: i32 = 0;
pub const DISPLAY_SLOT_SIDEBAR: i32 = 1;
pub const DISPLAY_SLOT_BELOW_NAME: i32 = 2;
/// Slots 3 to 18 show the sidebar only to members of the team with that
/// colour (Minecraft Wiki, Scoreboard: display slots `sidebar.team.<color>`).
pub const DISPLAY_SLOT_TEAM_FIRST: i32 = 3;
const TEAM_COLOURS: i32 = 16;

const DEFAULT_BORDER_DIAMETER: f64 = 59_999_968.0;
const DEFAULT_BORDER_PORTAL: i32 = 29_999_984;
const DEFAULT_FADE_IN: i32 = 10;
const DEFAULT_STAY: i32 = 70;
const DEFAULT_FADE_OUT: i32 = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct BossBar {
    pub uuid: u128,
    pub title: Nbt,
    pub health: f32,
    pub color: i32,
    pub dividers: i32,
    pub flags: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScoreEntry {
    pub score: i32,
    pub display: Option<Nbt>,
    pub number_format: Option<NumberFormat>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Objective {
    pub name: String,
    pub display_name: Nbt,
    pub render_type: i32,
    pub number_format: Option<NumberFormat>,
    pub scores: FxHashMap<String, ScoreEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Team {
    pub name: String,
    pub display_name: Nbt,
    pub flags: u8,
    pub name_tag_visibility: i32,
    pub collision_rule: i32,
    pub color: i32,
    pub prefix: Nbt,
    pub suffix: Nbt,
    pub members: Vec<String>,
}

impl Team {
    fn from_parameters(name: String, params: &TeamParameters, members: Vec<String>) -> Self {
        Self {
            name,
            display_name: params.display_name.clone(),
            flags: params.flags,
            name_tag_visibility: params.name_tag_visibility,
            collision_rule: params.collision_rule,
            color: params.color,
            prefix: params.prefix.clone(),
            suffix: params.suffix.clone(),
            members,
        }
    }

    fn apply_parameters(&mut self, params: &TeamParameters) {
        self.display_name = params.display_name.clone();
        self.flags = params.flags;
        self.name_tag_visibility = params.name_tag_visibility;
        self.collision_rule = params.collision_rule;
        self.color = params.color;
        self.prefix = params.prefix.clone();
        self.suffix = params.suffix.clone();
    }
}

#[derive(Debug, Clone, Default)]
pub struct Scoreboard {
    objectives: FxHashMap<String, Objective>,
    display_slots: FxHashMap<i32, String>,
    teams: FxHashMap<String, Team>,
    generation: u64,
}

impl Scoreboard {
    /// Changes with every packet that touches objectives, scores, display
    /// slots or teams, so drawn layouts can be cached until it moves.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn touch(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn apply_objective(&mut self, p: &SetObjective) {
        self.touch();
        match &p.action {
            ObjectiveAction::Create {
                display_name,
                render_type,
                number_format,
            } => {
                self.objectives.insert(
                    p.name.clone(),
                    Objective {
                        name: p.name.clone(),
                        display_name: display_name.clone(),
                        render_type: *render_type,
                        number_format: number_format.clone(),
                        scores: FxHashMap::default(),
                    },
                );
            }
            ObjectiveAction::Remove => {
                self.objectives.remove(&p.name);
                self.display_slots.retain(|_, obj| obj != &p.name);
            }
            ObjectiveAction::Update {
                display_name,
                render_type,
                number_format,
            } => {
                if let Some(obj) = self.objectives.get_mut(&p.name) {
                    obj.display_name = display_name.clone();
                    obj.render_type = *render_type;
                    obj.number_format = number_format.clone();
                }
            }
        }
    }

    pub fn apply_display(&mut self, p: &SetDisplayObjective) {
        self.touch();
        if p.objective.is_empty() {
            self.display_slots.remove(&p.slot);
        } else {
            self.display_slots.insert(p.slot, p.objective.clone());
        }
    }

    pub fn apply_score(&mut self, p: &SetScore) -> bool {
        self.touch();
        let Some(obj) = self.objectives.get_mut(&p.objective) else {
            return false;
        };
        obj.scores.insert(
            p.owner.clone(),
            ScoreEntry {
                score: p.score,
                display: p.display.clone(),
                number_format: p.number_format.clone(),
            },
        );
        true
    }

    pub fn reset_score(&mut self, p: &ResetScore) {
        self.touch();
        match &p.objective {
            Some(name) => {
                if let Some(obj) = self.objectives.get_mut(name) {
                    obj.scores.remove(&p.owner);
                }
            }
            None => {
                for obj in self.objectives.values_mut() {
                    obj.scores.remove(&p.owner);
                }
            }
        }
    }

    pub fn apply_team(&mut self, p: &SetPlayerTeam) {
        self.touch();
        match &p.action {
            TeamAction::Create {
                parameters,
                players,
            } => {
                self.remove_members_everywhere(players);
                let mut members = Vec::new();
                for player in players {
                    if !members.contains(player) {
                        members.push(player.clone());
                    }
                }
                self.teams.insert(
                    p.name.clone(),
                    Team::from_parameters(p.name.clone(), parameters, members),
                );
            }
            TeamAction::Remove => {
                self.teams.remove(&p.name);
            }
            TeamAction::Update(parameters) => {
                if let Some(team) = self.teams.get_mut(&p.name) {
                    team.apply_parameters(parameters);
                }
            }
            TeamAction::AddPlayers(players) => {
                if !self.teams.contains_key(&p.name) {
                    return;
                }
                self.remove_members_except(&p.name, players);
                if let Some(team) = self.teams.get_mut(&p.name) {
                    for player in players {
                        if !team.members.contains(player) {
                            team.members.push(player.clone());
                        }
                    }
                }
            }
            TeamAction::RemovePlayers(players) => {
                if let Some(team) = self.teams.get_mut(&p.name) {
                    team.members.retain(|m| !players.contains(m));
                }
            }
        }
    }

    fn remove_members_everywhere(&mut self, players: &[String]) {
        for team in self.teams.values_mut() {
            team.members.retain(|m| !players.contains(m));
        }
    }

    fn remove_members_except(&mut self, keep_team: &str, players: &[String]) {
        for (name, team) in &mut self.teams {
            if name != keep_team {
                team.members.retain(|m| !players.contains(m));
            }
        }
    }

    pub fn objective(&self, name: &str) -> Option<&Objective> {
        self.objectives.get(name)
    }

    pub fn display_objective(&self, slot: i32) -> Option<&Objective> {
        let name = self.display_slots.get(&slot)?;
        self.objectives.get(name)
    }

    pub fn sidebar(&self) -> Option<&Objective> {
        self.display_objective(DISPLAY_SLOT_SIDEBAR)
    }

    /// The sidebar `member` sees: the slot of their team's colour wins over
    /// the shared sidebar slot.
    pub fn sidebar_for(&self, member: &str) -> Option<&Objective> {
        self.team_of(member)
            .filter(|team| (0..TEAM_COLOURS).contains(&team.color))
            .and_then(|team| self.display_objective(DISPLAY_SLOT_TEAM_FIRST + team.color))
            .or_else(|| self.sidebar())
    }

    pub fn team(&self, name: &str) -> Option<&Team> {
        self.teams.get(name)
    }

    pub fn team_names(&self) -> impl Iterator<Item = &str> {
        self.teams.keys().map(String::as_str)
    }

    pub fn team_of(&self, member: &str) -> Option<&Team> {
        self.teams
            .values()
            .find(|team| team.members.iter().any(|m| m == member))
    }

    pub fn clear(&mut self) {
        self.touch();
        self.objectives.clear();
        self.display_slots.clear();
        self.teams.clear();
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TitleState {
    pub title: Option<Nbt>,
    pub subtitle: Option<Nbt>,
    pub action_bar: Option<Nbt>,
    pub fade_in: i32,
    pub stay: i32,
    pub fade_out: i32,
}

impl Default for TitleState {
    fn default() -> Self {
        Self {
            title: None,
            subtitle: None,
            action_bar: None,
            fade_in: DEFAULT_FADE_IN,
            stay: DEFAULT_STAY,
            fade_out: DEFAULT_FADE_OUT,
        }
    }
}

impl TitleState {
    pub fn clear(&mut self, reset_times: bool) {
        self.title = None;
        self.subtitle = None;
        self.action_bar = None;
        if reset_times {
            self.fade_in = DEFAULT_FADE_IN;
            self.stay = DEFAULT_STAY;
            self.fade_out = DEFAULT_FADE_OUT;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldBorder {
    pub center_x: f64,
    pub center_z: f64,
    pub old_diameter: f64,
    pub new_diameter: f64,
    pub lerp_time_ms: i64,
    pub portal_teleport_boundary: i32,
    pub warning_blocks: i32,
    pub warning_time: i32,
}

impl Default for WorldBorder {
    fn default() -> Self {
        Self {
            center_x: 0.0,
            center_z: 0.0,
            old_diameter: DEFAULT_BORDER_DIAMETER,
            new_diameter: DEFAULT_BORDER_DIAMETER,
            lerp_time_ms: 0,
            portal_teleport_boundary: DEFAULT_BORDER_PORTAL,
            warning_blocks: 5,
            warning_time: 15,
        }
    }
}

impl WorldBorder {
    pub fn apply_initialize(&mut self, p: &InitializeBorder) {
        self.center_x = p.center_x;
        self.center_z = p.center_z;
        self.old_diameter = p.old_diameter;
        self.new_diameter = p.new_diameter;
        self.lerp_time_ms = p.lerp_time;
        self.portal_teleport_boundary = p.portal_teleport_boundary;
        self.warning_blocks = p.warning_blocks;
        self.warning_time = p.warning_time;
    }

    pub fn apply_center(&mut self, p: &SetBorderCenter) {
        self.center_x = p.x;
        self.center_z = p.z;
    }

    pub fn apply_lerp_size(&mut self, p: &SetBorderLerpSize) {
        self.old_diameter = p.old_diameter;
        self.new_diameter = p.new_diameter;
        self.lerp_time_ms = p.lerp_time;
    }

    pub fn apply_size(&mut self, p: &SetBorderSize) {
        self.old_diameter = p.diameter;
        self.new_diameter = p.diameter;
        self.lerp_time_ms = 0;
    }

    pub fn apply_warning_delay(&mut self, p: &SetBorderWarningDelay) {
        self.warning_time = p.warning_time;
    }

    pub fn apply_warning_distance(&mut self, p: &SetBorderWarningDistance) {
        self.warning_blocks = p.warning_blocks;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickingState {
    pub tick_rate: f32,
    pub is_frozen: bool,
    pub pending_steps: i32,
}

impl Default for TickingState {
    fn default() -> Self {
        Self {
            tick_rate: 20.0,
            is_frozen: false,
            pending_steps: 0,
        }
    }
}

impl TickingState {
    pub fn apply_state(&mut self, p: &TickingStatePacket) {
        self.tick_rate = p.tick_rate;
        self.is_frozen = p.is_frozen;
    }

    pub fn apply_step(&mut self, p: &TickingStep) {
        self.pending_steps = p.steps;
    }
}

#[derive(Debug, Clone, Default)]
pub struct UiState {
    pub scoreboard: Scoreboard,
    pub boss_bars: Vec<BossBar>,
    pub titles: TitleState,
    pub tab_header: Option<Nbt>,
    pub tab_footer: Option<Nbt>,
    pub difficulty: i32,
    pub difficulty_locked: bool,
    pub border: WorldBorder,
    pub ticking: TickingState,
    pub server_motd: Option<Nbt>,
    pub server_icon: Option<Vec<u8>>,
    /// Moves with every boss bar packet.
    pub boss_generation: u64,
    /// Moves with every tab list header and footer packet.
    pub tab_generation: u64,
}

impl UiState {
    pub fn apply_boss_event(&mut self, p: &BossEvent) {
        self.boss_generation = self.boss_generation.wrapping_add(1);
        match &p.action {
            BossBarAction::Add {
                title,
                health,
                color,
                dividers,
                flags,
            } => {
                let bar = BossBar {
                    uuid: p.uuid,
                    title: title.clone(),
                    health: *health,
                    color: *color,
                    dividers: *dividers,
                    flags: *flags,
                };
                if let Some(slot) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    *slot = bar;
                } else {
                    self.boss_bars.push(bar);
                }
            }
            BossBarAction::Remove => {
                self.boss_bars.retain(|b| b.uuid != p.uuid);
            }
            BossBarAction::UpdateHealth(health) => {
                if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    bar.health = *health;
                }
            }
            BossBarAction::UpdateTitle(title) => {
                if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    bar.title = title.clone();
                }
            }
            BossBarAction::UpdateStyle { color, dividers } => {
                if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    bar.color = *color;
                    bar.dividers = *dividers;
                }
            }
            BossBarAction::UpdateFlags(flags) => {
                if let Some(bar) = self.boss_bars.iter_mut().find(|b| b.uuid == p.uuid) {
                    bar.flags = *flags;
                }
            }
        }
    }

    pub fn boss_bar(&self, uuid: u128) -> Option<&BossBar> {
        self.boss_bars.iter().find(|b| b.uuid == uuid)
    }

    pub fn apply_difficulty(&mut self, p: &ChangeDifficulty) {
        self.difficulty = p.difficulty;
        self.difficulty_locked = p.locked;
    }

    pub fn apply_clear_titles(&mut self, p: &ClearTitles) {
        self.titles.clear(p.reset_times);
    }

    pub fn apply_title(&mut self, p: &SetTitleText) {
        self.titles.title = Some(p.text.clone());
    }

    pub fn apply_subtitle(&mut self, p: &SetSubtitleText) {
        self.titles.subtitle = Some(p.text.clone());
    }

    pub fn apply_action_bar(&mut self, p: &SetActionBarText) {
        self.titles.action_bar = Some(p.text.clone());
    }

    pub fn apply_title_times(&mut self, p: &SetTitlesAnimation) {
        self.titles.fade_in = p.fade_in;
        self.titles.stay = p.stay;
        self.titles.fade_out = p.fade_out;
    }

    pub fn apply_tab_list(&mut self, p: &TabList) {
        self.tab_generation = self.tab_generation.wrapping_add(1);
        self.tab_header = Some(p.header.clone());
        self.tab_footer = Some(p.footer.clone());
    }

    pub fn apply_ticking_state(&mut self, p: &TickingStatePacket) {
        self.ticking.apply_state(p);
    }

    pub fn apply_ticking_step(&mut self, p: &TickingStep) {
        self.ticking.apply_step(p);
    }

    pub fn apply_server_data(&mut self, p: &ServerData) {
        self.server_motd = Some(p.motd.clone());
        self.server_icon = p.icon.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Nbt {
        Nbt::String(s.into())
    }

    #[test]
    fn scoreboard_tracks_objectives_scores_display_and_teams() {
        let mut sb = Scoreboard::default();
        sb.apply_objective(&SetObjective {
            name: "kills".into(),
            action: ObjectiveAction::Create {
                display_name: text("Kills"),
                render_type: 0,
                number_format: Some(NumberFormat::Blank),
            },
        });
        sb.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_SIDEBAR,
            objective: "kills".into(),
        });
        assert!(sb.apply_score(&SetScore {
            owner: "Steve".into(),
            objective: "kills".into(),
            score: 12,
            display: Some(text("Hero")),
            number_format: None,
        }));
        assert!(sb.apply_score(&SetScore {
            owner: "Alex".into(),
            objective: "kills".into(),
            score: 8,
            display: None,
            number_format: None,
        }));
        assert!(!sb.apply_score(&SetScore {
            owner: "Ghost".into(),
            objective: "missing".into(),
            score: 1,
            display: None,
            number_format: None,
        }));

        sb.apply_objective(&SetObjective {
            name: "kills".into(),
            action: ObjectiveAction::Update {
                display_name: text("Top Kills"),
                render_type: 1,
                number_format: None,
            },
        });
        let sidebar = sb.sidebar().unwrap();
        assert_eq!(sidebar.display_name, text("Top Kills"));
        assert_eq!(sidebar.scores["Steve"].score, 12);

        sb.reset_score(&ResetScore {
            owner: "Alex".into(),
            objective: Some("kills".into()),
        });
        assert!(!sb.objective("kills").unwrap().scores.contains_key("Alex"));
        sb.reset_score(&ResetScore {
            owner: "Steve".into(),
            objective: None,
        });
        assert!(sb.objective("kills").unwrap().scores.is_empty());

        sb.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_SIDEBAR,
            objective: String::new(),
        });
        assert!(sb.sidebar().is_none());

        sb.apply_objective(&SetObjective {
            name: "kills".into(),
            action: ObjectiveAction::Remove,
        });
        assert!(sb.objective("kills").is_none());

        let red = TeamParameters {
            display_name: text("Red"),
            flags: 0x01,
            name_tag_visibility: 0,
            collision_rule: 1,
            color: 12,
            prefix: text("[R]"),
            suffix: text(""),
        };
        let blue = TeamParameters {
            display_name: text("Blue"),
            flags: 0x02,
            name_tag_visibility: 0,
            collision_rule: 0,
            color: 9,
            prefix: text("[B]"),
            suffix: text(""),
        };
        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::Create {
                parameters: Box::new(red),
                players: vec!["Steve".into(), "Steve".into(), "Alex".into()],
            },
        });
        sb.apply_team(&SetPlayerTeam {
            name: "blue".into(),
            action: TeamAction::Create {
                parameters: Box::new(blue.clone()),
                players: vec!["Alex".into()],
            },
        });
        assert_eq!(sb.team("red").unwrap().members, ["Steve"]);
        assert_eq!(sb.team_of("Alex").unwrap().name, "blue");

        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::AddPlayers(vec!["Alex".into()]),
        });
        assert_eq!(sb.team_of("Alex").unwrap().name, "red");
        assert!(sb.team("blue").unwrap().members.is_empty());

        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::RemovePlayers(vec!["Steve".into()]),
        });
        assert_eq!(sb.team("red").unwrap().members, ["Alex"]);

        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::Update(Box::new(blue)),
        });
        assert_eq!(sb.team("red").unwrap().color, 9);
        assert_eq!(sb.team("red").unwrap().members, ["Alex"]);

        sb.apply_team(&SetPlayerTeam {
            name: "red".into(),
            action: TeamAction::Remove,
        });
        assert!(sb.team("red").is_none());
        sb.clear();
        assert!(sb.team("blue").is_none());
    }

    #[test]
    fn ui_state_tracks_boss_bars_titles_border_ticking_and_tab() {
        let mut ui = UiState::default();
        let b1 = 10u128;
        let b2 = 20u128;
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::Add {
                title: text("Dragon"),
                health: 1.0,
                color: 5,
                dividers: 0,
                flags: 0x04,
            },
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b2,
            action: BossBarAction::Add {
                title: text("Wither"),
                health: 0.5,
                color: 2,
                dividers: 3,
                flags: 0,
            },
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::UpdateHealth(0.6),
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::UpdateTitle(text("Enraged")),
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::UpdateStyle {
                color: 4,
                dividers: 2,
            },
        });
        ui.apply_boss_event(&BossEvent {
            uuid: b1,
            action: BossBarAction::UpdateFlags(0x07),
        });
        assert_eq!(ui.boss_bars.len(), 2);
        let first = ui.boss_bar(b1).unwrap();
        assert_eq!(first.title, text("Enraged"));
        assert_eq!(first.health, 0.6);
        assert_eq!((first.color, first.dividers, first.flags), (4, 2, 0x07));
        ui.apply_boss_event(&BossEvent {
            uuid: b2,
            action: BossBarAction::Remove,
        });
        assert_eq!(ui.boss_bars.len(), 1);

        ui.apply_title(&SetTitleText {
            text: text("Fight!"),
        });
        ui.apply_subtitle(&SetSubtitleText { text: text("Go") });
        ui.apply_action_bar(&SetActionBarText { text: text("10s") });
        ui.apply_title_times(&SetTitlesAnimation {
            fade_in: 2,
            stay: 30,
            fade_out: 4,
        });
        ui.apply_clear_titles(&ClearTitles { reset_times: false });
        assert_eq!(ui.titles.title, None);
        assert_eq!(ui.titles.fade_in, 2);
        ui.apply_clear_titles(&ClearTitles { reset_times: true });
        assert_eq!(ui.titles, TitleState::default());

        ui.border.apply_initialize(&InitializeBorder {
            center_x: 100.0,
            center_z: -50.0,
            old_diameter: 1000.0,
            new_diameter: 500.0,
            lerp_time: 10_000,
            portal_teleport_boundary: 1024,
            warning_blocks: 12,
            warning_time: 20,
        });
        ui.border.apply_center(&SetBorderCenter { x: 0.0, z: 0.0 });
        ui.border.apply_lerp_size(&SetBorderLerpSize {
            old_diameter: 500.0,
            new_diameter: 100.0,
            lerp_time: 5_000,
        });
        ui.border
            .apply_warning_delay(&SetBorderWarningDelay { warning_time: 5 });
        ui.border
            .apply_warning_distance(&SetBorderWarningDistance { warning_blocks: 3 });
        assert_eq!(ui.border.new_diameter, 100.0);
        ui.border.apply_size(&SetBorderSize { diameter: 64.0 });
        assert_eq!(ui.border.old_diameter, 64.0);
        assert_eq!(ui.border.lerp_time_ms, 0);

        ui.apply_difficulty(&ChangeDifficulty {
            difficulty: 3,
            locked: true,
        });
        assert_eq!((ui.difficulty, ui.difficulty_locked), (3, true));
        ui.apply_ticking_state(&TickingStatePacket {
            tick_rate: 40.0,
            is_frozen: true,
        });
        ui.apply_ticking_step(&TickingStep { steps: 5 });
        assert_eq!(
            (
                ui.ticking.tick_rate,
                ui.ticking.is_frozen,
                ui.ticking.pending_steps
            ),
            (40.0, true, 5)
        );
        ui.apply_tab_list(&TabList {
            header: text("Top"),
            footer: text("Bottom"),
        });
        ui.apply_server_data(&ServerData {
            motd: text("Mako"),
            icon: Some(vec![1, 2, 3]),
        });
        assert_eq!(ui.tab_header, Some(text("Top")));
        assert_eq!(ui.tab_footer, Some(text("Bottom")));
        assert_eq!(ui.server_motd, Some(text("Mako")));
        assert_eq!(ui.server_icon.as_deref(), Some(&[1, 2, 3][..]));
    }

    fn objective(sb: &mut Scoreboard, name: &str) {
        sb.apply_objective(&SetObjective {
            name: name.into(),
            action: ObjectiveAction::Create {
                display_name: text(name),
                render_type: 0,
                number_format: None,
            },
        });
    }

    fn team(sb: &mut Scoreboard, name: &str, color: i32, players: &[&str]) {
        sb.apply_team(&SetPlayerTeam {
            name: name.into(),
            action: TeamAction::Create {
                parameters: Box::new(TeamParameters {
                    display_name: text(name),
                    flags: 0,
                    name_tag_visibility: 0,
                    collision_rule: 0,
                    color,
                    prefix: text(""),
                    suffix: text(""),
                }),
                players: players.iter().map(|p| (*p).to_string()).collect(),
            },
        });
    }

    #[test]
    fn a_team_colour_sidebar_wins_for_its_members_only() {
        let mut sb = Scoreboard::default();
        objective(&mut sb, "all");
        objective(&mut sb, "reds");
        sb.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_SIDEBAR,
            objective: "all".into(),
        });
        sb.apply_display(&SetDisplayObjective {
            slot: DISPLAY_SLOT_TEAM_FIRST + 12,
            objective: "reds".into(),
        });
        team(&mut sb, "red", 12, &["Steve"]);
        team(&mut sb, "plain", 21, &["Alex"]);
        assert_eq!(sb.sidebar_for("Steve").unwrap().name, "reds");
        assert_eq!(sb.sidebar_for("Alex").unwrap().name, "all");
        assert_eq!(sb.sidebar_for("Nobody").unwrap().name, "all");
    }

    #[test]
    fn every_change_moves_the_generations() {
        let mut sb = Scoreboard::default();
        let mut seen = sb.generation();
        let mut moved = |sb: &Scoreboard| {
            let changed = sb.generation() != seen;
            seen = sb.generation();
            changed
        };
        objective(&mut sb, "kills");
        assert!(moved(&sb));
        sb.apply_score(&SetScore {
            owner: "Steve".into(),
            objective: "kills".into(),
            score: 1,
            display: None,
            number_format: None,
        });
        assert!(moved(&sb));
        team(&mut sb, "red", 12, &["Steve"]);
        assert!(moved(&sb));
        sb.reset_score(&ResetScore {
            owner: "Steve".into(),
            objective: None,
        });
        assert!(moved(&sb));
        assert!(!moved(&sb));

        let mut ui = UiState::default();
        let (boss, tab) = (ui.boss_generation, ui.tab_generation);
        ui.apply_boss_event(&BossEvent {
            uuid: 1,
            action: BossBarAction::Remove,
        });
        ui.apply_tab_list(&TabList {
            header: text("a"),
            footer: text("b"),
        });
        assert_ne!(ui.boss_generation, boss);
        assert_ne!(ui.tab_generation, tab);
    }
}
