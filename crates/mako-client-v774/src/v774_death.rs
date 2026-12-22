use mako_protocol::v774::play::serverbound::{CLIENT_COMMAND_RESPAWN, ClientCommand};
use mako_protocol::v774::session::PlayEvent;
use mako_render::{Ui, Weight, rgb, rgba};

use crate::widgets::Rect;

// Vanilla enables the death-screen buttons 20 ticks (1 s) after the screen
// opens; the 1.8.9 client mirrors this as DEATH_BUTTON_DELAY in hud.rs.
const ACTIVATE_SECONDS: f32 = 1.0;

// Fullscreen death gradient, the vanilla colors the 1.8.9 client also uses.
const DEATH_TOP: u32 = 0x500000;
const DEATH_TOP_ALPHA: f32 = 96.0 / 255.0;
const DEATH_BOTTOM: u32 = 0x803030;
const DEATH_BOTTOM_ALPHA: f32 = 160.0 / 255.0;

const WHITE: u32 = 0xffffff;
const TEXT: u32 = 0xe0e0e0;
const HOVER: u32 = 0xffffa0;
const DISABLED: u32 = 0xa0a0a0;

const TITLE_SIZE: f32 = 16.0;
const TITLE_Y: f32 = 60.0;
const SCORE_Y: f32 = 100.0;
const SCORE_COLOUR: u32 = 0xffff55;
const LABEL_SIZE: f32 = 8.0;
const BUTTON_W: f32 = 200.0;
const BUTTON_H: f32 = 20.0;
const RESPAWN_ROW: f32 = 72.0;

// Death overlay and respawn handshake for the 1.21.11 client.
//
// Vanilla opens the death screen on the Player Combat Kill packet; in vanilla
// gameplay death is the only way health reaches zero, and the baseline
// integrated server reports death only through Update Health, so the trigger
// here is health <= 0. While dead the death screen owns the keyboard and the
// mouse, so interaction input (digging, placing, hotbar keys) stops and
// movement input reads as zero; the physics tick and its movement packets
// keep their usual cadence, which the server ignores while the player is
// dead. Neither the Minecraft Wiki protocol pages nor minecraft-data describe
// what vanilla 1.21.11 sends while dead; the frozen input follows from the
// screen owning the input devices, and Azalea (MIT) treats "dead" the same
// way (0 health, respawn through Client Command action 0).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Death {
    dead: bool,
    sent: bool,
    dead_for: f32,
    /// The server's death message (Player Combat Kill), under the title.
    message: String,
    /// The score line: its text before the number, and the number.
    score: (String, String),
}

impl Death {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Keeps the death message of the server; hostile text is cut to a screen's worth.
    pub fn set_message(&mut self, text: String) {
        self.message = text.chars().take(256).collect();
    }

    /// `translation` is the language file's line with `%s` for the number, if it has one.
    pub fn set_score(&mut self, score: i32, translation: Option<&str>) {
        let line = translation.unwrap_or("Score: %s");
        let label = line.split("%s").next().unwrap_or(line);
        self.score = (label.chars().take(64).collect(), score.to_string());
    }

    pub fn is_dead(&self) -> bool {
        self.dead
    }

    pub fn screen_open(&self) -> bool {
        self.dead && !self.sent
    }

    pub fn apply_event(&mut self, event: &PlayEvent) -> bool {
        match event {
            PlayEvent::Health(health) => {
                let dead = health.health <= 0.0;
                if dead == self.dead {
                    return false;
                }
                if dead {
                    self.dead_for = 0.0;
                    self.dead = true;
                    return true;
                }
                self.dead = false;
                self.sent = false;
                self.message.clear();
            }
            PlayEvent::Respawn(_) | PlayEvent::Joined(_) => self.reset(),
            _ => {}
        }
        false
    }

    pub fn advance(&mut self, dt: f32) {
        let dt = dt.max(0.0);
        if self.dead {
            self.dead_for += dt;
        }
    }

    fn activated(&self) -> bool {
        self.dead_for >= ACTIVATE_SECONDS
    }

    pub fn respawn_available(&self, hardcore: bool) -> bool {
        self.screen_open() && self.activated() && !hardcore
    }

    pub fn perform_respawn(&mut self, hardcore: bool) -> Option<ClientCommand> {
        if !self.respawn_available(hardcore) {
            return None;
        }
        self.sent = true;
        Some(ClientCommand {
            action: CLIENT_COMMAND_RESPAWN,
        })
    }

    pub fn respawn_rect(width: f32, height: f32) -> Rect {
        Rect::new(
            (width / 2.0).floor() - BUTTON_W / 2.0,
            (height / 4.0).floor() + RESPAWN_ROW,
            BUTTON_W,
            BUTTON_H,
        )
    }

    pub fn click(
        &mut self,
        cursor: (f32, f32),
        size: (f32, f32),
        hardcore: bool,
    ) -> Option<ClientCommand> {
        if !self.respawn_available(hardcore) {
            return None;
        }
        if Self::respawn_rect(size.0, size.1).contains(cursor) {
            self.perform_respawn(hardcore)
        } else {
            None
        }
    }

    pub fn draw(&self, ui: &mut Ui, hardcore: bool, cursor: (f32, f32)) {
        let (w, h) = ui.size();
        if !self.screen_open() {
            return;
        }
        ui.gradient_rect(
            (0.0, 0.0, w, h),
            (
                rgba(DEATH_TOP, DEATH_TOP_ALPHA),
                rgba(DEATH_BOTTOM, DEATH_BOTTOM_ALPHA),
            ),
            0.0,
        );
        let title = if hardcore { "Game over!" } else { "You died!" };
        let title_width = ui.text_width(title, TITLE_SIZE, Weight::Regular);
        let x = (w / 2.0 - title_width / 2.0).floor();
        ui.text(x, TITLE_Y, title, TITLE_SIZE, Weight::Regular, rgb(WHITE));
        if !self.message.is_empty() {
            let width = ui.text_width(&self.message, LABEL_SIZE, Weight::Regular);
            let x = (w / 2.0 - width / 2.0).floor();
            ui.text(
                x,
                TITLE_Y + 24.0,
                &self.message,
                LABEL_SIZE,
                Weight::Regular,
                rgb(WHITE),
            );
        }
        let (label, score) = &self.score;
        let width = ui.text_width(label, LABEL_SIZE, Weight::Regular);
        let total = width + ui.text_width(score, LABEL_SIZE, Weight::Regular);
        let x = (w / 2.0 - total / 2.0).floor();
        ui.text(x, SCORE_Y, label, LABEL_SIZE, Weight::Regular, rgb(WHITE));
        ui.text(
            x + width,
            SCORE_Y,
            score,
            LABEL_SIZE,
            Weight::Regular,
            rgb(SCORE_COLOUR),
        );
        if hardcore {
            return;
        }
        let rect = Self::respawn_rect(w, h);
        let enabled = self.activated();
        let hover = enabled && rect.contains(cursor);
        let fill = match (enabled, hover) {
            (false, _) => rgba(0x2a2a2a, 0.6),
            (true, false) => rgba(0x3a3a3a, 0.75),
            (true, true) => rgba(0x4a4a4a, 0.85),
        };
        ui.stroke(
            rect.x - 1.0,
            rect.y - 1.0,
            rect.w + 2.0,
            rect.h + 2.0,
            rgba(0, 0.5),
            0.0,
            1.0,
        );
        ui.rect(rect.x, rect.y, rect.w, rect.h, fill, 0.0);
        let label = "Respawn";
        let label_width = ui.text_width(label, LABEL_SIZE, Weight::Regular);
        let label_x = rect.x + ((rect.w - label_width) / 2.0).floor();
        let label_y = rect.y + ((rect.h - ui.line_height(LABEL_SIZE)) / 2.0).floor();
        let color = match (enabled, hover) {
            (false, _) => DISABLED,
            (true, true) => HOVER,
            (true, false) => TEXT,
        };
        ui.text(
            label_x,
            label_y,
            label,
            LABEL_SIZE,
            Weight::Regular,
            rgb(color),
        );
    }
}

/// The "Leave Bed" button of a sleeping player.
pub fn bed_button(width: f32, height: f32) -> Rect {
    Rect::new(
        (width / 2.0).floor() - BUTTON_W / 2.0,
        height - 40.0,
        BUTTON_W,
        BUTTON_H,
    )
}

pub fn draw_bed(ui: &mut Ui, cursor: (f32, f32), translation: Option<&str>) {
    let (w, h) = ui.size();
    let rect = bed_button(w, h);
    let hover = rect.contains(cursor);
    let label = translation.unwrap_or("Leave Bed");
    crate::v774_options::draw_button(ui, rect, label, true, hover, 0xffffff);
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::play::clientbound::SetHealth;
    use mako_protocol::v774::play::serverbound::CLIENT_COMMAND_RESPAWN;

    use super::*;

    const SIZE: (f32, f32) = (427.0, 240.0);

    fn health(value: f32) -> PlayEvent {
        PlayEvent::Health(SetHealth {
            health: value,
            food: 20,
            saturation: 5.0,
        })
    }

    fn hurt(entity_id: i32) -> PlayEvent {
        PlayEvent::HurtAnimation(mako_protocol::v774::entities::clientbound::HurtAnimation {
            entity_id,
            yaw: 0.0,
        })
    }

    fn damage(entity_id: i32) -> PlayEvent {
        PlayEvent::DamageEvent(Box::new(
            mako_protocol::v774::hud::clientbound::DamageEvent {
                entity_id,
                source_type_id: 0,
                source_cause_id: None,
                source_direct_id: None,
                source_position: None,
            },
        ))
    }

    #[test]
    fn the_death_message_waits_for_the_screen_and_clears_on_revival() {
        let mut death = Death::default();
        death.set_message("Tester was slain by Zombie".into());
        death.apply_event(&health(0.0));
        assert_eq!(death.message, "Tester was slain by Zombie");
        death.apply_event(&health(20.0));
        assert!(death.message.is_empty());
    }

    #[test]
    fn health_zero_opens_the_death_screen_and_healing_releases_it() {
        let mut death = Death::default();
        assert!(!death.is_dead());
        assert!(!death.screen_open());
        assert!(!death.apply_event(&health(20.0)));
        assert!(!death.is_dead());
        assert!(death.apply_event(&health(0.0)));
        assert!(death.is_dead());
        assert!(death.screen_open());
        assert!(!death.apply_event(&health(0.0)), "no repeated death edge");
        assert!(!death.apply_event(&health(20.0)));
        assert!(!death.is_dead());
        assert!(!death.screen_open());
    }

    #[test]
    fn respawn_waits_one_second_and_sends_exactly_once() {
        let mut death = Death::default();
        death.apply_event(&health(0.0));
        assert_eq!(death.perform_respawn(false), None);
        death.advance(0.5);
        assert_eq!(death.perform_respawn(false), None);
        death.advance(0.5);
        let command = death.perform_respawn(false);
        assert_eq!(
            command,
            Some(ClientCommand {
                action: CLIENT_COMMAND_RESPAWN
            })
        );
        assert!(death.is_dead(), "stays dead until the server answers");
        assert!(!death.screen_open(), "the screen closes like vanilla");
        assert_eq!(death.perform_respawn(false), None);
    }

    #[test]
    fn hardcore_never_respawns() {
        let mut death = Death::default();
        death.apply_event(&health(0.0));
        death.advance(ACTIVATE_SECONDS);
        assert!(!death.respawn_available(true));
        assert_eq!(death.perform_respawn(true), None);
        assert!(death.screen_open());
    }

    #[test]
    fn respawn_and_join_events_reset_the_overlay() {
        let mut death = Death::default();
        death.apply_event(&health(0.0));
        death.advance(ACTIVATE_SECONDS);
        death.perform_respawn(false);
        death.apply_event(&PlayEvent::Respawn(Box::new(respawn_packet())));
        assert_eq!(death, Death::default());
        death.apply_event(&health(0.0));
        death.advance(ACTIVATE_SECONDS);
        death.perform_respawn(false);
        death.apply_event(&joined_packet());
        assert_eq!(death, Death::default());
    }

    #[test]
    fn clicking_the_button_respawns_only_after_activation() {
        let mut death = Death::default();
        death.apply_event(&health(0.0));
        let rect = Death::respawn_rect(SIZE.0, SIZE.1);
        assert_eq!((rect.x, rect.y), (113.0, 132.0));
        let inside = (rect.x + 5.0, rect.y + 5.0);
        death.advance(ACTIVATE_SECONDS);
        assert!(death.click((0.0, 0.0), SIZE, false).is_none());
        assert_eq!(
            death.click(inside, SIZE, false),
            Some(ClientCommand {
                action: CLIENT_COMMAND_RESPAWN
            })
        );
        assert!(death.click(inside, SIZE, false).is_none());
        let mut fresh = Death::default();
        fresh.apply_event(&health(0.0));
        assert!(fresh.click(inside, SIZE, false).is_none(), "not yet active");
    }

    #[test]
    fn drawing_nothing_when_alive_and_not_even_after_a_hit() {
        let mut death = Death::default();
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);
        death.draw(&mut ui, false, (0.0, 0.0));
        assert_eq!(ui.vertex_count(), 0);
        death.apply_event(&hurt(7));
        death.apply_event(&damage(7));
        ui.begin(1280, 720, 3.0);
        death.draw(&mut ui, false, (0.0, 0.0));
        assert_eq!(
            ui.vertex_count(),
            0,
            "a hit tilts the camera, nothing covers the screen"
        );
    }

    #[test]
    fn the_death_screen_draws_the_gradient_and_the_button() {
        let mut death = Death::default();
        death.apply_event(&health(0.0));
        let mut ui = Ui::new();
        ui.begin(1280, 720, 3.0);
        death.draw(&mut ui, false, (0.0, 0.0));
        let open_quads = ui.vertex_count() / 4;
        assert!(open_quads >= 3, "gradient, title glyphs and the button");
        death.advance(ACTIVATE_SECONDS);
        death.perform_respawn(false);
        ui.begin(1280, 720, 3.0);
        death.draw(&mut ui, false, (0.0, 0.0));
        assert_eq!(
            ui.vertex_count(),
            0,
            "the screen closed and the flash faded during the wait"
        );
        let mut hardcore = Death::default();
        hardcore.apply_event(&health(0.0));
        ui.begin(1280, 720, 3.0);
        hardcore.draw(&mut ui, true, (0.0, 0.0));
        let hardcore_quads = ui.vertex_count() / 4;
        assert!(hardcore_quads >= 2, "gradient and title, no respawn button");
        assert!(hardcore_quads < open_quads);
    }

    fn respawn_packet() -> mako_protocol::v774::play::clientbound::Respawn {
        mako_protocol::v774::play::clientbound::Respawn {
            spawn: mako_protocol::v774::play::SpawnInfo {
                dimension_type: 0,
                dimension: "minecraft:overworld".into(),
                hashed_seed: 0,
                game_mode: 0,
                previous_game_mode: 0,
                debug: false,
                flat: false,
                death: None,
                portal_cooldown: 0,
                sea_level: 63,
            },
            copy_metadata: 0,
        }
    }

    fn joined_packet() -> PlayEvent {
        PlayEvent::Joined(Box::new(mako_protocol::v774::play::clientbound::Login {
            entity_id: 7,
            hardcore: false,
            world_names: vec!["minecraft:overworld".into()],
            max_players: 20,
            view_distance: 8,
            simulation_distance: 8,
            reduced_debug_info: false,
            respawn_screen: true,
            limited_crafting: false,
            spawn: mako_protocol::v774::play::SpawnInfo {
                dimension_type: 0,
                dimension: "minecraft:overworld".into(),
                hashed_seed: 0,
                game_mode: 0,
                previous_game_mode: 0,
                debug: false,
                flat: false,
                death: None,
                portal_cooldown: 0,
                sea_level: 63,
            },
            enforces_secure_chat: false,
        }))
    }
}

#[cfg(test)]
mod loopback {
    use std::sync::Arc;

    use mako_integrated_server::v774::{
        FlatBlocks, HostConfig, LocalServer, SavesV774, ServerConfig, TcpHost, WorldTypeV774,
    };
    use mako_integrated_server::{GameMode, now_ms};
    use mako_physics_v774::{Aabb, BlockPhysics, CollisionWorld};
    use mako_protocol::v774::play::serverbound as play_sb;
    use mako_protocol::v774::{ConnectOptions, PlayEvent, PlaySender, PlaySession, connect};
    use mako_world_v774::{BlockRegistry, ItemRegistry};

    use crate::v774_hud::HudInput;
    use crate::v774_player::{LocalPlayer, Outgoing};

    use super::*;

    const BLOCKS_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:grass_block": {"states": [{"id": 2, "default": true}]},
        "minecraft:dirt": {"states": [{"id": 3, "default": true}]},
        "minecraft:bedrock": {"states": [{"id": 4, "default": true}]},
        "minecraft:water": {"states": [{"id": 7, "default": true, "properties": {"level": "0"}}]}
    }"#;

    const ITEMS_REPORT: &[u8] = br#"{
        "minecraft:stone": {},
        "minecraft:dirt": {}
    }"#;

    fn survival_host(dir: &std::path::Path) -> TcpHost {
        let saves = SavesV774::new(Some(dir.join("saves-1.21.11")));
        let (folder, _) = saves
            .create("Test", 0, GameMode::Survival, WorldTypeV774::Flat, now_ms())
            .unwrap();
        let blocks = Arc::new(BlockRegistry::from_blocks_report(BLOCKS_REPORT).unwrap());
        let items = Arc::new(ItemRegistry::from_items_report(ITEMS_REPORT).unwrap());
        let target = saves.open_locked(&folder, blocks.clone(), items).unwrap();
        let flat = FlatBlocks::from_registry(&blocks);
        let server = LocalServer::spawn_saved(ServerConfig::default(), flat, target).unwrap();
        TcpHost::start(server, HostConfig::localhost(0)).unwrap()
    }

    struct Ground;

    impl CollisionWorld for Ground {
        fn block_physics(&self, _x: i32, y: i32, _z: i32) -> BlockPhysics {
            if y < -60 {
                BlockPhysics::SOLID
            } else {
                BlockPhysics::AIR
            }
        }

        fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<Aabb>) {
            if y < -60 {
                let (x, y, z) = (f64::from(x), f64::from(y), f64::from(z));
                out.push(Aabb::new(x, y, z, x + 1.0, y + 1.0, z + 1.0));
            }
        }

        fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
            true
        }
    }

    struct Client {
        play: PlaySession,
        options: ConnectOptions,
        sender: PlaySender,
        local: LocalPlayer,
        death: Death,
        out: Vec<Outgoing>,
    }

    impl Client {
        fn connect(host: &TcpHost) -> Self {
            let addr = host.local_addr();
            let options = ConnectOptions::default();
            let play = connect(
                &addr.ip().to_string(),
                addr.port(),
                "Doomed",
                42,
                None,
                &options,
            )
            .unwrap()
            .play()
            .unwrap();
            let sender = play.sender();
            Self {
                play,
                options,
                sender,
                local: LocalPlayer::new(),
                death: Death::default(),
                out: Vec::new(),
            }
        }

        fn flush(&mut self) {
            for packet in self.out.drain(..) {
                packet.send(&self.sender).unwrap();
            }
        }

        fn apply(&mut self, event: &PlayEvent) {
            self.death.apply_event(event);
            if self.local.apply_event(event, &mut self.out) {
                self.flush();
                return;
            }
            match event {
                PlayEvent::Joined(login) => {
                    self.local
                        .join(login.entity_id, login.spawn.game_mode, login.hardcore);
                }
                PlayEvent::Respawn(respawn) => {
                    let entity_id = self.local.entity_id();
                    let hardcore = self.local.hardcore();
                    self.local
                        .join(entity_id, respawn.spawn.game_mode, hardcore);
                }
                _ => {}
            }
            self.flush();
        }

        fn pump_until(&mut self, wanted: impl Fn(&PlayEvent) -> bool) -> PlayEvent {
            for _ in 0..4096 {
                let event = self.play.next_event(&self.options).unwrap();
                self.apply(&event);
                if wanted(&event) {
                    return event;
                }
            }
            panic!("the wanted event never arrived");
        }

        fn hud_health(&self) -> f32 {
            HudInput::from_player(&self.local, true, false).health
        }

        // The same movement packets the client physics emits on a real fall;
        // the server measures fall distance from their deltas.
        fn fall(&self, from_y: f64, ground_y: f64, step: f64) {
            let send = |y: f64, on_ground: bool| {
                self.sender
                    .send(&play_sb::MovePlayerPos {
                        x: 0.5,
                        y,
                        z: 0.5,
                        flags: u8::from(on_ground),
                    })
                    .unwrap();
            };
            send(from_y, false);
            let mut y = from_y;
            while y > ground_y {
                y = (y - step).max(ground_y);
                send(y, false);
            }
            send(ground_y, true);
        }
    }

    #[test]
    fn a_real_fall_hurts_kills_and_respawns_the_windowed_client_over_tcp() {
        let temp = tempfile::tempdir().unwrap();
        let host = survival_host(temp.path());
        let mut client = Client::connect(&host);
        client.pump_until(|event| matches!(event, PlayEvent::Position(_)));
        assert!(client.local.is_positioned());
        assert_eq!(client.hud_health(), 20.0);
        assert!(!client.death.screen_open());

        client.fall(-50.0, -60.0, 1.0);
        let event = client
            .pump_until(|event| matches!(event, PlayEvent::Health(health) if health.health < 20.0));
        let PlayEvent::Health(health) = event else {
            unreachable!();
        };
        assert_eq!(health.health, 13.0, "ten blocks cost seven damage");
        assert_eq!(client.hud_health(), 13.0);
        assert!(!client.death.screen_open());

        client.fall(-30.0, -60.0, 1.5);
        client
            .pump_until(|event| matches!(event, PlayEvent::Health(health) if health.health <= 0.0));
        assert!(client.death.is_dead());
        assert!(client.death.screen_open());
        assert_eq!(client.hud_health(), 0.0);

        let mut out = Vec::new();
        client
            .local
            .press_attack(&Ground, std::iter::empty(), &mut out);
        client.local.press_use(&Ground, &mut out);
        client.local.select_slot(3, &mut out);
        assert!(out.is_empty(), "interaction input is frozen while dead");

        client.death.advance(ACTIVATE_SECONDS);
        let command = client.death.perform_respawn(false).unwrap();
        client.out.push(Outgoing::Command(command));
        client.flush();
        client.pump_until(|event| matches!(event, PlayEvent::Respawn(_)));
        assert!(!client.death.is_dead());
        assert!(!client.death.screen_open());
        assert!(
            !client.local.is_positioned(),
            "position resets until the respawn teleport"
        );
        client.pump_until(|event| matches!(event, PlayEvent::Position(_)));
        assert!(client.local.is_positioned());
        assert_eq!(
            client.hud_health(),
            20.0,
            "the respawn tail restored health"
        );
        host.stop().unwrap();
    }
}
