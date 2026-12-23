//! A headless 1.21.11 player that follows a route file, for the anticheat tests.
//!
//! It joins a server, keeps a world and the same `LocalPlayer` the windowed game uses,
//! and feeds one route frame into it every 50 ms, so the packets on the wire are the
//! ones the real client sends. The route format is the one of the 1.8.9 bot
//! (`bot::route`); `chat` lines starting with `/` are sent as commands.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use mako_assets::MinecraftDir;
use mako_physics_v774::{BlockPhysicsTable, Input, WorldCollider};
use mako_protocol::v774::PlayEvent;
use mako_protocol::v774::play::serverbound::{CLIENT_COMMAND_RESPAWN, ClientCommand};
use mako_world_v774::{BlockRegistry, Dimension, ItemRegistry, World};

use crate::bot::route::{Frame, Route};
use crate::net::Target;
use crate::v774_game::{NetMessage, VERSION_ID, spawn_network};
use crate::v774_join;
use crate::v774_player::{LocalPlayer, Outgoing, pick_targets};

const TICK: Duration = Duration::from_millis(50);
const SETTLE_TICKS: u32 = 60;
const MOUSE_DEGREES_PER_COUNT: f32 = 0.15;
const SENSITIVITY: f32 = 0.5;
const ENTITY_PLAYER: &str = "minecraft:player";
const TARGET_BODY_HEIGHT: f64 = 1.0;
const CONNECTION_LOST: &str = "the 1.21.11 connection was lost";

struct Data {
    registry: BlockRegistry,
    physics: BlockPhysicsTable,
}

fn load_data() -> Result<Data> {
    let dir = MinecraftDir::locate().context("cannot find the Minecraft folder")?;
    let report = dir.blocks_report_path(VERSION_ID).with_context(|| {
        format!("no blocks report for {VERSION_ID} (set MAKO_MINECRAFT_DIR to a folder with versions/{VERSION_ID}/reports)")
    })?;
    let registry = BlockRegistry::from_file(&report)
        .map_err(|error| anyhow!("cannot read the blocks report: {error}"))?;
    let _items = dir
        .items_report_path(VERSION_ID)
        .map(|path| ItemRegistry::from_file(&path))
        .transpose()
        .map_err(|error| anyhow!("cannot read the items report: {error}"))?;
    Ok(Data {
        physics: BlockPhysicsTable::new(&registry),
        registry,
    })
}

fn wrap_degrees(mut degrees: f32) -> f32 {
    while degrees > 180.0 {
        degrees -= 360.0;
    }
    while degrees < -180.0 {
        degrees += 360.0;
    }
    degrees
}

/// Whole mouse counts for a turn, like a real mouse at the default sensitivity.
fn mouse_step() -> f32 {
    let f = SENSITIVITY * 0.6 + 0.2;
    MOUSE_DEGREES_PER_COUNT * f * f * f * 8.0
}

fn counts(degrees: f32) -> f32 {
    (degrees / mouse_step()).round()
}

const RIDE_TRACE_TICKS: u32 = 12;

struct Bot {
    world: World,
    local: LocalPlayer,
    outgoing: Vec<Outgoing>,
    name: String,
    attack_down: bool,
    use_down: bool,
    ready_ticks: u32,
    chunks: usize,
    /// Ticks since the last Respawn while the column under the player is still missing.
    terrain_wait: Option<u32>,
    trace: bool,
    /// The player steers a mount of its own (logged once, so a route can expect it).
    steering: bool,
    ride_ticks: u32,
    /// The current dimension type's `ultrawarm` flag, given to the player on join.
    ultrawarm: bool,
}

impl Bot {
    fn new(name: String) -> Self {
        Self {
            world: World::new(Dimension::OVERWORLD),
            local: LocalPlayer::new(),
            outgoing: Vec::new(),
            name,
            attack_down: false,
            use_down: false,
            ready_ticks: 0,
            chunks: 0,
            terrain_wait: None,
            trace: false,
            steering: false,
            ride_ticks: 0,
            ultrawarm: false,
        }
    }

    fn log_vehicle(&self, id: i32, what: &str) {
        if !self.trace {
            return;
        }
        let Some(entity) = self.world.entities.get(id) else {
            return;
        };
        let name = self.world.registries.entity_type_name(entity.kind);
        if name.is_some_and(|name| {
            name.ends_with("_boat")
                || name.ends_with("_raft")
                || ["strider", "pig", "horse", "camel"]
                    .iter()
                    .any(|mount| name.ends_with(mount))
        }) {
            log::info!(
                "ride trace recv {what} {id} {name:?} pos {:?} on_ground {} yaw {}",
                entity.position,
                entity.on_ground,
                entity.yaw
            );
        }
    }

    fn nearest_other_player(&self) -> Option<[f64; 3]> {
        let me = self.local.position();
        self.world
            .entities
            .iter()
            .filter(|entity| {
                entity.id != self.local.entity_id()
                    && self.world.registries.entity_type_name(entity.kind) == Some(ENTITY_PLAYER)
            })
            .map(|entity| entity.position)
            .min_by(|a, b| {
                let da = (a[0] - me[0]).powi(2) + (a[2] - me[2]).powi(2);
                let db = (b[0] - me[0]).powi(2) + (b[2] - me[2]).powi(2);
                da.total_cmp(&db)
            })
    }

    fn steer(&mut self, frame: &Frame) {
        let (yaw, pitch) = (self.local.yaw(), self.local.pitch());
        let (mut want_yaw, mut want_pitch) = (None, None);
        if frame.aim {
            if let Some(at) = self.nearest_other_player() {
                let eye = self.local.eye();
                let dx = at[0] - eye.x;
                let dy = at[1] + TARGET_BODY_HEIGHT - eye.y;
                let dz = at[2] - eye.z;
                want_yaw = Some((-dx).atan2(dz).to_degrees() as f32);
                want_pitch = Some(-(dy.atan2(dx.hypot(dz)).to_degrees() as f32));
            }
        } else {
            want_yaw = frame.yaw;
            want_pitch = frame.pitch;
        }
        let mut yaw_delta = frame.turn;
        if let Some(target) = want_yaw {
            yaw_delta += wrap_degrees(target - yaw);
        }
        let pitch_delta = want_pitch.map_or(0.0, |target| target - pitch);
        if yaw_delta == 0.0 && pitch_delta == 0.0 {
            return;
        }
        let step = mouse_step();
        self.local
            .turn(counts(yaw_delta) * step, counts(pitch_delta) * step);
    }

    fn apply(&mut self, event: PlayEvent) {
        if let PlayEvent::EntityMotion(motion) = &event {
            self.world.entities.set_velocity(motion);
        }
        if let PlayEvent::Position(sync) = &event {
            log::info!(
                "position {} at {:?} motion {:?} relative {:#x}",
                sync.teleport_id,
                sync.position,
                sync.motion,
                sync.relative
            );
        }
        if self.local.apply_event(&event, &mut self.outgoing) {
            return;
        }
        match event {
            PlayEvent::Joined(login) => {
                log::info!("joined 1.21.11: entity {}", login.entity_id);
                self.local
                    .join(login.entity_id, login.spawn.game_mode, login.hardcore);
                self.local.set_ultrawarm(self.ultrawarm);
                self.local.begin_loading();
                self.terrain_wait = Some(0);
            }
            PlayEvent::Respawn(respawn) => {
                log::info!(
                    "respawn: dimension {} type {} game mode {} kept {:#04x} flat {}",
                    respawn.spawn.dimension,
                    respawn.spawn.dimension_type,
                    respawn.spawn.game_mode,
                    respawn.copy_metadata,
                    respawn.spawn.flat
                );
                self.terrain_wait = Some(0);
                let entity_id = self.local.entity_id();
                let hardcore = self.local.hardcore();
                self.local.respawn(
                    entity_id,
                    respawn.spawn.game_mode,
                    hardcore,
                    respawn.copy_metadata,
                );
                self.local.set_ultrawarm(self.ultrawarm);
                self.local.begin_loading();
            }
            PlayEvent::Chunk(chunk) => {
                if self.world.load_chunk(&chunk).is_ok() {
                    self.chunks += 1;
                }
            }
            PlayEvent::Unload(unload) => {
                self.world.unload(unload.x, unload.z);
            }
            PlayEvent::AcknowledgeBlockChange(sequence) => {
                self.local
                    .acknowledge_block_changes(&mut self.world, sequence);
            }
            PlayEvent::BlockUpdate(update)
                if self.local.hold_block_update(
                    [update.location.x, update.location.y, update.location.z],
                    update.block_state as mako_world_v774::BlockState,
                ) => {}
            PlayEvent::BlockUpdate(update) => {
                let _ = self.world.apply_block_update(&update);
            }
            PlayEvent::SectionBlocksUpdate(update) => {
                self.world.apply_section_blocks_update(&update);
            }
            PlayEvent::Chat { text, .. } => log::info!("chat: {text}"),
            PlayEvent::PlayerChat(chat) => log::info!("chat: {}", chat.plain_text()),
            PlayEvent::ContainerSetContent(content) => {
                self.world.inventory.apply_content(&content);
            }
            PlayEvent::ContainerSetSlot(slot) => {
                self.world.inventory.apply_slot(&slot);
            }
            PlayEvent::ContainerSetData(data) => {
                self.world.inventory.apply_data(&data);
            }
            PlayEvent::SetCursorItem(item) => self.world.inventory.apply_cursor(&item),
            PlayEvent::SetPlayerInventory(slot) => {
                self.world.inventory.apply_player_inventory(&slot);
            }
            PlayEvent::SpawnEntity(spawn) => self.world.entities.spawn(&spawn),
            PlayEvent::RemoveEntities(remove) => {
                self.local.entities_removed(&remove.entity_ids);
                self.world.entities.remove(&remove);
            }
            PlayEvent::MoveEntityPos(p) => {
                self.world.entities.move_rel(&p);
                self.log_vehicle(p.entity_id, "move");
            }
            PlayEvent::MoveEntityPosRot(p) => {
                self.world.entities.move_rel_rot(&p);
                self.log_vehicle(p.entity_id, "move");
            }
            PlayEvent::MoveEntityRot(p) => {
                self.world.entities.rotate(&p);
            }
            PlayEvent::RotateHead(p) => {
                self.world.entities.rotate_head(&p);
            }
            PlayEvent::SyncEntityPosition(p) => {
                self.world.entities.sync_position(&p);
                self.log_vehicle(p.entity_id, &format!("sync motion {:?}", p.motion));
            }
            PlayEvent::TeleportEntity(p) => {
                self.world.entities.teleport(&p);
                self.log_vehicle(p.entity_id, &format!("teleport motion {:?}", p.motion));
            }
            PlayEvent::Passengers(p) => {
                log::info!(
                    "passengers of {}: {:?} (we are {}, kind name {:?})",
                    p.entity_id,
                    p.passengers,
                    self.local.entity_id(),
                    self.world
                        .entities
                        .get(p.entity_id)
                        .map(|e| (e.kind, self.world.registries.entity_type_name(e.kind)))
                );
                self.local.passengers_changed(p.entity_id, &p.passengers);
                self.world.entities.set_passengers(&p);
                self.log_vehicle(p.entity_id, "passengers");
            }
            PlayEvent::VehicleMove(p) => self.local.vehicle_moved(&p, &mut self.outgoing),
            PlayEvent::Explosion(explosion) => {
                if explosion.player_knockback.is_some() {
                    log::info!("explosion knockback {:?}", explosion.player_knockback);
                }
                self.local.apply_explosion(explosion.player_knockback);
            }
            PlayEvent::Attributes(p) => {
                self.world.entities.update_attributes(&p);
            }
            PlayEvent::MobEffect(p) => {
                self.world.entities.update_effect(&p);
            }
            PlayEvent::RemoveMobEffect(p) => {
                self.world.entities.remove_effect(&p);
            }
            PlayEvent::SetEntityData(p) => {
                self.world.entities.apply_metadata(&p);
            }
            PlayEvent::SetEquipment(p) => {
                self.world.entities.apply_equipment(&p);
            }
            PlayEvent::PlayerInfoUpdate(p) => self.world.players.apply_update(&p),
            PlayEvent::PlayerInfoRemove(p) => {
                self.world.players.apply_remove(&p);
            }
            _ => {}
        }
    }

    fn input_of(frame: &Frame) -> Input {
        Input {
            forward: frame.input.forward,
            backward: frame.input.back,
            left: frame.input.left,
            right: frame.input.right,
            jump: frame.input.jump,
            shift: frame.input.sneak,
            sprint: frame.input.sprint,
            using_item: false,
        }
    }
}

fn receive(bot: &mut Bot, message: NetMessage) -> Result<()> {
    match message {
        NetMessage::Event(event) => bot.apply(*event),
        NetMessage::Dimension(dimension) => bot.world.reset(dimension),
        NetMessage::Ultrawarm(flag) => bot.ultrawarm = flag,
        NetMessage::SkyLight(flag) => bot.world.set_has_sky_light(flag),
        NetMessage::DimensionType(_) | NetMessage::ChatTypes(_) => {}
        NetMessage::Registries(lookups) => {
            bot.world.registries = *lookups;
            // Only the local player's mount lookup gets the names: the rest of the bot keeps
            // treating unnamed entities as before (Grim runs stay as they were).
            bot.local
                .set_entity_names(crate::v774_game::report_entity_types());
        }
        NetMessage::Closed(reason) => bail!("the 1.21.11 connection ended: {reason}"),
    }
    Ok(())
}

fn drain(rx: &Receiver<NetMessage>, bot: &mut Bot) -> Result<()> {
    loop {
        match rx.try_recv() {
            Ok(message) => receive(bot, message)?,
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => bail!(CONNECTION_LOST),
        }
    }
}

/// Waits for one message and applies it, or returns once `wait` is over.
fn receive_within(rx: &Receiver<NetMessage>, bot: &mut Bot, wait: Duration) -> Result<()> {
    match rx.recv_timeout(wait) {
        Ok(message) => receive(bot, message),
        Err(RecvTimeoutError::Timeout) => Ok(()),
        Err(RecvTimeoutError::Disconnected) => bail!(CONNECTION_LOST),
    }
}

pub fn run(target: &Target, route: Option<&Route>, seconds: u64, label: &str) -> Result<()> {
    let data = load_data()?;
    let (options, signing) = v774_join::connect_options(target);
    log::info!("connecting to {}:{}", target.host, target.port);
    let play = v774_join::connect(target, &options)?;
    let sender = play.sender();
    let (tx, rx) = mpsc::channel();
    spawn_network(play, options, signing, tx)?;

    let mut bot = Bot::new(target.name.clone());
    let trace = std::env::var_os("MAKO_BOT_TICKS").is_some();
    bot.trace = trace;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut next_tick = Instant::now();
    let mut route_tick = 0u64;
    let mut result = Ok(());
    let mut dead_ticks = 0u32;
    while Instant::now() < deadline {
        if let Err(error) = drain(&rx, &mut bot) {
            result = Err(error);
            break;
        }
        // Answers to the server (teleport echoes) go out at once, like in the windowed game,
        // which flushes its packets every frame.
        if let Err(error) = flush(&mut bot, &sender) {
            result = Err(error);
            break;
        }
        let now = Instant::now();
        if now < next_tick {
            if let Err(error) = receive_within(&rx, &mut bot, next_tick - now) {
                result = Err(error);
                break;
            }
            continue;
        }
        next_tick += TICK;
        if next_tick + TICK * 5 < Instant::now() {
            next_tick = Instant::now() + TICK;
        }
        let at = bot.local.position();
        let loaded = bot
            .world
            .column((at[0].floor() as i32) >> 4, (at[2].floor() as i32) >> 4)
            .is_some();
        // Like the windowed game, tick as soon as the server has placed the player, loaded
        // chunks or not: ticks without chunks still send Client Tick End.
        let _ = loaded;
        if !bot.local.is_positioned() {
            bot.ready_ticks = 0;
            continue;
        }
        if let Some(waited) = bot.terrain_wait {
            if loaded {
                log::info!("terrain loaded {waited} ticks after the respawn");
                bot.terrain_wait = None;
                bot.local.finish_loading(&mut bot.outgoing);
            } else {
                bot.terrain_wait = Some(waited.saturating_add(1));
            }
        }
        if bot.ready_ticks < SETTLE_TICKS {
            bot.ready_ticks += 1;
        }
        let waiting = bot.ready_ticks < SETTLE_TICKS;
        let frame = match route {
            Some(route) if !waiting => match route.frame(route_tick) {
                Some(frame) => Some(frame),
                None => break,
            },
            _ => None,
        };
        let default = Frame::default();
        let used = frame.unwrap_or(&default);
        if frame.is_some() {
            route_tick += 1;
        }
        if let Some(chat) = &used.chat {
            let sent = match chat.strip_prefix('/') {
                Some(command) => sender.send_command(command),
                None => sender.send_chat(chat),
            };
            if let Err(error) = sent {
                result = Err(error).context("cannot send chat");
                break;
            }
        }
        if bot.local.vitals().health <= 0.0 {
            dead_ticks += 1;
            if dead_ticks == 20 {
                bot.outgoing.push(Outgoing::Command(ClientCommand {
                    action: CLIENT_COMMAND_RESPAWN,
                }));
            }
        } else {
            dead_ticks = 0;
        }
        let number = route_tick.saturating_sub(1);
        if let Err(error) = run_tick(&mut bot, &data, used, &sender, trace, number) {
            result = Err(error);
            break;
        }
    }
    log::info!(
        "route actions: ticks {route_tick} of {}, chunks {}, bot {label}",
        route.map_or(0, Route::len),
        bot.chunks
    );
    result
}

fn flush(bot: &mut Bot, sender: &mako_protocol::v774::PlaySender) -> Result<()> {
    for packet in bot.outgoing.drain(..) {
        packet
            .send(sender)
            .map_err(|error| anyhow!("cannot send a packet: {error}"))?;
    }
    Ok(())
}

fn run_tick(
    bot: &mut Bot,
    data: &Data,
    frame: &Frame,
    sender: &mako_protocol::v774::PlaySender,
    trace: bool,
    number: u64,
) -> Result<()> {
    if let Some(slot) = frame.slot {
        bot.local.select_slot(i16::from(slot));
    }
    bot.steer(frame);
    let collider = WorldCollider::new(&bot.world, &data.registry).with_table(&data.physics);
    let targets = || pick_targets(&bot.world, bot.local.scale_attribute_id());
    // A click is a press and a release before the tick; a hold keeps the key down.
    if frame.left_held || frame.left_click {
        if !bot.attack_down {
            bot.local
                .press_attack(&collider, targets(), &mut bot.outgoing);
            bot.attack_down = true;
        }
        if !frame.left_held {
            bot.local.release_attack(&mut bot.outgoing);
            bot.attack_down = false;
        }
    } else if bot.attack_down {
        bot.local.release_attack(&mut bot.outgoing);
        bot.attack_down = false;
    }
    if frame.right_held || frame.right_click {
        if !bot.use_down {
            bot.local.press_use(&collider, &mut bot.outgoing);
            bot.use_down = true;
        }
        if !frame.right_held {
            bot.local.release_use();
            bot.use_down = false;
        }
    } else if bot.use_down {
        bot.local.release_use();
        bot.use_down = false;
    }
    let input = Bot::input_of(frame);
    bot.local.gather_pushers(&bot.world, &bot.name);
    let collider = WorldCollider::new(&bot.world, &data.registry).with_table(&data.physics);
    let ride_before = if trace && bot.ride_ticks < RIDE_TRACE_TICKS {
        bot.local.ride_report()
    } else {
        None
    };
    bot.local
        .advance(TICK.as_secs_f32(), input, &collider, &mut bot.outgoing);
    if let Some(before) = ride_before {
        log::info!(
            "ride trace {number} before: {before} after: {}",
            bot.local.ride_report().unwrap_or_default()
        );
        bot.ride_ticks += 1;
    }
    bot.local.commit_predicted_placements(&mut bot.world);
    let steered = bot.local.controlled_vehicle();
    if let Some((id, position, yaw)) = steered {
        bot.world.entities.place(id, position, yaw);
    }
    if steered.is_none() && bot.local.vehicle_id().is_some() && number.is_multiple_of(100) {
        log::info!(
            "riding without steering: {}",
            bot.local.mount_report(&bot.world).unwrap_or_default()
        );
    }
    if steered.is_some() != bot.steering {
        bot.steering = steered.is_some();
        bot.ride_ticks = 0;
        log::info!("steering mount {}", if bot.steering { "on" } else { "off" });
    }
    for packet in bot.outgoing.drain(..) {
        if let Outgoing::PlayerCommand(command) = &packet
            && command.action == mako_physics_v774::mount::COMMAND_START_RIDING_JUMP
        {
            log::info!("mount jump sent {}", command.jump_boost);
        }
        packet
            .send(sender)
            .map_err(|error| anyhow!("cannot send a packet: {error}"))?;
    }
    if trace {
        let p = bot.local.position();
        log::info!(
            "tick trace {number} pos {:.6} {:.6} {:.6} yaw {:.3} pitch {:.3} sprint {} sneak {} vel {:?} loading {}",
            p[0],
            p[1],
            p[2],
            bot.local.yaw(),
            bot.local.pitch(),
            bot.local.sprinting(),
            bot.local.crouching(),
            bot.local.velocity(),
            bot.local.is_loading()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_ends_at_a_message_at_the_timeout_and_on_a_lost_connection() {
        let (tx, rx) = mpsc::channel();
        let mut bot = Bot::new("Bot".into());
        tx.send(NetMessage::Ultrawarm(true)).unwrap();
        let start = Instant::now();
        receive_within(&rx, &mut bot, Duration::from_secs(30)).unwrap();
        assert!(bot.ultrawarm);
        assert!(start.elapsed() < Duration::from_secs(10));

        let start = Instant::now();
        receive_within(&rx, &mut bot, Duration::from_millis(20)).unwrap();
        assert!(start.elapsed() >= Duration::from_millis(20));

        drop(tx);
        assert!(receive_within(&rx, &mut bot, Duration::from_secs(30)).is_err());
    }
}
