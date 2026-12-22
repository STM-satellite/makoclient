use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound as ent_cb;
use mako_protocol::v774::entities::serverbound::{Interact, InteractKind};
use mako_protocol::v774::hud::clientbound::{DamageEvent, TakeItemEntity};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound::{self as play_cb, BlockUpdate, KeepAlive};
use mako_world_v774::{BlockState, menu_index_to_player_inventory_slot};

mod farm;

use super::chests::ChestStore;
use super::items::{ItemDrop, ItemEntities};
use super::maps::MapStore;
use super::mobs::{Attacker, MobOutput, Mobs, PlayerRef, World as MobWorld, weapon};
use super::registries::{self, item_blocks};
use super::save::{ItemPatch, PlayerDataV774, SaveTarget, SavedItemV774, SavedSlotV774};
use super::save::{SavedChunkV774, WorldTypeV774, write_player};
use super::session::{Output, Phase, ServerConfig, Session, SleepConditions};
use super::terrain::TerrainBlocks;
use super::vitals::fall_reset_states;
use super::weather::Weather;
use super::world::{FlatBlocks, ServerWorld};
use crate::error::ServerError;
use crate::overworld::GENERATOR_VERSION;
use crate::save::{GameMode, PlayerState, SaveError, now_ms};

const TICK: Duration = Duration::from_millis(50);
const KEEP_ALIVE_TICKS: u64 = 300;
const AUTOSAVE_TICKS: u64 = 900;
const TIME_SYNC_TICKS: u64 = 20;
// New worlds start at sunrise + 1000 ticks, like vanilla's first morning.
const START_TIME_OF_DAY: i64 = 1000;
const POSITION_QUANTUM: f64 = 4096.0;
pub(super) const MAX_QUANTIZED_DELTA: i64 = 32_767;

pub(super) fn angle_byte(degrees: f32) -> i8 {
    // Wrap first: a float-to-int cast saturates, so 200 degrees would stick at 127.
    (degrees.rem_euclid(360.0) * (256.0 / 360.0)) as u8 as i8
}

pub(super) fn quantized(position: [f64; 3]) -> [i64; 3] {
    position.map(|v| (v * POSITION_QUANTUM).floor() as i64)
}

fn info_payload(session: &Session) -> Option<Vec<u8>> {
    (ent_cb::PlayerInfoUpdate {
        actions: ent_cb::ACTION_ADD_PLAYER,
        entries: vec![ent_cb::PlayerInfoEntry {
            uuid: session.uuid(),
            name: Some(session.name().to_string()),
            properties: Vec::new(),
            chat_session: None,
            game_mode: None,
            listed: None,
            latency: None,
            display_name: None,
            list_order: None,
            show_hat: None,
        }],
    })
    .encode()
    .ok()
}

fn spawn_payload(session: &Session) -> Option<Vec<u8>> {
    (ent_cb::SpawnEntity {
        entity_id: session.entity_id(),
        uuid: session.uuid(),
        kind: registries::PLAYER_KIND,
        position: session.position(),
        velocity: LpVec3([0.0; 3]),
        pitch: angle_byte(session.pitch()),
        yaw: angle_byte(session.yaw()),
        head_yaw: angle_byte(session.yaw()),
        data: 0,
    })
    .encode()
    .ok()
}

enum Inbound {
    Open(u64, Sender<Vec<u8>>),
    Packet(u64, Vec<u8>),
    Close(u64),
    SetBlock(BlockPos, u32),
    GetBlock(i32, i32, i32, Sender<Option<BlockState>>),
    Shutdown,
}

pub struct LocalConnection {
    peer: u64,
    to_server: Sender<Inbound>,
    from_server: Receiver<Vec<u8>>,
}

impl LocalConnection {
    pub fn send(&self, payload: Vec<u8>) -> Result<(), ServerError> {
        self.to_server
            .send(Inbound::Packet(self.peer, payload))
            .map_err(|_| ServerError::Disconnected)
    }

    pub fn try_recv(&self) -> Result<Option<Vec<u8>>, ServerError> {
        match self.from_server.try_recv() {
            Ok(payload) => Ok(Some(payload)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(ServerError::Disconnected),
        }
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Vec<u8>, ServerError> {
        match self.from_server.recv_timeout(timeout) {
            Ok(payload) => Ok(payload),
            Err(RecvTimeoutError::Timeout) => Err(ServerError::Timeout),
            Err(RecvTimeoutError::Disconnected) => Err(ServerError::Disconnected),
        }
    }
}

impl Drop for LocalConnection {
    fn drop(&mut self) {
        let _ = self.to_server.send(Inbound::Close(self.peer));
    }
}

/// The averaged time one server tick took, in microseconds, of the last integrated server that ran
/// (the debug screen's `Integrated server @ x/50.0 ms`).
static TICK_MICROS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How long a tick of the integrated server takes, averaged over the last 50 or so, in ms.
pub fn tick_millis() -> f32 {
    TICK_MICROS.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0
}

pub struct LocalServer {
    inbox: Sender<Inbound>,
    next_peer: Arc<AtomicU64>,
    thread: Option<JoinHandle<Option<SaveError>>>,
}

impl LocalServer {
    pub fn spawn(config: ServerConfig, blocks: FlatBlocks) -> Result<Self, ServerError> {
        let world = ServerWorld::flat(config.dimension, blocks);
        Self::spawn_inner(config, world, None)
    }

    pub fn spawn_generated(
        config: ServerConfig,
        blocks: TerrainBlocks,
        seed: i64,
    ) -> Result<Self, ServerError> {
        let world = ServerWorld::generated(config.dimension, blocks, seed);
        Self::spawn_inner(config, world, None)
    }

    pub fn spawn_saved(
        mut config: ServerConfig,
        blocks: FlatBlocks,
        target: SaveTarget,
    ) -> Result<Self, ServerError> {
        config.game_mode = target.meta.game_mode;
        config.fall_reset_states = fall_reset_states(&target.blocks).into();
        config.item_blocks = item_blocks(&target.items, &target.blocks);
        config.items = target.items.clone();
        config.blocks = target.blocks.clone();
        let mut world = match target.meta.world_type {
            WorldTypeV774::Flat => ServerWorld::flat(config.dimension, blocks),
            WorldTypeV774::Generated if target.meta.generator >= GENERATOR_VERSION => {
                ServerWorld::generated_current(config.dimension, &target.blocks, target.meta.seed)
            }
            WorldTypeV774::Generated => ServerWorld::generated(
                config.dimension,
                TerrainBlocks::from_registry(&target.blocks),
                target.meta.seed,
            ),
        };
        for (cx, cz) in target.chunks.positions() {
            let Some(chunk) = target.chunks.get(cx, cz) else {
                continue;
            };
            if !world.apply_chunk(cx, cz, &chunk.sections) {
                return Err(ServerError::Save(SaveError::damaged(
                    "chunk file",
                    "a section is outside the world",
                )));
            }
        }
        Self::spawn_inner(config, world, Some(target))
    }

    fn spawn_inner(
        config: ServerConfig,
        mut world: ServerWorld,
        save: Option<SaveTarget>,
    ) -> Result<Self, ServerError> {
        if config.blocks.state_count() > 0 {
            world.set_light_opacity(super::world::light_opacity(&config.blocks));
        }
        let (inbox, rx) = crossbeam_channel::unbounded();
        let thread = std::thread::Builder::new()
            .name("mako-integrated-server-v774".into())
            .spawn(move || thread_main(rx, config, world, save))
            .map_err(ServerError::Spawn)?;
        Ok(Self {
            inbox,
            next_peer: Arc::new(AtomicU64::new(1)),
            thread: Some(thread),
        })
    }

    pub fn connect(&self) -> Result<LocalConnection, ServerError> {
        let peer = self.next_peer.fetch_add(1, Ordering::Relaxed);
        let (tx, from_server) = crossbeam_channel::unbounded();
        self.inbox
            .send(Inbound::Open(peer, tx))
            .map_err(|_| ServerError::Disconnected)?;
        Ok(LocalConnection {
            peer,
            to_server: self.inbox.clone(),
            from_server,
        })
    }

    pub fn set_block(&self, pos: BlockPos, state: u32) -> Result<(), ServerError> {
        self.inbox
            .send(Inbound::SetBlock(pos, state))
            .map_err(|_| ServerError::Disconnected)
    }

    pub fn block(&self, x: i32, y: i32, z: i32) -> Result<Option<BlockState>, ServerError> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.inbox
            .send(Inbound::GetBlock(x, y, z, tx))
            .map_err(|_| ServerError::Disconnected)?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| ServerError::Timeout)
    }

    pub fn shutdown(mut self) -> Result<(), ServerError> {
        self.inbox
            .send(Inbound::Shutdown)
            .map_err(|_| ServerError::Disconnected)?;
        if let Some(thread) = self.thread.take() {
            match thread.join() {
                Ok(Some(error)) => return Err(ServerError::Save(error)),
                Ok(None) => {}
                Err(_) => return Err(ServerError::Join),
            }
        }
        Ok(())
    }
}

impl Drop for LocalServer {
    fn drop(&mut self) {
        let _ = self.inbox.send(Inbound::Shutdown);
        if let Some(thread) = self.thread.take()
            && let Ok(Some(error)) = thread.join()
        {
            log::error!("the 1.21.11 world was not fully saved: {error}");
        }
    }
}

struct Peer {
    session: Session,
    tx: Sender<Vec<u8>>,
    announced: bool,
    last_pos: [f64; 3],
    last_yaw: i8,
    last_pitch: i8,
    last_attack: u64,
}

fn player_data(game_mode: GameMode, target: &SaveTarget, session: &Session) -> PlayerDataV774 {
    let mut data = PlayerDataV774::new();
    let vitals = session.vitals();
    data.dead = vitals.dead;
    if game_mode == GameMode::Survival {
        data.vitals = Some(vitals.to_saved());
        data.score = session.score();
        data.bed = session.bed_spawn();
    }
    let position = session.position();
    data.position = Some(PlayerState {
        x: position[0],
        y: position[1],
        z: position[2],
        yaw: session.yaw(),
        pitch: session.pitch(),
    });
    data.experience = session.experience_total();
    data.selected = i64::from(session.inventory().held_slot);
    data.recipes = session.unlocked_recipe_names();
    for (menu, slot) in session.inventory().player_slots.iter().enumerate() {
        if slot.is_empty() {
            continue;
        }
        let Some(player_slot) = menu_index_to_player_inventory_slot(menu) else {
            continue;
        };
        let Ok(item_index) = u16::try_from(slot.item_id) else {
            continue;
        };
        let Some(name) = target.items.name(item_index) else {
            continue;
        };
        data.inventory.push(SavedSlotV774 {
            slot: i64::from(player_slot),
            stack: SavedItemV774 {
                item: name.to_string(),
                count: i64::from(slot.count),
                patch: ItemPatch::default(),
            },
        });
    }
    data
}

struct State {
    config: ServerConfig,
    world: ServerWorld,
    peers: HashMap<u64, Peer>,
    save: Option<SaveTarget>,
    save_error: Option<SaveError>,
    tick: u64,
    world_age: i64,
    time_of_day: i64,
    items: ItemEntities,
    mobs: Mobs,
    physics: mako_physics_v774::BlockPhysicsTable,
    weather: Weather,
}

impl State {
    fn broadcast(&mut self, payloads: &[Vec<u8>]) {
        self.broadcast_except(0, payloads);
    }

    fn broadcast_except(&mut self, exclude: u64, payloads: &[Vec<u8>]) {
        for (id, peer) in &self.peers {
            if *id == exclude || peer.session.phase() != Phase::Play {
                continue;
            }
            for payload in payloads {
                let _ = peer.tx.send(payload.clone());
            }
        }
    }

    /// A player used a bed: the time, the weather and the monsters around it decide.
    fn use_bed(&mut self, id: u64, clicked: BlockPos, out: &mut Output) {
        let monsters_near = self.mobs.iter().any(|mob| {
            mob.kind.hostile()
                && (mob.position[0] - f64::from(clicked.x) - 0.5).abs() <= 8.0
                && (mob.position[1] - f64::from(clicked.y)).abs() <= 5.0
                && (mob.position[2] - f64::from(clicked.z) - 0.5).abs() <= 8.0
        });
        let conditions = SleepConditions {
            time_of_day: self.time_of_day,
            raining: self.weather.raining(),
            thundering: self.weather.thundering(),
            monsters_near,
        };
        if let Some(peer) = self.peers.get_mut(&id)
            && let Err(error) = peer
                .session
                .use_bed(&mut self.world, clicked, conditions, out)
        {
            log::warn!("cannot use a bed: {error}");
        }
    }

    fn announce_join(&mut self, id: u64) {
        let mut own: Vec<Vec<u8>> = Vec::new();
        for (other, peer) in &self.peers {
            if *other == id || peer.session.phase() != Phase::Play {
                continue;
            }
            own.extend(info_payload(&peer.session));
            own.extend(spawn_payload(&peer.session));
        }
        own.extend(self.items.announce());
        own.extend(self.mobs.announce());
        let mut about: Vec<Vec<u8>> = Vec::new();
        if let Some(joiner) = self.peers.get_mut(&id) {
            about.extend(info_payload(&joiner.session));
            about.extend(spawn_payload(&joiner.session));
            for payload in own {
                let _ = joiner.tx.send(payload);
            }
            joiner.announced = true;
            joiner.last_pos = joiner.session.position();
            joiner.last_yaw = angle_byte(joiner.session.yaw());
            joiner.last_pitch = angle_byte(joiner.session.pitch());
        }
        self.broadcast_except(id, &about);
    }

    fn tick_entities(&mut self) {
        let mut moves: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        for (id, peer) in &mut self.peers {
            if !peer.announced || peer.session.phase() != Phase::Play {
                continue;
            }
            let entity_id = peer.session.entity_id();
            let position = peer.session.position();
            let yaw = angle_byte(peer.session.yaw());
            let pitch = angle_byte(peer.session.pitch());
            let on_ground = peer.session.on_ground();
            let before = quantized(peer.last_pos);
            let after = quantized(position);
            let moved = before != after;
            let rotated = yaw != peer.last_yaw || pitch != peer.last_pitch;
            let overflow = moved
                && after
                    .iter()
                    .zip(before)
                    .any(|(a, b)| (a - b).abs() > MAX_QUANTIZED_DELTA);
            let mut payloads = Vec::new();
            if overflow {
                if let Ok(payload) = (ent_cb::TeleportEntity {
                    entity_id,
                    position,
                    motion: [0.0; 3],
                    yaw: peer.session.yaw(),
                    pitch: peer.session.pitch(),
                    relative: 0,
                    on_ground,
                })
                .encode()
                {
                    payloads.push(payload);
                }
            } else {
                let delta: Vec<i16> = after
                    .iter()
                    .zip(before)
                    .map(|(a, b)| (a - b) as i16)
                    .collect();
                let packet = match (moved, rotated) {
                    (true, true) => (ent_cb::MoveEntityPosRot {
                        entity_id,
                        dx: delta[0],
                        dy: delta[1],
                        dz: delta[2],
                        yaw,
                        pitch,
                        on_ground,
                    })
                    .encode()
                    .ok(),
                    (true, false) => (ent_cb::MoveEntityPos {
                        entity_id,
                        dx: delta[0],
                        dy: delta[1],
                        dz: delta[2],
                        on_ground,
                    })
                    .encode()
                    .ok(),
                    (false, true) => (ent_cb::MoveEntityRot {
                        entity_id,
                        yaw,
                        pitch,
                        on_ground,
                    })
                    .encode()
                    .ok(),
                    (false, false) => None,
                };
                payloads.extend(packet);
            }
            if yaw != peer.last_yaw
                && let Ok(payload) = (ent_cb::RotateHead {
                    entity_id,
                    head_yaw: yaw,
                })
                .encode()
            {
                payloads.push(payload);
            }
            peer.last_pos = position;
            peer.last_yaw = yaw;
            peer.last_pitch = pitch;
            if !payloads.is_empty() {
                moves.push((*id, payloads));
            }
        }
        for (mover, payloads) in moves {
            self.broadcast_except(mover, &payloads);
        }
    }

    fn spawn_drops(&mut self, drops: Vec<ItemDrop>) {
        let mut payloads = Vec::new();
        for drop in drops {
            payloads.extend(self.items.spawn(drop));
        }
        if !payloads.is_empty() {
            self.broadcast(&payloads);
        }
    }

    fn tick_items(&mut self) {
        let reach = f64::from(self.config.view_distance.max(2) + 1) * 16.0;
        let centres: Vec<[f64; 3]> = self
            .peers
            .values()
            .filter(|peer| peer.session.phase() == Phase::Play)
            .map(|peer| peer.session.position())
            .collect();
        let active = |position: [f64; 3]| {
            centres.iter().any(|centre| {
                (centre[0] - position[0]).abs() <= reach && (centre[2] - position[2]).abs() <= reach
            })
        };
        let payloads = self.items.tick(
            &mut self.world,
            &self.config.blocks,
            &self.config.items,
            &active,
        );
        if !payloads.is_empty() {
            self.broadcast(&payloads);
        }
        self.pick_up_items();
    }

    /// Players next to an item with no pickup delay take as much of it as
    /// fits; the rest stays on the ground.
    fn pick_up_items(&mut self) {
        let mut sends: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        let mut broadcasts: Vec<Vec<u8>> = Vec::new();
        for (id, peer) in &mut self.peers {
            if !peer.session.can_collect() {
                continue;
            }
            let mut own = Vec::new();
            for item_id in self.items.reachable(peer.session.position()) {
                let Some(stack) = self.items.get(item_id).map(|item| item.stack.clone()) else {
                    continue;
                };
                let mut out = Output::default();
                let Ok(taken) = peer.session.collect(&stack, &mut out) else {
                    continue;
                };
                if taken <= 0 {
                    continue;
                }
                own.extend(out.own);
                broadcasts.extend(
                    (TakeItemEntity {
                        item_entity_id: item_id,
                        collector_id: peer.session.entity_id(),
                        amount: taken,
                    })
                    .encode()
                    .ok(),
                );
                broadcasts.extend(self.items.take(item_id, taken));
            }
            if !own.is_empty() {
                sends.push((*id, own));
            }
        }
        for (id, payloads) in sends {
            if let Some(peer) = self.peers.get(&id) {
                for payload in payloads {
                    let _ = peer.tx.send(payload);
                }
            }
        }
        self.broadcast(&broadcasts);
    }

    /// The mobs' tick: spawning, movement, fights. Applies what comes out of it.
    fn tick_mobs(&mut self) {
        let mut orbs = Vec::new();
        for peer in self.peers.values_mut() {
            if let Some((position, points)) = peer.session.take_death_experience() {
                orbs.extend(self.mobs.spawn_orb(position, points));
            }
        }
        if !orbs.is_empty() {
            self.broadcast(&orbs);
        }
        let radius = self.config.view_distance;
        let players: Vec<PlayerRef> = self
            .peers
            .iter()
            .filter(|(_, peer)| peer.session.phase() == Phase::Play)
            .map(|(id, peer)| PlayerRef {
                peer: *id,
                entity_id: peer.session.entity_id(),
                position: peer.session.position(),
                targetable: peer.session.vulnerable(),
                held: peer.session.held_ids(),
                radius,
            })
            .collect();
        let mut out = MobOutput::default();
        let mut ctx = MobWorld {
            world: &mut self.world,
            blocks: &self.config.blocks,
            items: &self.config.items,
            physics: &self.physics,
        };
        self.mobs
            .tick(&mut ctx, &players, self.time_of_day, &mut out);
        self.apply_mob_output(out);
    }

    fn apply_mob_output(&mut self, out: MobOutput) {
        if !out.broadcast.is_empty() {
            self.broadcast(&out.broadcast);
        }
        self.spawn_drops(out.drops);
        for (cell, state) in out.blocks {
            self.set_block(
                BlockPos {
                    x: cell[0],
                    y: cell[1],
                    z: cell[2],
                },
                state,
            );
        }
        let blast_hits: Vec<(i32, [f64; 3], f64)> = out
            .hits
            .iter()
            .filter(|hit| hit.damage_type == super::mobs::DAMAGE_EXPLOSION)
            .map(|hit| (hit.entity_id, hit.from, hit.knockback))
            .collect();
        for blast in &out.blasts {
            self.send_blast(blast, &blast_hits);
        }
        for hit in out.hits {
            let target = self
                .peers
                .iter()
                .find(|(_, peer)| peer.session.entity_id() == hit.entity_id)
                .map(|(id, _)| *id);
            let Some(target) = target else { continue };
            let Some(peer) = self.peers.get_mut(&target) else {
                continue;
            };
            let position = peer.session.position();
            let dx = position[0] - hit.from[0];
            let dz = position[2] - hit.from[2];
            let length = (dx * dx + dz * dz).sqrt().max(1.0e-4);
            // A blast pushes through the Explosion packet, not a motion packet.
            let knockback = (hit.knockback > 0.0
                && hit.damage_type != super::mobs::DAMAGE_EXPLOSION)
                .then(|| {
                    super::mobs::hit_knockback(
                        [dx / length, dz / length],
                        hit.knockback,
                        peer.session.on_ground(),
                    )
                });
            let event = DamageEvent {
                entity_id: hit.entity_id,
                source_type_id: hit.damage_type,
                source_cause_id: hit.attacker,
                source_direct_id: hit.attacker,
                source_position: None,
            };
            let mut reply = Output::default();
            peer.session.set_killer(
                hit.attacker
                    .and_then(|id| self.mobs.get(id))
                    .map(|mob| mob.kind.name().trim_start_matches("minecraft:")),
            );
            let amount = if super::mobs::armour_applies(hit.damage_type) {
                let (points, toughness) = peer.session.armour();
                super::mobs::armour_reduction(hit.amount, points, toughness)
            } else {
                hit.amount
            };
            if peer
                .session
                .take_damage(amount, Some(event), knockback, &mut reply)
                .is_err()
            {
                continue;
            }
            if reply.woken && peer.session.wake(&mut self.world, &mut reply).is_err() {
                continue;
            }
            for payload in reply.own {
                let _ = peer.tx.send(payload);
            }
            self.broadcast(&reply.broadcast);
            self.spawn_drops(reply.drops);
        }
        for (target, points) in out.experience {
            let Some(peer) = self.peers.get_mut(&target) else {
                continue;
            };
            let mut reply = Output::default();
            if peer.session.add_experience(points, &mut reply).is_ok() {
                for payload in reply.own {
                    let _ = peer.tx.send(payload);
                }
                self.broadcast(&reply.broadcast);
            }
        }
    }

    /// Sends the Explosion packet to every player; one that was hit gets its knockback inside it
    /// (the real server: the direction from the blast to the eyes, scaled by the impact).
    fn send_blast(&mut self, blast: &super::mobs::Blast, hits: &[(i32, [f64; 3], f64)]) {
        use mako_protocol::v774::metadata::{Particle, ParticleData};
        use mako_protocol::v774::play::clientbound::{Explosion, ExplosionParticle};
        let particle = |id| Particle {
            id,
            data: ParticleData::None,
        };
        for peer in self.peers.values() {
            if peer.session.phase() != Phase::Play {
                continue;
            }
            let player_knockback = hits
                .iter()
                .find(|(entity, _, _)| *entity == peer.session.entity_id())
                .map(|(_, from, impact)| {
                    let position = peer.session.position();
                    let eye = [position[0], position[1] + 1.62, position[2]];
                    super::mobs::blast_knockback(eye, *from, *impact)
                });
            // The packet as recorded (traces/1.21.11-mobs-ai2/05_sounds_creeper): the explosion
            // particle, the generic explode sound and two block particle kinds.
            let packet = Explosion {
                center: blast.center,
                radius: blast.radius,
                block_count: blast.block_count,
                player_knockback,
                particle: particle(22),
                sound: mako_protocol::v774::hud::SoundHolder::Registry(
                    super::mob_sounds::GENERIC_EXPLODE,
                ),
                block_particles: vec![
                    ExplosionParticle {
                        particle: particle(57),
                        scaling: 0.5,
                        speed: 1.0,
                        weight: 1,
                    },
                    ExplosionParticle {
                        particle: particle(60),
                        scaling: 1.0,
                        speed: 1.0,
                        weight: 1,
                    },
                ],
            };
            if let Ok(payload) = packet.encode() {
                let _ = peer.tx.send(payload);
            }
        }
    }

    /// A player's attack on a mob. Returns true when the packet was about a mob.
    fn attack_mob(&mut self, id: u64, interact: &Interact) -> bool {
        if interact.kind != InteractKind::Attack || self.mobs.get(interact.target).is_none() {
            return false;
        }
        let tick = self.tick;
        let Some(peer) = self.peers.get_mut(&id) else {
            return true;
        };
        if peer.session.phase() != Phase::Play || peer.session.vitals().dead {
            return true;
        }
        let held = peer.session.held_item_name();
        let (base, speed) = weapon(held.as_deref());
        let attacker = Attacker {
            entity_id: peer.session.entity_id(),
            position: peer.session.position(),
            yaw: peer.session.yaw(),
            sprinting: peer.session.is_sprinting(),
            falling: peer.session.is_falling(),
            since_last_attack: tick.saturating_sub(peer.last_attack),
        };
        peer.last_attack = tick;
        let (_, out) =
            self.mobs
                .player_attack(interact.target, attacker, base, speed, &self.config.items);
        self.apply_mob_output(out);
        true
    }

    fn packet(&mut self, id: u64, payload: &[u8]) {
        if packet_id(payload).is_ok_and(|packet| packet == Interact::ID)
            && self
                .peers
                .get(&id)
                .is_some_and(|peer| peer.session.phase() == Phase::Play)
            && let Ok(interact) = Interact::decode(payload)
            && (self.attack_mob(id, &interact) || self.use_on_mob(id, &interact))
        {
            return;
        }
        let online = self
            .peers
            .values()
            .filter(|p| p.session.phase() == Phase::Play)
            .count();
        let Some(peer) = self.peers.get_mut(&id) else {
            return;
        };
        peer.session.set_online(online);
        let entering = peer.session.phase() != Phase::Play;
        let mut out = Output::default();
        match peer
            .session
            .handle(payload, &mut self.world, self.save.as_ref(), &mut out)
        {
            Ok(()) => {
                let entered = entering
                    && self
                        .peers
                        .get(&id)
                        .is_some_and(|p| p.session.phase() == Phase::Play);
                if let Some(clicked) = out.bed.take() {
                    self.use_bed(id, clicked, &mut out);
                }
                if let Some(difficulty) = out.difficulty.take() {
                    self.mobs.set_difficulty(difficulty);
                    if let Ok(payload) = (mako_protocol::v774::hud::clientbound::ChangeDifficulty {
                        difficulty: i32::from(difficulty.index()),
                        locked: false,
                    })
                    .encode()
                    {
                        self.broadcast(&[payload]);
                    }
                }
                if entered {
                    for event in self.weather.joining() {
                        if let Ok(payload) = event.encode() {
                            out.own.push(payload);
                        }
                    }
                }
                self.broadcast(&out.broadcast);
                self.spawn_drops(std::mem::take(&mut out.drops));
                if let Some(peer) = self.peers.get(&id) {
                    for payload in out.own {
                        if peer.tx.send(payload).is_err() {
                            self.peers.remove(&id);
                            return;
                        }
                    }
                }
                if entered {
                    self.announce_join(id);
                }
            }
            Err(_) => {
                self.peers.remove(&id);
            }
        }
    }

    fn set_block(&mut self, pos: BlockPos, state: u32) {
        if self.world.set_block(pos.x, pos.y, pos.z, state)
            && let Ok(payload) = (BlockUpdate {
                location: pos,
                block_state: state as i32,
            })
            .encode()
        {
            self.broadcast(&[payload]);
        }
    }

    fn record_save_result(&mut self, result: Result<(), SaveError>) {
        if let Err(error) = result
            && self.save_error.is_none()
        {
            self.save_error = Some(error);
        }
    }

    fn save_player(&self, session: &Session) -> Result<(), SaveError> {
        let Some(target) = &self.save else {
            return Ok(());
        };
        if session.phase() != Phase::Play {
            return Ok(());
        }
        let data = player_data(self.config.game_mode, target, session);
        write_player(target.dir(), session.uuid(), &data)
    }

    fn save_world(&mut self) -> Result<(), SaveError> {
        let Some(target) = &mut self.save else {
            return Ok(());
        };
        let mut dirty = false;
        for (cx, cz) in self.world.chunk_positions() {
            let Some(diff) = self.world.chunk_diff(cx, cz) else {
                continue;
            };
            if diff.is_empty() {
                dirty |= target.chunks.remove(cx, cz);
            } else {
                dirty |= target
                    .chunks
                    .insert(cx, cz, SavedChunkV774 { sections: diff });
            }
        }
        // Every part is written even when an earlier one fails, so one bad
        // file does not cost the players or the world metadata.
        let mut first_error = None;
        if dirty && let Err(error) = target.write_chunks() {
            first_error.get_or_insert(error);
        }
        if let Err(error) = target.write_item_entities(&self.items.to_saved(&self.config.items)) {
            first_error.get_or_insert(error);
        }
        if let Err(error) = target.write_mobs(&self.mobs.to_saved()) {
            first_error.get_or_insert(error);
        }
        let containers = self
            .config
            .chests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .to_saved(&self.config.items);
        if let Err(error) = target.write_containers(&containers) {
            first_error.get_or_insert(error);
        }
        let maps = self
            .config
            .maps
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Err(error) = maps.save(target.dir()) {
            log::error!("cannot save the map ids: {error}");
        }
        target.meta.time_of_day = self.time_of_day;
        target.meta.weather = self.weather.saved;
        target.meta.difficulty = self.mobs.difficulty().index();
        if let Err(error) = target.write_meta_now(now_ms()) {
            first_error.get_or_insert(error);
        }
        let game_mode = self.config.game_mode;
        for peer in self.peers.values() {
            if peer.session.phase() == Phase::Play {
                let data = player_data(game_mode, target, &peer.session);
                if let Err(error) = write_player(target.dir(), peer.session.uuid(), &data) {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    fn leave(&mut self, id: u64) {
        let Some(mut peer) = self.peers.remove(&id) else {
            return;
        };
        let mut out = Output::default();
        if peer.session.wake(&mut self.world, &mut out).is_ok() {
            self.broadcast(&out.broadcast);
        }
        if peer.announced {
            let mut payloads = Vec::new();
            if let Ok(payload) = (ent_cb::RemoveEntities {
                entity_ids: vec![peer.session.entity_id()],
            })
            .encode()
            {
                payloads.push(payload);
            }
            if let Ok(payload) = (ent_cb::PlayerInfoRemove {
                players: vec![peer.session.uuid()],
            })
            .encode()
            {
                payloads.push(payload);
            }
            self.broadcast(&payloads);
        }
        if self.save.is_some() {
            let result = self
                .save_player(&peer.session)
                .and_then(|()| self.save_world());
            self.record_save_result(result);
        }
    }

    fn tick(&mut self) {
        self.tick += 1;
        self.world_age += 1;
        self.time_of_day += 1;
        let events: Vec<Vec<u8>> = self
            .weather
            .tick()
            .iter()
            .filter_map(|event| event.encode().ok())
            .collect();
        self.broadcast(&events);
        for peer in self.peers.values_mut() {
            peer.session.set_time(self.world_age, self.time_of_day);
        }
        // Vanilla sends the time to every player once a second.
        if self.tick.is_multiple_of(TIME_SYNC_TICKS)
            && let Ok(payload) = (play_cb::UpdateTime {
                world_age: self.world_age,
                time_of_day: self.time_of_day,
                tick_day_time: true,
            })
            .encode()
        {
            let playing: Vec<u64> = self
                .peers
                .iter()
                .filter(|(_, peer)| peer.session.phase() == Phase::Play)
                .map(|(id, _)| *id)
                .collect();
            for id in playing {
                if let Some(peer) = self.peers.get(&id) {
                    let _ = peer.tx.send(payload.clone());
                }
            }
        }
        self.tick_entities();
        self.tick_items();
        self.tick_mobs();
        if self.tick.is_multiple_of(KEEP_ALIVE_TICKS)
            && let Ok(payload) = (KeepAlive {
                id: self.tick as i64,
            })
            .encode()
        {
            self.broadcast(&[payload]);
        }
        let mut sends: Vec<(u64, Vec<Vec<u8>>)> = Vec::new();
        let mut broadcasts = Vec::new();
        let mut drops = Vec::new();
        let raining = self.weather.raining();
        let mut slept = false;
        for (id, peer) in &mut self.peers {
            let mut out = Output::default();
            let done = peer.session.sleep_tick();
            slept |= done;
            let day =
                SleepConditions::day_again(self.time_of_day, self.weather.dark_enough_to_sleep());
            if (done
                || (day && peer.session.is_sleeping())
                || peer.session.bed_broken(&mut self.world))
                && peer.session.wake(&mut self.world, &mut out).is_err()
            {
                continue;
            }
            if peer.session.tick(&mut out).is_err()
                || peer
                    .session
                    .tick_freezing(&mut self.world, &mut out)
                    .is_err()
                || peer
                    .session
                    .environment_tick(&mut self.world, raining, &mut out)
                    .is_err()
            {
                continue;
            }
            if !out.own.is_empty() {
                sends.push((*id, out.own));
            }
            broadcasts.extend(out.broadcast);
            drops.extend(out.drops);
        }
        for (id, payloads) in sends {
            if let Some(peer) = self.peers.get(&id) {
                for payload in payloads {
                    let _ = peer.tx.send(payload);
                }
            }
        }
        self.broadcast(&broadcasts);
        self.spawn_drops(drops);
        if slept {
            self.time_of_day = SleepConditions {
                time_of_day: self.time_of_day,
                raining,
                thundering: false,
                monsters_near: false,
            }
            .morning();
            self.weather.clear();
            if let Ok(payload) = (play_cb::UpdateTime {
                world_age: self.world_age,
                time_of_day: self.time_of_day,
                tick_day_time: true,
            })
            .encode()
            {
                self.broadcast(&[payload]);
            }
        }
        if self.tick.is_multiple_of(AUTOSAVE_TICKS) && self.save.is_some() {
            let result = self.save_world();
            self.record_save_result(result);
        }
    }

    fn handle(&mut self, message: Inbound) -> bool {
        match message {
            Inbound::Open(id, tx) => {
                let mut session = Session::new(self.config.clone());
                session.set_entity_id(id as i32);
                session.set_difficulty(self.mobs.difficulty().index());
                session.set_time(self.world_age, self.time_of_day);
                self.peers.insert(
                    id,
                    Peer {
                        session,
                        tx,
                        announced: false,
                        last_pos: [0.0; 3],
                        last_yaw: 0,
                        last_pitch: 0,
                        last_attack: 0,
                    },
                );
            }
            Inbound::Packet(id, payload) => self.packet(id, &payload),
            Inbound::Close(id) => self.leave(id),
            Inbound::SetBlock(pos, state) => self.set_block(pos, state),
            Inbound::GetBlock(x, y, z, reply) => {
                let _ = reply.send(self.world.block(x, y, z));
            }
            Inbound::Shutdown => {
                // Nobody may stay in bed: the saved bed would count as taken for ever.
                for peer in self.peers.values_mut() {
                    let _ = peer.session.wake(&mut self.world, &mut Output::default());
                }
                if self.save.is_some() {
                    let result = self.save_world();
                    self.record_save_result(result);
                }
                return false;
            }
        }
        true
    }
}

fn thread_main(
    rx: Receiver<Inbound>,
    mut config: ServerConfig,
    world: ServerWorld,
    save: Option<SaveTarget>,
) -> Option<SaveError> {
    let items = save.as_ref().map_or_else(ItemEntities::new, |target| {
        ItemEntities::restore(&target.item_entities, &config.items)
    });
    if let Some(target) = &save {
        config.chests = Arc::new(Mutex::new(ChestStore::restore(
            &target.containers,
            &config.items,
        )));
        config.maps = Arc::new(Mutex::new(MapStore::load(target.dir())));
    }
    let physics = mako_physics_v774::BlockPhysicsTable::new(&config.blocks);
    let mut state = State {
        config,
        world,
        peers: HashMap::new(),
        items,
        mobs: Mobs::new(0x6d6f_6273),
        physics,
        save,
        save_error: None,
        tick: 0,
        world_age: 0,
        time_of_day: 0,
        weather: Weather::new(Default::default(), 0),
    };
    if let Some(target) = &state.save {
        state.mobs.restore(&target.mobs);
        state.mobs.set_difficulty(
            super::mobs::Difficulty::from_index(i32::from(target.meta.difficulty))
                .unwrap_or_default(),
        );
    }
    let (weather, seed) = state.save.as_ref().map_or((Default::default(), 0), |save| {
        (save.meta.weather, save.meta.seed as u64)
    });
    state.weather = Weather::new(weather, seed);
    state.time_of_day = state
        .save
        .as_ref()
        .map_or(START_TIME_OF_DAY, |save| save.meta.time_of_day);
    let mut next = Instant::now() + TICK;
    loop {
        let now = Instant::now();
        if now >= next {
            state.tick();
            let took = now.elapsed().as_micros().min(u128::from(u32::MAX)) as f32;
            let average = TICK_MICROS.load(std::sync::atomic::Ordering::Relaxed) as f32;
            TICK_MICROS.store(
                (average + (took - average) * 0.02) as u32,
                std::sync::atomic::Ordering::Relaxed,
            );
            next = if now.saturating_duration_since(next) > Duration::from_millis(250) {
                now + TICK
            } else {
                next + TICK
            };
            continue;
        }
        match rx.recv_timeout(next.saturating_duration_since(now)) {
            Ok(message) => {
                if !state.handle(message) {
                    return state.save_error;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return state.save_error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::session::bed_tests::sleeper;
    use super::*;

    /// A saved bed that stayed taken would turn everyone away for ever.
    #[test]
    fn a_sleeper_who_leaves_or_closes_the_world_frees_the_bed() {
        for message in [Inbound::Close(1), Inbound::Shutdown] {
            let (config, world, session, bed) = sleeper();
            let empty = config.blocks.default_state("minecraft:red_bed");
            let mut state = State {
                items: ItemEntities::new(),
                mobs: Mobs::new(1),
                physics: mako_physics_v774::BlockPhysicsTable::new(&config.blocks),
                config,
                world,
                peers: HashMap::new(),
                save: None,
                save_error: None,
                tick: 0,
                world_age: 0,
                time_of_day: 13_000,
                weather: Weather::new(Default::default(), 0),
            };
            let taken = state.world.block(bed.x, bed.y, bed.z);
            let (tx, _rx) = crossbeam_channel::unbounded();
            let peer = Peer {
                session,
                tx,
                announced: false,
                last_pos: [0.0; 3],
                last_yaw: 0,
                last_pitch: 0,
                last_attack: 0,
            };
            state.peers.insert(1, peer);
            state.handle(message);
            assert_ne!(taken, empty);
            assert_eq!(state.world.block(bed.x, bed.y, bed.z), empty);
        }
    }

    #[test]
    fn angles_wrap_into_one_byte() {
        assert_eq!(angle_byte(0.0), 0);
        assert_eq!(angle_byte(90.0), 64);
        assert_eq!(angle_byte(180.0), -128);
        assert_eq!(angle_byte(270.0), -64);
        assert_eq!(angle_byte(450.0), 64, "past a full turn");
        assert_eq!(angle_byte(-90.0), -64);
    }
}
