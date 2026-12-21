use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crate::chat::{self, Translations};
pub use crate::net_types::{Target, UiEvent, parse_uuid};
use crate::particles::ParticleEvent;
use anyhow::{Context, Result, anyhow};
use mako_auth::{Auth, Endpoints};
pub use mako_client_survival::EntityEvent;
use mako_inventory::merchant::Trade;
use mako_physics::{
    Abilities, Attribute, DigStatus, EntityAction, MAX_HEALTH_KEY, MOVEMENT_SPEED_KEY, Modifier,
    MovePacket, TickOutput,
};
use mako_protocol::Error;
use mako_protocol::chunk::has_sky_light;
use mako_protocol::client::{
    ClientConfig, ClientSettingsConfig, Connection, ServerEvent, connect_offline_with,
    connect_online_with,
};
use mako_protocol::codec::Position;
use mako_protocol::nbt::Nbt;
use mako_protocol::play::clientbound::PlayerPositionAndLook as ServerTeleport;
use mako_protocol::play::clientbound::{
    ABILITY_ALLOW_FLYING, ABILITY_CREATIVE_MODE, ABILITY_FLYING, ABILITY_INVULNERABLE,
    EntityProperty,
};
use mako_protocol::play::misc::{Map, WorldBorder};
use mako_protocol::play::players::{
    ANIMATION_CRITICAL_EFFECT, ANIMATION_LEAVE_BED, ANIMATION_MAGIC_CRITICAL_EFFECT,
    ANIMATION_SWING_ARM, ANIMATION_TAKE_DAMAGE, STATUS_HURT, STATUS_ITEM_USE_FINISHED,
};
use mako_protocol::play::serverbound::{
    Animation, Chat, ClientStatus, ConfirmTransaction, DigStatus as DigStatusPacket,
    EntityAction as EntityActionPacket, EntityActionKind, HeldItemChange, Player,
    PlayerAbilities as PlayerAbilitiesPacket, PlayerBlockPlacement, PlayerDigging, PlayerLook,
    PlayerPosition, PlayerPositionAndLook, STEER_JUMP, STEER_UNMOUNT, SteerVehicle, TabComplete,
    UseAction, UseEntity,
};
use mako_protocol::play::{ClientPacket, Pose};
use mako_protocol::tile_data;
use mako_world::inventory::HOTBAR_SIZE;
use mako_world::{
    BlockState, Column, ColumnPos, Effect, Inventory, SECTIONS_PER_COLUMN, SectionPos, World,
};
use mako_world::{
    Border, EntityKind, ItemStack, MapIcon, MapPatch, MetaValue, SLOT_HELD, TileData, TileKind,
    Worn,
};

use crate::survival::Pickup;

const MAX_PICKUP_FLIGHTS: usize = 64;

const MAX_EVENTS_PER_POLL: usize = 4096;
const MAX_CHAT_CHARS: usize = mako_protocol::play::serverbound::MAX_CHAT_CHARS;
const MAX_PARTICLE_EVENTS: usize = 4096;
const STATUS_FIREWORK_BURST: i8 = 17;
const HARDCORE_FLAG: u8 = 8;
const FLAG_SPRINTING: u8 = 0x08;

pub fn protocol_view_distance(chunks: u8) -> i8 {
    chunks.min(crate::game_options::MAX_VANILLA_RENDER_DISTANCE) as i8
}

fn recording_file(host: &str, port: u16) -> Option<std::path::PathBuf> {
    let dir = crate::menu::config_dir()?.join("recordings");
    let server: String = format!("{host}-{port}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let stamp = crate::screenshot::file_stem(std::time::SystemTime::now());
    let mut path = dir.join(format!("{server}-{stamp}.makorec"));
    for n in 1..100 {
        if !path.exists() {
            break;
        }
        path = dir.join(format!("{server}-{stamp}_{n}.makorec"));
    }
    Some(path)
}

fn open(target: &Target) -> Result<Connection> {
    let mut config = ClientConfig::default();
    if target.record_packets {
        config.record_to = recording_file(&target.host, target.port);
    }
    if let Some(chunks) = target.view_distance {
        config.view_distance = protocol_view_distance(chunks);
    }
    let endpoint =
        mako_protocol::resolve::resolve(&target.host, target.explicit_port.then_some(target.port));
    let Some(session) = &target.session else {
        return Ok(connect_offline_with(
            &endpoint.host,
            endpoint.port,
            &target.name,
            config,
        )?);
    };
    let auth = Auth::new(Endpoints::default())?;
    let join = |server_hash: &str| {
        auth.join_server(session, server_hash)
            .map_err(|error| error.to_string())
    };
    Ok(connect_online_with(
        &endpoint.host,
        endpoint.port,
        &session.name,
        &join,
        config,
    )?)
}

#[derive(Debug, Default, Clone, Copy)]
pub struct NetStats {
    pub chunks_loaded: usize,
    pub chunks_unloaded: usize,
    pub block_changes: usize,
    pub teleports: usize,
    pub knockbacks: usize,
    pub explosions: usize,
}

const STATUS_DEATH: i8 = 3;
const STATUS_WOLF_SHAKE: i8 = 8;
const STATUS_SHEEP_GRAZE: i8 = 10;
const STATUS_GOLEM_SLAM: i8 = 4;
const STATUS_RABBIT_HOP: i8 = 1;
const STATUS_GOLEM_ROSE: i8 = 11;
const STATUS_ZOMBIE_CURE: i8 = 16;
const STATUS_REDUCED_DEBUG_ON: i8 = 22;
const STATUS_REDUCED_DEBUG_OFF: i8 = 23;
const EFFECT_BLOCK_BREAK: i32 = 2001;

#[derive(Debug, Clone, Copy)]
pub struct Teleport {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f32,
    pub pitch: f32,
    pub flags: u8,
}

#[derive(Debug, Clone, Copy)]
pub enum PlayerUpdate {
    Teleport(Teleport),
    SetMotion([f64; 3]),
    AddMotion([f64; 3]),
    Abilities(Abilities),
    SprintFlag(bool),
    ServerTeleport { pos: [i32; 3], yaw: i8, pitch: i8 },
    ServerMove([i8; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    Transaction {
        window_id: i8,
        action: i16,
        accepted: bool,
    },
    Velocity,
    Teleport,
    SprintFlag(bool),
    SpeedAttribute,
}

#[derive(Debug, Clone)]
pub enum WindowUpdate {
    Joined,
    SetSlot {
        window_id: i8,
        slot: i16,
        item: Option<ItemStack>,
    },
    Items {
        window_id: u8,
        items: Vec<Option<ItemStack>>,
    },
    Open {
        id: u8,
        kind: String,
        title: String,
        slots: u8,
    },
    Close,
    Property {
        window_id: u8,
        property: i16,
        value: i16,
    },
    Confirm {
        window_id: i8,
        action: i16,
        accepted: bool,
    },
    Trades {
        window_id: i32,
        trades: Vec<Trade>,
    },
}

#[derive(Debug, Default)]
pub struct Changes {
    pub statistics: Vec<Vec<(String, i32)>>,
    pub windows: Vec<WindowUpdate>,
    pub dirty: Vec<SectionPos>,
    dirty_columns: Vec<ColumnPos>,
    pub player: Vec<PlayerUpdate>,
    pub food: Option<i32>,
    pub health: Option<f32>,
    pub chat: Vec<(String, i8)>,
    pub tab_complete: Option<Vec<String>>,
    pub experience: Option<(f32, i32)>,
    pub gamemode: Option<u8>,
    pub vehicle: Option<i32>,
    pub movement_speed: Option<(f64, Vec<Modifier>)>,
    pub max_health: Option<f32>,
    pub hardcore: Option<bool>,
    pub score: Option<i32>,
    pub saturation: Option<f32>,
    pub air: Option<i16>,
    pub absorption: Option<f32>,
    pub difficulty: Option<u8>,
    pub reduced_debug: Option<bool>,
    pub time_of_day: Option<i64>,
    pub spawn: Option<[i32; 3]>,
    pub dimension: Option<i32>,
    pub flat: Option<bool>,
    pub respawned: bool,
    pub finished_use: bool,
    pub own_potion: Option<i32>,
    pub own_potion_ambient: Option<bool>,
    pub own_flags: Option<u8>,
    pub entity_events: Vec<(i32, EntityEvent)>,
    /// Ids spawned in this batch, each with the number of `entity_events`
    /// queued before the spawn. Those earlier events belong to the entity
    /// the spawn replaced.
    pub respawns: Vec<(i32, usize)>,
    pub sounds: Vec<NetSound>,
    pub pickups: Vec<(i32, Pickup)>,
    pub ui: Vec<UiEvent>,
    pub plugin: Vec<(String, Vec<u8>)>,
    pub effects: Vec<(u8, i8, i32)>,
    pub resource_packs: Vec<mako_protocol::play::clientbound::ResourcePackSend>,
    pub weather: Vec<(u8, f32)>,
    pub credits: bool,
    pub lightning: Vec<[f32; 3]>,
    pub particles: Vec<ParticleEvent>,
    pub sign_editor: Option<[i32; 3]>,
    pub book_open: bool,
    pub camera: Option<i32>,
    pub bed: Option<Option<[i32; 3]>>,
    pub disconnected: Option<String>,
    pub arrivals: Vec<Arrival>,
    trace_arrivals: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NetSound {
    Named {
        name: String,
        at: [f64; 3],
        volume: f32,
        pitch: f32,
    },
    BlockBroken {
        at: [i32; 3],
        block: u16,
    },
    OwnHurt,
    Effect {
        id: i32,
        at: [i32; 3],
        data: i32,
        global: bool,
    },
    HitDing,
    GuardianCurse,
    ZombieRemedy {
        at: [f64; 3],
    },
}

/// Spawns `entity` under `id` and notes where in the batch's events the
/// spawn happened, so events of the entity it replaced (a death status before
/// Destroy and Spawn Player) do not reach the respawned entity's animation.
pub(crate) fn spawn_entity(
    world: &mut World,
    changes: &mut Changes,
    id: i32,
    entity: mako_world::Entity,
) {
    if !world.entities.spawn(id, entity) {
        log::warn!("entity limit reached, ignoring entity {id}");
        return;
    }
    changes.respawns.push((id, changes.entity_events.len()));
}

impl Changes {
    fn note(&mut self, arrival: Arrival) {
        if self.trace_arrivals {
            self.arrivals.push(arrival);
        }
    }

    /// Whether the `index`-th entity event was for an entity that a later
    /// spawn in the same batch replaced.
    pub fn event_replaced(&self, index: usize, id: i32) -> bool {
        self.respawns
            .iter()
            .any(|&(spawned, before)| spawned == id && index < before)
    }
}

pub struct NetSession {
    connection: Connection,
    uuid: Option<u128>,
    joined: bool,
    entity_id: i32,
    dimension: i32,
    stats: NetStats,
    packets: crate::perfrec::PacketCounter,
    channels: crate::plugin_channels::PluginChannels,
    pose: Pose,
    recording: Option<std::path::PathBuf>,
    record_failed: bool,
    server: (String, u16),
    trace_arrivals: bool,
}

impl NetSession {
    pub fn connect(target: &Target) -> Result<Self> {
        let connection =
            open(target).with_context(|| format!("cannot join {}:{}", target.host, target.port))?;
        if let Some(settings) = &target.client_settings {
            connection.set_client_settings(settings.clone())?;
        }
        log::info!(
            "logged in to {}:{} as {}",
            target.host,
            target.port,
            target.name
        );
        let recording = connection
            .recording_path()
            .map(std::path::Path::to_path_buf);
        let record_failed = target.record_packets && recording.is_none();
        if record_failed {
            log::warn!("packet recording could not start");
        }
        Ok(Self {
            uuid: parse_uuid(connection.uuid()),
            connection,
            joined: false,
            entity_id: 0,
            dimension: 0,
            stats: NetStats::default(),
            packets: Default::default(),
            channels: Default::default(),
            pose: Pose::default(),
            recording,
            record_failed,
            server: (target.host.clone(), target.port),
            trace_arrivals: false,
        })
    }

    pub fn set_arrival_trace(&mut self, on: bool) {
        self.trace_arrivals = on;
    }

    pub fn set_recording(&mut self, on: bool) -> Option<String> {
        if !on {
            self.recording = None;
            return self
                .connection
                .stop_recording()
                .map(|path| format!("Packet recording saved to {}", path.display()));
        }
        if self.recording.is_some() {
            return None;
        }
        let started = recording_file(&self.server.0, self.server.1)
            .and_then(|path| self.connection.start_recording(&path).ok().map(|()| path));
        match started {
            Some(path) => {
                let note = format!(
                    "Recording packets to {}. Switch lobby or rejoin so the file has the whole area.",
                    path.display()
                );
                self.recording = Some(path);
                Some(note)
            }
            None => {
                log::warn!("packet recording could not start");
                Some("Packet recording could not start".into())
            }
        }
    }

    pub fn recording_start_note(&self) -> Option<String> {
        match &self.recording {
            Some(path) => Some(format!("Recording packets to {}", path.display())),
            None if self.record_failed => Some("Packet recording could not start".into()),
            None => None,
        }
    }

    pub fn recording_stop_note(&self) -> Option<String> {
        self.recording
            .as_ref()
            .map(|path| format!("Packet recording saved to {}", path.display()))
    }

    pub fn set_client_settings(&mut self, settings: ClientSettingsConfig) -> Result<()> {
        Ok(self.connection.set_client_settings(settings)?)
    }

    pub fn packets_mut(&mut self) -> &mut crate::perfrec::PacketCounter {
        &mut self.packets
    }

    pub fn stats(&self) -> NetStats {
        self.stats
    }

    pub fn own_entity_id(&self) -> Option<i32> {
        self.joined.then_some(self.entity_id)
    }

    pub fn uuid(&self) -> Option<u128> {
        self.uuid
    }

    pub fn entity_id(&self) -> i32 {
        self.entity_id
    }

    pub fn set_pose(&mut self, player: &mako_physics::Player) {
        self.pose = Pose {
            x: player.x,
            y: player.bb.min_y,
            z: player.z,
            yaw: player.yaw,
            pitch: player.pitch,
        };
    }

    pub fn poll(&mut self, world: &mut World) -> Result<Changes> {
        let mut changes = Changes {
            trace_arrivals: self.trace_arrivals,
            ..Changes::default()
        };
        for _ in 0..MAX_EVENTS_PER_POLL {
            let event = match self.connection.try_recv() {
                Ok(event) => event,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if changes.plugin.is_empty() {
                        return Err(anyhow!("connection closed"));
                    }
                    changes.disconnected = Some("connection closed".into());
                    break;
                }
            };
            self.packets.count(&event);
            self.handle(event, world, &mut changes)?;
            if changes.disconnected.is_some() {
                break;
            }
        }
        changes.dirty.sort_unstable_by_key(|p| (p.x, p.z, p.y));
        changes.dirty.dedup();
        expand_columns(&mut changes);
        Ok(changes)
    }

    fn handle(
        &mut self,
        event: ServerEvent,
        world: &mut World,
        changes: &mut Changes,
    ) -> Result<()> {
        match event {
            ServerEvent::Statistics(entries) => changes.statistics.push(entries),
            ServerEvent::Joined {
                entity_id,
                gamemode,
                dimension,
                difficulty,
                reduced_debug,
                level_type,
                ..
            } => {
                changes.difficulty = Some(difficulty);
                changes.reduced_debug = Some(reduced_debug);
                self.joined = true;
                self.entity_id = entity_id;
                self.dimension = i32::from(dimension);
                world.set_has_sky_light(has_sky_light(self.dimension));
                changes.dimension = Some(self.dimension);
                changes.flat = Some(is_flat(&level_type));
                world.inventory = Inventory::default();
                changes.windows.push(WindowUpdate::Joined);
                world.effects.clear();
                changes.gamemode = Some(gamemode);
                changes.hardcore = Some(gamemode & HARDCORE_FLAG != 0);
                log::info!(
                    "joined: entity {entity_id}, gamemode {gamemode}, dimension {dimension}"
                );
            }
            ServerEvent::PositionAndLook {
                x,
                y,
                z,
                yaw,
                pitch,
                flags,
            } => {
                let Pose {
                    x,
                    y,
                    z,
                    yaw,
                    pitch,
                } = self.pose.apply(&ServerTeleport {
                    x,
                    y,
                    z,
                    yaw,
                    pitch,
                    flags,
                });
                self.pose = Pose {
                    x,
                    y,
                    z,
                    yaw,
                    pitch,
                };
                self.send_packet(
                    ClientPacket::PositionAndLook(PlayerPositionAndLook {
                        x,
                        y,
                        z,
                        yaw,
                        pitch,
                        on_ground: false,
                    }),
                    "cannot confirm teleport",
                )?;
                changes.player.push(PlayerUpdate::Teleport(Teleport {
                    x,
                    y,
                    z,
                    yaw,
                    pitch,
                    flags,
                }));
                changes.note(Arrival::Teleport);
                self.stats.teleports += 1;
            }
            ServerEvent::Health {
                food,
                health,
                saturation,
            } => {
                changes.food = Some(food);
                changes.health = Some(health);
                changes.saturation = Some(saturation);
            }
            ServerEvent::GameState { reason: 0, .. } => changes
                .chat
                .push(("{\"translate\":\"tile.bed.notValid\"}".into(), 0)),
            ServerEvent::GameState { reason: 10, .. } => {
                changes.sounds.push(NetSound::GuardianCurse)
            }
            ServerEvent::GameState { reason: 4, .. } => changes.credits = true,
            ServerEvent::GameState { reason: 6, .. } => changes.sounds.push(NetSound::HitDing),
            ServerEvent::GameState { reason: 3, value } => {
                changes.gamemode = Some((value + 0.5).floor() as u8);
            }
            ServerEvent::Attributes { id, properties } => {
                apply_attributes(
                    self.joined && id == self.entity_id,
                    id,
                    &properties,
                    world,
                    changes,
                );
            }
            ServerEvent::Difficulty(difficulty) => changes.difficulty = Some(difficulty),
            ServerEvent::SignEditor { position } => changes.sign_editor = Some(position),
            ServerEvent::Camera(id) => changes.camera = Some(id),
            ServerEvent::Bed {
                entity_id,
                position,
            } => {
                world.entities.set_bed(entity_id, Some(position));
                if self.joined && entity_id == self.entity_id {
                    changes.bed = Some(Some(position));
                }
            }
            ServerEvent::Map(map) => apply_map(world, map),
            ServerEvent::WorldBorder(action) => apply_border(&mut world.border, action),
            ServerEvent::ItemCollected {
                collected,
                collector,
            } => {
                if let Some(entity) = world.entities.get(collected) {
                    let (x, y, z) = entity.pos.to_blocks();
                    let at = [x, y, z];
                    let flight = match entity.kind {
                        EntityKind::XpOrb { count } => Some(Pickup::Orb { at, value: count }),
                        EntityKind::Object { .. } => {
                            entity.equipment[SLOT_HELD]
                                .clone()
                                .map(|worn| Pickup::Item {
                                    at,
                                    worn,
                                    count: entity.count,
                                })
                        }
                        _ => None,
                    };
                    if let Some(flight) = flight
                        && changes.pickups.len() < MAX_PICKUP_FLIGHTS
                    {
                        changes.pickups.push((collector, flight));
                    }
                    world.entities.remove(collected);
                }
            }
            ServerEvent::EntityAttached {
                id,
                vehicle,
                leash: false,
            } if id == self.entity_id => {
                changes.vehicle = Some(vehicle);
            }
            ServerEvent::Abilities {
                invulnerable,
                flying,
                allow_flying,
                creative_mode,
                fly_speed,
                walk_speed,
            } => {
                changes.player.push(PlayerUpdate::Abilities(Abilities {
                    invulnerable,
                    flying,
                    allow_flying,
                    creative_mode,
                    fly_speed,
                    walk_speed,
                }));
            }
            ServerEvent::GameState {
                reason: reason @ (1 | 2 | 7 | 8),
                value,
            } => changes.weather.push((reason, value)),
            ServerEvent::LightningSpawned { pos, .. } => {
                let (x, y, z) = pos.to_blocks();
                changes.lightning.push([x as f32, y as f32, z as f32]);
            }
            ServerEvent::ChunkLoaded(pos, column) => {
                world.insert_column(pos, *column);
                changes.dirty_columns.push(pos);
                self.stats.chunks_loaded += 1;
            }
            ServerEvent::ChunkUpdated(pos, update) => {
                if let Some(column) = world.take_column(pos) {
                    world.insert_column(pos, merge(column, *update));
                    changes.dirty_columns.push(pos);
                }
            }
            ServerEvent::ChunkUnloaded(pos) => {
                world.remove_column(pos);
                mark_column(pos, &mut changes.dirty);
                self.stats.chunks_unloaded += 1;
            }
            ServerEvent::BlockChanged { x, y, z, state } => {
                if world.set_block_lit(x, y, z, state, &mut changes.dirty) {
                    self.stats.block_changes += 1;
                }
            }
            ServerEvent::BlockBreakStage {
                id,
                position,
                stage,
            } => {
                if !(self.joined && id == self.entity_id) {
                    world.breaks.set(id, position, stage);
                }
            }
            ServerEvent::Chat(json, position) => {
                log::info!("chat: {json}");
                changes.chat.push((json, position));
            }
            ServerEvent::TabComplete(matches) => changes.tab_complete = Some(matches),
            ServerEvent::Respawn {
                dimension,
                difficulty,
                gamemode,
                level_type,
            } => {
                log::info!("respawn in dimension {dimension}");
                apply_respawn(world, changes, self.dimension, dimension);
                if changes.dimension.is_some() {
                    changes.flat = Some(is_flat(&level_type));
                }
                self.dimension = dimension;
                changes.difficulty = Some(difficulty);
                changes.gamemode = Some(gamemode);
            }
            ServerEvent::TimeUpdate { time_of_day, .. } => {
                changes.time_of_day = Some(time_of_day);
            }
            ServerEvent::SpawnPosition { x, y, z } => {
                changes.spawn = Some([x, y, z]);
            }
            ServerEvent::Experience { bar, level, .. } => {
                changes.experience = Some((bar, level));
            }
            ServerEvent::HeldItemChange(slot) => {
                if let Ok(slot) = u8::try_from(slot)
                    && slot < HOTBAR_SIZE
                {
                    world.inventory.select(slot);
                }
            }
            ServerEvent::SetSlot {
                window_id,
                slot,
                item,
            } => changes.windows.push(WindowUpdate::SetSlot {
                window_id,
                slot,
                item,
            }),
            ServerEvent::WindowItems { window_id, items } => {
                changes
                    .windows
                    .push(WindowUpdate::Items { window_id, items });
            }
            ServerEvent::WindowOpened {
                window_id,
                window_type,
                title,
                slot_count,
            } => changes.windows.push(WindowUpdate::Open {
                id: window_id,
                kind: window_type,
                title,
                slots: slot_count,
            }),
            ServerEvent::WindowClosed(_) => changes.windows.push(WindowUpdate::Close),
            ServerEvent::WindowProperty {
                window_id,
                property,
                value,
            } => changes.windows.push(WindowUpdate::Property {
                window_id,
                property,
                value,
            }),
            ServerEvent::EntityEffect {
                id,
                effect,
                amplifier,
                duration,
            } => {
                if self.joined && id == self.entity_id {
                    world.effects.apply(Effect {
                        id: effect,
                        amplifier,
                        duration,
                    });
                    changes.effects.push((effect, amplifier, duration));
                } else if self.joined {
                    world.entities.set_health_effect(id, effect, duration);
                }
            }
            ServerEvent::PluginMessage { channel, data } => {
                self.channels.handle(&channel, &data);
                if channel == mako_mods::control::REGISTER || channel == mako_mods::control::CHANNEL
                {
                    changes.plugin.push((channel, data));
                } else if channel == "MC|BOpen" {
                    changes.book_open = true;
                } else if channel == crate::trade_ui::LIST_CHANNEL {
                    match crate::trade_ui::read_list(&data) {
                        Some((window_id, trades)) => changes
                            .windows
                            .push(WindowUpdate::Trades { window_id, trades }),
                        None => log::warn!("ignoring a broken trade list"),
                    }
                } else if channel != crate::plugin_channels::UNREGISTER
                    && !self.channels.contains(&channel)
                {
                    log::debug!("ignoring message on unregistered channel {channel}");
                }
            }
            ServerEvent::EffectRemoved { id, effect } => {
                if self.joined && id == self.entity_id {
                    world.effects.remove(effect);
                } else if self.joined {
                    world.entities.set_health_effect(id, effect, 0);
                }
            }
            ServerEvent::EntitySpawned { id, entity } => spawn_entity(world, changes, id, *entity),
            ServerEvent::EntityMoved {
                id,
                delta,
                on_ground,
            } => {
                if self.joined && id == self.entity_id {
                    changes.player.push(PlayerUpdate::ServerMove(delta));
                }
                world.entities.move_relative(id, delta, on_ground);
                push_object_up(world, id);
            }
            ServerEvent::EntityLooked {
                id,
                yaw,
                pitch,
                on_ground,
            } => world.entities.look(id, yaw, pitch, on_ground),
            ServerEvent::EntityTeleported {
                id,
                pos,
                yaw,
                pitch,
                on_ground,
            } => {
                if self.joined && id == self.entity_id {
                    changes.player.push(PlayerUpdate::ServerTeleport {
                        pos: [pos.x, pos.y, pos.z],
                        yaw,
                        pitch,
                    });
                }
                world.entities.teleport(id, pos, yaw, pitch, on_ground);
                push_object_up(world, id);
            }
            ServerEvent::EntityHeadLook { id, head_yaw } => world.entities.head_look(id, head_yaw),
            ServerEvent::EntityFlags { id, flags } => {
                if self.joined && id == self.entity_id {
                    changes.own_flags = Some(flags);
                    changes
                        .player
                        .push(PlayerUpdate::SprintFlag(flags & FLAG_SPRINTING != 0));
                    changes.note(Arrival::SprintFlag(flags & FLAG_SPRINTING != 0));
                }
                world.entities.set_flags(id, flags)
            }
            ServerEvent::EntityAttached {
                id,
                vehicle: holder,
                leash,
            } => {
                world.entities.attach(id, holder, leash);
                if !leash {
                    world.entities.set_vehicle(id, holder);
                }
            }
            ServerEvent::EntityMeta { id, entries } => {
                if self.joined && id == self.entity_id {
                    for (index, value) in &entries {
                        match (index, value) {
                            (7, MetaValue::Int(colour)) => changes.own_potion = Some(*colour),
                            (8, MetaValue::Int(ambient)) => {
                                changes.own_potion_ambient = Some(ambient & 0xff != 0)
                            }
                            _ => {}
                        }
                    }
                }
                for (index, value) in entries {
                    world.entities.apply_meta(id, index, value);
                }
            }
            ServerEvent::EntitySkinParts { id, parts } => world.entities.set_skin_parts(id, parts),
            ServerEvent::EntityEquipment { id, slot, item } => {
                world
                    .entities
                    .set_equipment(id, slot, item.as_ref().map(Worn::from_stack));
            }
            ServerEvent::EntityScore { id, score } if id == self.entity_id => {
                changes.score = Some(score);
            }
            ServerEvent::EntityScore { .. } => {}
            ServerEvent::EntityAir { id, air } if id == self.entity_id => {
                changes.air = Some(air);
            }
            ServerEvent::EntityAbsorption { id, absorption } if id == self.entity_id => {
                changes.absorption = Some(absorption);
            }
            ServerEvent::EntityAir { .. } | ServerEvent::EntityAbsorption { .. } => {}
            ServerEvent::EntityAnimation { id, animation } => match animation {
                ANIMATION_LEAVE_BED => {
                    world.entities.set_bed(id, None);
                    if self.joined && id == self.entity_id {
                        changes.bed = Some(None);
                    }
                }
                ANIMATION_SWING_ARM => changes.entity_events.push((id, EntityEvent::Swing)),
                ANIMATION_TAKE_DAMAGE => changes.entity_events.push((id, EntityEvent::Hurt)),
                ANIMATION_CRITICAL_EFFECT | ANIMATION_MAGIC_CRITICAL_EFFECT => {
                    changes.particles.push(ParticleEvent::Animation {
                        entity: id,
                        kind: animation,
                    });
                }
                _ => {}
            },
            ServerEvent::EntityStatus { id, status } => {
                if status == STATUS_HURT {
                    changes.entity_events.push((id, EntityEvent::Hurt));
                }
                if status == STATUS_DEATH {
                    changes.entity_events.push((id, EntityEvent::Death));
                }
                if status == STATUS_FIREWORK_BURST
                    && changes.particles.len() < MAX_PARTICLE_EVENTS
                    && let Some(rocket) = world.entities.get(id)
                {
                    let (x, y, z) = rocket.pos.to_blocks();
                    changes.particles.push(ParticleEvent::Firework {
                        entity: id,
                        at: [x, y, z],
                        tag: rocket.firework.clone(),
                    });
                }
                if matches!(status, 6 | 7 | 12 | 13 | 14 | 15 | 18 | 20)
                    && changes.particles.len() < MAX_PARTICLE_EVENTS
                {
                    changes
                        .particles
                        .push(ParticleEvent::Status { entity: id, status });
                }
                if status == STATUS_WOLF_SHAKE {
                    changes.entity_events.push((id, EntityEvent::Shake));
                }
                if status == STATUS_RABBIT_HOP {
                    changes.entity_events.push((id, EntityEvent::Hop));
                }
                if status == STATUS_GOLEM_ROSE {
                    changes.entity_events.push((id, EntityEvent::Rose));
                }
                if status == STATUS_GOLEM_SLAM {
                    changes.entity_events.push((id, EntityEvent::Slam));
                }
                if status == STATUS_SHEEP_GRAZE {
                    changes.entity_events.push((id, EntityEvent::Graze));
                }
                if matches!(status, STATUS_REDUCED_DEBUG_ON | STATUS_REDUCED_DEBUG_OFF)
                    && self.joined
                    && id == self.entity_id
                {
                    changes.reduced_debug = Some(status == STATUS_REDUCED_DEBUG_ON);
                }
                if status == STATUS_ZOMBIE_CURE
                    && let Some(entity) = world.entities.get(id)
                {
                    let (x, y, z) = entity.pos.to_blocks();
                    changes
                        .sounds
                        .push(NetSound::ZombieRemedy { at: [x, y, z] });
                }
                if status == STATUS_HURT && self.joined && id == self.entity_id {
                    changes.sounds.push(NetSound::OwnHurt);
                }
                if status == STATUS_ITEM_USE_FINISHED && self.joined && id == self.entity_id {
                    changes.finished_use = true;
                }
            }
            ServerEvent::Sound {
                name,
                position,
                volume,
                pitch,
            } => changes.sounds.push(NetSound::Named {
                name,
                at: position,
                volume,
                pitch,
            }),
            ServerEvent::Particle(packet) => {
                if changes.particles.len() < MAX_PARTICLE_EVENTS {
                    changes.particles.push(ParticleEvent::Packet(packet));
                }
            }
            ServerEvent::WorldEffect {
                id,
                position,
                data,
                global,
            } => {
                if id == crate::world_sounds::EFFECT_RECORD
                    && !global
                    && let Some(title) = crate::world_sounds::record_title_key(data)
                {
                    changes.ui.push(UiEvent::RainbowActionBar(format!(
                        "{{\"translate\":\"record.nowPlaying\",\"with\":[{{\"translate\":\"{title}\"}}]}}"
                    )));
                }
                if changes.particles.len() < MAX_PARTICLE_EVENTS {
                    changes
                        .particles
                        .push(ParticleEvent::World { id, position, data });
                }
                if id == EFFECT_BLOCK_BREAK {
                    changes.sounds.push(NetSound::BlockBroken {
                        at: position,
                        block: (data & 0xfff) as u16,
                    });
                } else {
                    changes.sounds.push(NetSound::Effect {
                        id,
                        at: position,
                        data,
                        global,
                    });
                }
            }
            ServerEvent::BlockEntity {
                position,
                data: Some(data),
                ..
            } => {
                apply_tile_entity(world, position, &data, &mut changes.dirty);
            }
            ServerEvent::SignText { position, lines } => {
                apply_sign(world, position, lines);
            }
            ServerEvent::BlockAction {
                position,
                byte1,
                byte2,
                block,
            } => block_action(world, changes, position, byte1, byte2, block),
            ServerEvent::PlayerList(update) => world.players.apply(update),
            ServerEvent::EntitiesDestroyed(ids) => {
                for id in ids {
                    world.entities.remove(id);
                }
            }
            ServerEvent::EntityVelocity { id, velocity } => {
                if self.joined && id == self.entity_id {
                    changes.player.push(PlayerUpdate::SetMotion(
                        velocity.map(|v| f64::from(v) / 8000.0),
                    ));
                    changes.note(Arrival::Velocity);
                    self.stats.knockbacks += 1;
                } else {
                    world.entities.set_velocity(id, velocity);
                }
            }
            ServerEvent::Explosion {
                center,
                radius,
                blocks,
                player_motion,
            } => {
                changes.particles.push(ParticleEvent::Explosion {
                    center,
                    radius,
                    blocks: blocks.clone(),
                });
                let mut positions = Vec::with_capacity(blocks.len());
                for (x, y, z) in blocks {
                    if world.set_block(x, y, z, BlockState::AIR).is_some() {
                        positions.push([x, y, z]);
                    }
                }
                world.relight_blocks(&positions, &mut changes.dirty);
                changes
                    .player
                    .push(PlayerUpdate::AddMotion(player_motion.map(f64::from)));
                self.stats.explosions += 1;
            }
            ServerEvent::Transaction {
                window_id,
                action,
                accepted,
            } => {
                changes.note(Arrival::Transaction {
                    window_id,
                    action,
                    accepted,
                });
                if window_id == 0 && !accepted {
                    self.send_packet(
                        ClientPacket::ConfirmTransaction(ConfirmTransaction {
                            window_id: 0,
                            action,
                            accepted: true,
                        }),
                        "cannot confirm transaction",
                    )?;
                }
                changes.windows.push(WindowUpdate::Confirm {
                    window_id,
                    action,
                    accepted,
                });
            }
            ServerEvent::Objective { name, mode } => world.scoreboard.apply_objective(&name, mode),
            ServerEvent::Score {
                owner,
                objective,
                value: Some(value),
            } => world.scoreboard.set_score(&owner, &objective, value),
            ServerEvent::Score {
                owner,
                objective,
                value: None,
            } => world.scoreboard.remove_score(&owner, &objective),
            ServerEvent::DisplayObjective { slot, objective } => {
                world.scoreboard.set_display(slot, &objective);
            }
            ServerEvent::Team { name, action } => world.scoreboard.apply_team(&name, action),
            ServerEvent::TabHeaderFooter { header, footer } => {
                changes.ui.push(UiEvent::TabHeaderFooter { header, footer });
            }
            ServerEvent::ResourcePack(pack) => changes.resource_packs.push(pack),
            ServerEvent::Title(action) => changes.ui.push(UiEvent::Title(action)),
            ServerEvent::ActionBar(json) => changes.ui.push(UiEvent::ActionBar(json)),
            ServerEvent::BossData { id, name, health } => {
                changes.ui.push(UiEvent::BossData { id, name, health });
            }
            ServerEvent::Disconnected(reason) => {
                changes.disconnected = Some(format!("disconnected: {reason}"));
            }
            _ => {}
        }
        Ok(())
    }

    fn send_packet(&self, packet: ClientPacket, what: &'static str) -> Result<()> {
        match self.connection.send(packet) {
            Ok(()) => Ok(()),
            Err(Error::ConnectionClosed) => {
                let reason = closed_reason(self.connection.events(), CLOSE_DRAIN_TIMEOUT);
                log::warn!(
                    "send failed ({what}): connection closed, server kick reason {}",
                    if reason.is_some() {
                        "found"
                    } else {
                        "not found"
                    }
                );
                Err(closed_error(reason))
            }
            Err(error) => Err(error).context(what),
        }
    }

    pub fn send_resource_pack_status(
        &mut self,
        hash: String,
        status: mako_protocol::play::serverbound::ResourcePackResult,
    ) -> Result<()> {
        self.send_packet(
            ClientPacket::ResourcePackStatus(
                mako_protocol::play::serverbound::ResourcePackStatus { hash, status },
            ),
            "cannot send resource pack status",
        )
    }

    pub fn send_packets(&mut self, packets: Vec<ClientPacket>) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        for packet in packets {
            self.send_packet(packet, "cannot send window packet")?;
        }
        Ok(())
    }

    pub fn send_held_slot(&mut self, slot: u8) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        self.send_packet(
            ClientPacket::HeldItemChange(HeldItemChange {
                slot: i16::from(slot),
            }),
            "cannot send held item change",
        )
    }

    pub fn send_respawn(&mut self) -> Result<()> {
        self.send_packet(
            ClientPacket::ClientStatus(ClientStatus {
                action: ClientStatus::PERFORM_RESPAWN,
            }),
            "cannot send respawn",
        )
    }

    pub fn send_chat(&mut self, message: &str) -> Result<()> {
        let message: String = message.chars().take(MAX_CHAT_CHARS).collect();
        if message.trim().is_empty() {
            return Ok(());
        }
        self.send_packet(ClientPacket::Chat(Chat { message }), "cannot send chat")
    }

    pub fn send_tab_complete(
        &mut self,
        text: &str,
        looked_at_block: Option<Position>,
    ) -> Result<()> {
        self.send_packet(
            ClientPacket::TabComplete(TabComplete {
                text: text.to_owned(),
                looked_at_block,
            }),
            "cannot send tab complete",
        )
    }

    pub fn send_swing(&mut self) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        self.send_packet(ClientPacket::Animation(Animation), "cannot send arm swing")
    }

    pub fn send_dig(&mut self, status: DigStatus, block: [i32; 3], face: u8) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        let status = match status {
            DigStatus::Start => DigStatusPacket::Start,
            DigStatus::Abort => DigStatusPacket::Abort,
            DigStatus::Finish => DigStatusPacket::Finish,
        };
        self.send_packet(
            ClientPacket::PlayerDigging(PlayerDigging {
                status,
                position: Position {
                    x: block[0],
                    y: block[1],
                    z: block[2],
                },
                face,
            }),
            "cannot send digging",
        )
    }

    pub fn send_use_item(&mut self, item: Option<ItemStack>) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        self.send_packet(
            ClientPacket::BlockPlacement(PlayerBlockPlacement::in_air(item)),
            "cannot send item use",
        )
    }

    pub fn send_use_on_block(
        &mut self,
        block: [i32; 3],
        face: u8,
        cursor: [u8; 3],
        item: Option<ItemStack>,
    ) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        self.send_packet(
            ClientPacket::BlockPlacement(PlayerBlockPlacement {
                position: Position {
                    x: block[0],
                    y: block[1],
                    z: block[2],
                },
                face,
                item,
                cursor,
            }),
            "cannot send block use",
        )
    }

    pub fn send_release_use(&mut self) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        self.send_packet(
            ClientPacket::PlayerDigging(PlayerDigging {
                status: DigStatusPacket::ReleaseUse,
                position: Position { x: 0, y: 0, z: 0 },
                face: 0,
            }),
            "cannot send item release",
        )
    }

    pub fn send_interact(&mut self, target: i32, hit: Option<[f32; 3]>) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        let action = match hit {
            Some([x, y, z]) => UseAction::InteractAt { x, y, z },
            None => UseAction::Interact,
        };
        self.send_packet(
            ClientPacket::UseEntity(UseEntity { target, action }),
            "cannot send interaction",
        )
    }

    pub fn send_attack(&mut self, target: i32) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        self.send_packet(
            ClientPacket::UseEntity(UseEntity {
                target,
                action: UseAction::Attack,
            }),
            "cannot send attack",
        )
    }

    pub fn send_tick(&mut self, output: &TickOutput) -> Result<()> {
        if !self.joined {
            return Ok(());
        }
        if let Some(abilities) = output.abilities {
            self.send_packet(
                ClientPacket::PlayerAbilities(PlayerAbilitiesPacket {
                    flags: ability_flags(&abilities),
                    fly_speed: abilities.fly_speed,
                    walk_speed: abilities.walk_speed,
                }),
                "cannot send abilities",
            )?;
        }
        for action in [output.sprint_action, output.sneak_action]
            .into_iter()
            .flatten()
        {
            let action = match action {
                EntityAction::StartSneaking => EntityActionKind::StartSneaking,
                EntityAction::StopSneaking => EntityActionKind::StopSneaking,
                EntityAction::StartSprinting => EntityActionKind::StartSprinting,
                EntityAction::StopSprinting => EntityActionKind::StopSprinting,
            };
            self.send_packet(
                ClientPacket::EntityAction(EntityActionPacket {
                    entity_id: self.entity_id,
                    action,
                    jump_boost: 0,
                }),
                "cannot send entity action",
            )?;
        }
        if let Some(jump_boost) = output.horse_jump {
            self.send_packet(
                ClientPacket::EntityAction(EntityActionPacket {
                    entity_id: self.entity_id,
                    action: EntityActionKind::HorseJump,
                    jump_boost,
                }),
                "cannot send horse jump",
            )?;
        }
        let steer = output.steer;
        let packet = match output.packet {
            MovePacket::Ground { on_ground } => ClientPacket::Player(Player { on_ground }),
            MovePacket::Look {
                yaw,
                pitch,
                on_ground,
            } => ClientPacket::Look(PlayerLook {
                yaw,
                pitch,
                on_ground,
            }),
            MovePacket::Position { x, y, z, on_ground } => {
                ClientPacket::Position(PlayerPosition { x, y, z, on_ground })
            }
            MovePacket::PositionLook {
                x,
                y,
                z,
                yaw,
                pitch,
                on_ground,
            } => ClientPacket::PositionAndLook(PlayerPositionAndLook {
                x,
                y,
                z,
                yaw,
                pitch,
                on_ground,
            }),
        };
        self.send_packet(packet, "cannot send movement")?;
        if let Some(steer) = steer {
            let mut flags = 0;
            if steer.jump {
                flags |= STEER_JUMP;
            }
            if steer.sneak {
                flags |= STEER_UNMOUNT;
            }
            self.send_packet(
                ClientPacket::SteerVehicle(SteerVehicle {
                    sideways: steer.sideways,
                    forward: steer.forward,
                    flags,
                }),
                "cannot send steer input",
            )?;
        }
        Ok(())
    }
}

fn ability_flags(abilities: &Abilities) -> u8 {
    let mut flags = 0;
    if abilities.invulnerable {
        flags |= ABILITY_INVULNERABLE;
    }
    if abilities.flying {
        flags |= ABILITY_FLYING;
    }
    if abilities.allow_flying {
        flags |= ABILITY_ALLOW_FLYING;
    }
    if abilities.creative_mode {
        flags |= ABILITY_CREATIVE_MODE;
    }
    flags
}

fn block_action(
    world: &mut World,
    changes: &mut Changes,
    at: [i32; 3],
    byte1: u8,
    byte2: u8,
    block: i32,
) {
    match block {
        54 | 130 | 146 if byte1 == 1 => {
            world.tiles.open_lid(at, byte2);
        }
        25 if changes.particles.len() < MAX_PARTICLE_EVENTS => {
            changes.particles.push(ParticleEvent::Note {
                position: at,
                note: byte2,
            });
        }
        29 | 33 if byte1 <= 1 => {
            world.piston_action(at, byte1 == 0, &mut changes.dirty);
        }
        _ => {}
    }
}

fn apply_tile_entity(
    world: &mut World,
    position: [i32; 3],
    data: &Nbt,
    dirty: &mut Vec<SectionPos>,
) {
    if let Some(kind) = world.tiles.get(position).map(|tile| tile.kind) {
        let changed = world
            .tiles
            .set_data(position, tile_data::from_nbt(kind, data));
        if changed && kind == TileKind::FlowerPot {
            let [x, y, z] = position;
            mako_world::light::affected_sections(x, y, z, dirty);
        }
    }
}

fn apply_map(world: &mut World, map: Map) {
    let icons = map
        .icons
        .iter()
        .map(|icon| MapIcon::from_packed(icon.direction_and_type, icon.x, icon.z));
    let patch = map.patch.as_ref().map(|patch| MapPatch {
        columns: usize::from(patch.columns),
        rows: usize::from(patch.rows),
        x: usize::from(patch.x),
        z: usize::from(patch.z),
        data: &patch.data,
    });
    world.maps.update(map.item_damage, map.scale, icons, patch);
}

fn apply_border(border: &mut Border, action: WorldBorder) {
    let now = Instant::now();
    match action {
        WorldBorder::SetSize { diameter } => border.set_size(diameter),
        WorldBorder::LerpSize {
            old_diameter,
            new_diameter,
            speed,
        } => border.lerp_size(old_diameter, new_diameter, speed, now),
        WorldBorder::SetCenter { x, z } => border.set_center(x, z),
        WorldBorder::Initialize {
            x,
            z,
            old_diameter,
            new_diameter,
            speed,
            warning_time,
            warning_blocks,
            ..
        } => {
            border.set_center(x, z);
            border.lerp_size(old_diameter, new_diameter, speed, now);
            border.warning_time = warning_time;
            border.warning_blocks = warning_blocks;
        }
        WorldBorder::SetWarningTime(time) => border.warning_time = time,
        WorldBorder::SetWarningBlocks(blocks) => border.warning_blocks = blocks,
    }
}

fn apply_sign(world: &mut World, position: [i32; 3], lines: [String; 4]) {
    let lines = lines.map(|json| sign_line(&json));
    world.tiles.set_data(position, TileData::Sign { lines });
}

const MAX_SIGN_CHARS: usize = 384;

fn sign_line(json: &str) -> String {
    let translations = Translations::default();
    chat::sign_text(&chat::parse(json, &translations), MAX_SIGN_CHARS)
}

fn is_flat(level_type: &str) -> bool {
    level_type.eq_ignore_ascii_case("flat")
}

fn apply_respawn(world: &mut World, changes: &mut Changes, from: i32, to: i32) {
    if to != from {
        unload_world(world, &mut changes.dirty);
        world.border = Border::default();
        changes.dimension = Some(to);
    }
    world.set_has_sky_light(has_sky_light(to));
    changes.respawned = true;
    changes.movement_speed = None;
    changes.max_health = None;
    changes.vehicle = None;
    world.effects.clear();
    world.inventory = Inventory::default();
    changes.windows.push(WindowUpdate::Joined);
}

fn unload_world(world: &mut World, dirty: &mut Vec<SectionPos>) {
    world.entities.clear();
    world.breaks.clear();
    let loaded: Vec<ColumnPos> = world.columns().map(|(pos, _)| *pos).collect();
    for pos in loaded {
        world.remove_column(pos);
        mark_column(pos, dirty);
    }
}

fn modifiers(property: &EntityProperty) -> impl Iterator<Item = Modifier> + '_ {
    property.modifiers.iter().map(|m| Modifier {
        uuid: m.uuid,
        amount: m.amount,
        operation: m.operation as u8,
    })
}

fn apply_attributes(
    own: bool,
    id: i32,
    properties: &[EntityProperty],
    world: &mut World,
    changes: &mut Changes,
) {
    for property in properties {
        match property.key.as_str() {
            MOVEMENT_SPEED_KEY if own => {
                changes.movement_speed = Some((property.value, modifiers(property).collect()));
                changes.note(Arrival::SpeedAttribute);
            }
            MAX_HEALTH_KEY => {
                let mut health = Attribute::max_health();
                health.replace(property.value, modifiers(property));
                let max = health.value() as f32;
                if own {
                    changes.max_health = Some(max);
                } else {
                    world.entities.set_max_health(id, max);
                }
            }
            _ => {}
        }
    }
}

pub fn drop_packets(presses: u32, ctrl: bool, spectator: bool) -> Vec<ClientPacket> {
    if spectator {
        return Vec::new();
    }
    let status = if ctrl {
        DigStatusPacket::DropStack
    } else {
        DigStatusPacket::DropItem
    };
    (0..presses)
        .map(|_| {
            ClientPacket::PlayerDigging(PlayerDigging {
                status,
                position: Position { x: 0, y: 0, z: 0 },
                face: 0,
            })
        })
        .collect()
}

fn merge(mut column: Column, update: Column) -> Column {
    for (slot, section) in column.sections.iter_mut().zip(update.sections) {
        if section.is_some() {
            *slot = section;
        }
    }
    if update.biomes.is_some() {
        column.biomes = update.biomes;
    }
    column
}

fn expand_columns(changes: &mut Changes) {
    if changes.dirty_columns.is_empty() {
        return;
    }
    let mut ring: Vec<(i32, i32)> = Vec::with_capacity(changes.dirty_columns.len() * 9);
    for pos in changes.dirty_columns.drain(..) {
        for dx in -1..=1 {
            for dz in -1..=1 {
                ring.push((pos.x + dx, pos.z + dz));
            }
        }
    }
    ring.sort_unstable();
    ring.dedup();
    changes.dirty.reserve(ring.len() * SECTIONS_PER_COLUMN);
    for (x, z) in ring {
        for y in 0..SECTIONS_PER_COLUMN as i32 {
            changes.dirty.push(SectionPos { x, y, z });
        }
    }
}

fn mark_column(pos: ColumnPos, out: &mut Vec<SectionPos>) {
    for (dx, dz) in (-1..=1).flat_map(|dx| (-1..=1).map(move |dz| (dx, dz))) {
        for y in 0..SECTIONS_PER_COLUMN as i32 {
            out.push(SectionPos {
                x: pos.x + dx,
                y,
                z: pos.z + dz,
            });
        }
    }
}

const OBJECT_PRIMED_TNT: u8 = 50;
const OBJECT_FALLING_BLOCK: u8 = 70;

fn push_object_up(world: &mut World, id: i32) {
    let Some(entity) = world.entities.get(id) else {
        return;
    };
    let EntityKind::Object { kind, .. } = entity.kind else {
        return;
    };
    if kind != OBJECT_PRIMED_TNT && kind != OBJECT_FALLING_BLOCK {
        return;
    }
    let Some(size) = mako_world::object_size(kind) else {
        return;
    };
    let (x, y, z) = entity.smoothed_position();
    let bb = mako_physics::entity_box(x, y, z, size.width, size.height);
    let mut scratch = Vec::new();
    if let Some(dy) = mako_physics::push_up_from_blocks(world, &bb, &mut scratch) {
        world.entities.lift_smoothed(id, dy);
    }
}

const CLOSE_DRAIN_TIMEOUT: Duration = Duration::from_millis(750);

fn closed_reason(events: &Receiver<ServerEvent>, wait: Duration) -> Option<String> {
    let deadline = Instant::now() + wait;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(ServerEvent::Disconnected(reason)) => return Some(reason),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

fn closed_error(reason: Option<String>) -> anyhow::Error {
    match reason {
        Some(reason) => anyhow!("disconnected: {reason}"),
        None => anyhow!("Connection closed by the server"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use mako_auth::GameSession;
    use mako_protocol::FrameCodec;
    use mako_protocol::Packet;
    use mako_protocol::packet::LoginSuccess;
    use mako_protocol::play::clientbound as cb;
    use mako_world::Section;
    use std::io::BufReader;
    use std::net::{TcpListener, TcpStream};

    pub(crate) struct Server {
        stream: TcpStream,
        reader: BufReader<TcpStream>,
        codec: FrameCodec,
    }

    impl Server {
        pub(crate) fn connect(entity_id: i32) -> (NetSession, Self) {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                stream.set_nodelay(true).unwrap();
                let mut server = Self {
                    reader: BufReader::new(stream.try_clone().unwrap()),
                    stream,
                    codec: FrameCodec::new(),
                };
                server.read();
                server.read();
                server.send(&LoginSuccess {
                    uuid: "11111111-2222-3333-4444-555555555555".into(),
                    name: "Tester".into(),
                });
                server.send(&cb::JoinGame {
                    entity_id,
                    gamemode: 0,
                    dimension: 0,
                    difficulty: 0,
                    max_players: 20,
                    level_type: "flat".into(),
                    reduced_debug_info: false,
                });
                assert_eq!([server.read_id(), server.read_id()], [0x15, 0x17]);
                server
            });
            let target = Target::parse(&format!("127.0.0.1:{port}"), "Tester").unwrap();
            let net = NetSession::connect(&target).unwrap();
            (net, server.join().unwrap())
        }

        pub(crate) fn send<P: Packet>(&mut self, packet: &P) {
            self.codec
                .write_frame(&mut self.stream, &packet.encode().unwrap())
                .unwrap();
        }

        /// Sends one packet as recorded: id and body, without the length prefix.
        pub(crate) fn send_raw(&mut self, packet: &[u8]) {
            self.codec.write_frame(&mut self.stream, packet).unwrap();
        }

        pub(crate) fn read(&mut self) -> Vec<u8> {
            self.codec.read_frame(&mut self.reader).unwrap()
        }

        fn read_id(&mut self) -> u8 {
            self.read()[0]
        }
    }

    #[test]
    fn transactions_and_teleports_are_answered_when_the_main_thread_applies_them() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (polled_tx, polled_rx) = std::sync::mpsc::channel::<()>();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream.set_nodelay(true).unwrap();
            let mut s = Server {
                reader: BufReader::new(stream.try_clone().unwrap()),
                stream,
                codec: FrameCodec::new(),
            };
            s.read();
            s.read();
            s.send(&LoginSuccess {
                uuid: "11111111-2222-3333-4444-555555555555".into(),
                name: "Tester".into(),
            });
            s.send(&cb::JoinGame {
                entity_id: 7,
                gamemode: 0,
                dimension: 0,
                difficulty: 1,
                max_players: 20,
                level_type: "flat".into(),
                reduced_debug_info: false,
            });
            s.send(&cb::ConfirmTransaction {
                window_id: 0,
                action: -3,
                accepted: false,
            });
            s.send(&cb::PlayerPositionAndLook {
                x: 1.5,
                y: 70.0,
                z: -2.5,
                yaw: 45.0,
                pitch: 10.0,
                flags: 0,
            });
            let before_poll = [s.read_id(), s.read_id()];
            std::thread::sleep(Duration::from_millis(300));
            s.stream.set_nonblocking(true).unwrap();
            let early = s.codec.read_frame(&mut s.reader).is_ok();
            s.stream.set_nonblocking(false).unwrap();
            polled_tx.send(()).unwrap();
            let after_poll = [s.read(), s.read()];
            let _ = finish_rx.recv();
            (before_poll, early, after_poll)
        });
        let target = Target::parse(&format!("127.0.0.1:{port}"), "Tester").unwrap();
        let mut net = NetSession::connect(&target).unwrap();
        let mut world = World::new();
        let mut teleported = false;
        if let Err(error) = polled_rx.recv_timeout(Duration::from_secs(5)) {
            panic!("the server did not reach the poll point: {error}");
        }
        let waited = std::time::Instant::now();
        while !teleported {
            assert!(waited.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
            let changes = net.poll(&mut world).unwrap();
            teleported = changes
                .player
                .iter()
                .any(|update| matches!(update, PlayerUpdate::Teleport(_)));
        }
        finish_tx.send(()).unwrap();
        let (before_poll, early, after_poll) = server.join().unwrap();
        assert_eq!(before_poll, [0x15, 0x17]);
        assert!(!early);
        assert_eq!(
            after_poll[0],
            ConfirmTransaction {
                window_id: 0,
                action: -3,
                accepted: true,
            }
            .encode()
            .unwrap()
        );
        let teleport = PlayerPositionAndLook::decode(&after_poll[1]).unwrap();
        assert_eq!((teleport.x, teleport.y, teleport.z), (1.5, 70.0, -2.5));
        assert!(!teleport.on_ground);
    }

    #[test]
    fn velocity_between_two_transactions_keeps_arrival_and_reply_order() {
        let (mut net, mut server) = Server::connect(7);
        net.set_arrival_trace(true);
        server.send(&cb::ConfirmTransaction {
            window_id: 0,
            action: -4,
            accepted: false,
        });
        server.send(&cb::EntityVelocity {
            entity_id: 7,
            velocity: [800, 2000, -400],
        });
        server.send(&cb::ConfirmTransaction {
            window_id: 0,
            action: -3,
            accepted: false,
        });
        let mut world = World::new();
        let mut arrivals = Vec::new();
        let mut motion = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while arrivals.len() < 3 {
            assert!(Instant::now() < deadline);
            let changes = net.poll(&mut world).unwrap();
            arrivals.extend(changes.arrivals.iter().copied());
            motion.extend(changes.player.iter().filter_map(|update| match update {
                PlayerUpdate::SetMotion(motion) => Some(*motion),
                _ => None,
            }));
            std::thread::sleep(Duration::from_millis(1));
        }
        let pending = |action| Arrival::Transaction {
            window_id: 0,
            action,
            accepted: false,
        };
        assert_eq!(arrivals, [pending(-4), Arrival::Velocity, pending(-3)]);
        assert_eq!(motion, [[0.1, 0.25, -0.05]]);
        for action in [-4, -3] {
            assert_eq!(
                server.read(),
                ConfirmTransaction {
                    window_id: 0,
                    action,
                    accepted: true,
                }
                .encode()
                .unwrap()
            );
        }
    }

    #[test]
    fn relative_teleports_resolve_against_the_current_player() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut s = Server {
                reader: BufReader::new(stream.try_clone().unwrap()),
                stream,
                codec: FrameCodec::new(),
            };
            s.read();
            s.read();
            s.send(&LoginSuccess {
                uuid: "11111111-2222-3333-4444-555555555555".into(),
                name: "Tester".into(),
            });
            s.send(&cb::JoinGame {
                entity_id: 7,
                gamemode: 0,
                dimension: 0,
                difficulty: 1,
                max_players: 20,
                level_type: "flat".into(),
                reduced_debug_info: false,
            });
            s.send(&cb::PlayerPositionAndLook {
                x: 0.5,
                y: 70.0,
                z: 0.0,
                yaw: 10.0,
                pitch: 5.0,
                flags: cb::REL_X | cb::REL_Z | cb::REL_YAW,
            });
            s.read();
            s.read();
            let reply = s.read();
            let _ = finish_rx.recv();
            reply
        });
        let target = Target::parse(&format!("127.0.0.1:{port}"), "Tester").unwrap();
        let mut net = NetSession::connect(&target).unwrap();
        let mut world = World::new();
        let player = mako_physics::Player::new(100.0, 64.0, 50.0, 30.0, -20.0);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let teleport = loop {
            assert!(std::time::Instant::now() < deadline);
            net.set_pose(&player);
            let changes = net.poll(&mut world).unwrap();
            if let Some(PlayerUpdate::Teleport(t)) = changes
                .player
                .iter()
                .find(|update| matches!(update, PlayerUpdate::Teleport(_)))
            {
                break *t;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(
            (
                teleport.x,
                teleport.y,
                teleport.z,
                teleport.yaw,
                teleport.pitch
            ),
            (100.5, 70.0, 50.0, 40.0, 5.0)
        );
        finish_tx.send(()).unwrap();
        let reply = PlayerPositionAndLook::decode(&server.join().unwrap()).unwrap();
        assert_eq!(
            (reply.x, reply.y, reply.z, reply.yaw, reply.pitch),
            (100.5, 70.0, 50.0, 40.0, 5.0)
        );
        assert!(!reply.on_ground);
    }

    #[test]
    fn own_effects_reach_the_world_and_others_do_not() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (applied_tx, applied_rx) = std::sync::mpsc::channel::<()>();
        let (finish_tx, finish_rx) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut s = Server {
                reader: BufReader::new(stream.try_clone().unwrap()),
                stream,
                codec: FrameCodec::new(),
            };
            s.read();
            s.read();
            s.send(&LoginSuccess {
                uuid: "11111111-2222-3333-4444-555555555555".into(),
                name: "Tester".into(),
            });
            s.send(&cb::JoinGame {
                entity_id: 7,
                gamemode: 0,
                dimension: 0,
                difficulty: 1,
                max_players: 20,
                level_type: "flat".into(),
                reduced_debug_info: false,
            });
            for (entity_id, effect_id) in [(9, 2), (7, 1), (7, 8)] {
                s.send(&cb::EntityEffect {
                    entity_id,
                    effect_id,
                    amplifier: 1,
                    duration: 200,
                    hide_particles: false,
                });
            }
            let _ = applied_rx.recv();
            s.send(&cb::RemoveEntityEffect {
                entity_id: 7,
                effect_id: 1,
            });
            let _ = finish_rx.recv();
        });
        let target = Target::parse(&format!("127.0.0.1:{port}"), "Tester").unwrap();
        let mut net = NetSession::connect(&target).unwrap();
        let mut world = World::new();
        let mut seen = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while world.effects.get(8).is_none() {
            assert!(std::time::Instant::now() < deadline);
            seen.extend(net.poll(&mut world).unwrap().effects);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(seen, [(1, 1, 200), (8, 1, 200)]);
        assert_eq!(world.effects.get(1).map(|e| e.amplifier), Some(1));
        assert!(world.effects.get(2).is_none());
        assert_eq!(mako_physics::Effects::of(&world.effects).jump_boost, 2);
        applied_tx.send(()).unwrap();
        while world.effects.get(1).is_some() {
            assert!(std::time::Instant::now() < deadline);
            net.poll(&mut world).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(world.effects.get(8).is_some());
        finish_tx.send(()).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn block_actions_move_the_chest_lid_and_make_no_local_sound() {
        let mut world = World::new();
        let mut changes = Changes::default();
        let chest = [3, 64, 3];
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.set_block(3, 64, 3, BlockState::new(54, 2));
        block_action(&mut world, &mut changes, chest, 1, 1, 54);
        block_action(&mut world, &mut changes, chest, 1, 2, 54);
        block_action(&mut world, &mut changes, chest, 1, 0, 54);
        assert_eq!(world.tiles.lid(chest).map(|lid| lid.users), Some(0));
        block_action(&mut world, &mut changes, [0, 0, 0], 1, 1, 54);
        block_action(&mut world, &mut changes, [2, 1, 1], 1, 0, 33);
        block_action(&mut world, &mut changes, [2, 1, 1], 0, 0, 1);
        assert!(changes.sounds.is_empty() && changes.particles.is_empty());
    }

    #[test]
    fn a_note_block_action_asks_for_a_note_particle() {
        let mut world = World::new();
        let mut changes = Changes::default();
        block_action(&mut world, &mut changes, [1, 2, 3], 3, 12, 25);
        assert_eq!(
            changes.particles,
            [ParticleEvent::Note {
                position: [1, 2, 3],
                note: 12
            }]
        );
    }

    #[test]
    fn a_piston_action_runs_the_move_on_the_clients_world() {
        let mut world = World::new();
        let mut changes = Changes::default();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.set_block(0, 64, 0, BlockState::new(33, 5));
        world.set_block(1, 64, 0, BlockState::new(1, 0));
        block_action(&mut world, &mut changes, [0, 64, 0], 0, 5, 33);
        assert_eq!(world.block(0, 64, 0), BlockState::new(33, 13));
        assert_eq!(world.moving.len(), 2);
        assert!(!changes.dirty.is_empty());
    }

    #[test]
    fn a_hand_encoded_partial_map_packet_keeps_the_rest_of_the_picture() {
        let mut full = vec![0x34, 7, 0, 0, 128, 128, 0, 0, 0x80, 0x80, 0x01];
        full.extend(std::iter::repeat_n(30u8, 128 * 128));
        let mut world = World::new();
        apply_map(&mut world, Map::decode(&full).unwrap());
        apply_map(
            &mut world,
            Map::decode(&[0x34, 7, 0, 0, 2, 1, 5, 3, 2, 34, 35]).unwrap(),
        );
        apply_map(&mut world, Map::decode(&[0x34, 7, 0, 0, 0]).unwrap());
        let colors = world.maps.get(7).unwrap().colors();
        assert_eq!(colors[3 * 128 + 4..3 * 128 + 8], [30, 34, 35, 30]);
        assert_eq!(colors[2 * 128 + 5], 30);
        assert_eq!(colors[4 * 128 + 5], 30);
        assert_eq!(colors.iter().filter(|&&c| c != 30).count(), 2);
    }

    #[test]
    fn map_packets_fill_the_map_and_replace_its_icons() {
        use mako_protocol::play::misc::{MapIcon as WireIcon, MapPatch as WirePatch};
        let mut world = World::new();
        apply_map(
            &mut world,
            Map {
                item_damage: 4,
                scale: 2,
                icons: vec![WireIcon {
                    direction_and_type: 0x35,
                    x: 6,
                    z: -7,
                }],
                patch: Some(WirePatch {
                    columns: 2,
                    rows: 2,
                    x: 3,
                    z: 1,
                    data: vec![9, 10, 11, 12],
                }),
            },
        );
        let map = world.maps.get(4).unwrap();
        assert_eq!(map.scale, 2);
        assert_eq!((map.icons[0].kind, map.icons[0].rotation), (3, 5));
        assert_eq!(map.colors()[128 + 3..128 + 5], [9, 10]);
        assert_eq!(map.colors()[256 + 3..256 + 5], [11, 12]);
    }

    #[test]
    fn border_packets_move_the_wall() {
        let mut border = Border::default();
        apply_border(
            &mut border,
            WorldBorder::Initialize {
                x: 10.0,
                z: -4.0,
                old_diameter: 100.0,
                new_diameter: 100.0,
                speed: 0,
                portal_teleport_boundary: 29_999_984,
                warning_time: 20,
                warning_blocks: 9,
            },
        );
        let now = Instant::now();
        assert_eq!(border.bounds(now), [-40.0, -54.0, 60.0, 46.0]);
        assert_eq!((border.warning_time, border.warning_blocks), (20, 9));
        apply_border(&mut border, WorldBorder::SetSize { diameter: 20.0 });
        apply_border(&mut border, WorldBorder::SetCenter { x: 0.0, z: 0.0 });
        apply_border(&mut border, WorldBorder::SetWarningBlocks(3));
        assert_eq!(border.bounds(now), [-10.0, -10.0, 10.0, 10.0]);
        assert_eq!(border.warning_blocks, 3);
    }

    #[test]
    fn sign_text_and_block_entities_reach_the_tiles() {
        let mut world = World::new();
        let at = [3, 64, 3];
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.set_block(at[0], at[1], at[2], BlockState::new(63, 4));
        apply_sign(
            &mut world,
            at,
            [
                "\"Hi\"".into(),
                "{\"text\":\"there\"}".into(),
                String::new(),
                "plain".into(),
            ],
        );
        let Some(TileData::Sign { lines }) = world.tiles.get(at).map(|t| t.data.clone()) else {
            panic!("expected sign data");
        };
        assert_eq!(lines[0], "Hi");
        assert_eq!(lines[1], "there");
        assert_eq!(lines[3], "plain");
        let skull = [4, 64, 3];
        world.set_block(skull[0], skull[1], skull[2], BlockState::new(144, 1));
        let nbt = Nbt::Compound(vec![("SkullType".into(), Nbt::Byte(1))]);
        apply_tile_entity(&mut world, skull, &nbt, &mut Vec::new());
        assert!(matches!(
            world.tiles.get(skull).map(|t| &t.data),
            Some(TileData::Skull { kind: 1, .. })
        ));
        apply_tile_entity(&mut world, [9, 9, 9], &nbt, &mut Vec::new());
        assert!(world.tiles.get([9, 9, 9]).is_none());
    }

    fn loaded_world() -> World {
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.effects.apply(Effect {
            id: 1,
            amplifier: 0,
            duration: 100,
        });
        world.inventory.select(4);
        world
    }

    fn stale_changes() -> Changes {
        Changes {
            movement_speed: Some((0.3, Vec::new())),
            max_health: Some(40.0),
            vehicle: Some(7),
            ..Changes::default()
        }
    }

    #[test]
    fn respawn_in_the_same_dimension_keeps_the_world() {
        let mut world = loaded_world();
        let mut changes = stale_changes();
        apply_respawn(&mut world, &mut changes, 0, 0);
        assert_eq!(world.columns().count(), 1);
        assert!(changes.dimension.is_none());
        assert!(changes.dirty.is_empty());
        assert!(changes.respawned);
        assert!(world.effects.is_empty());
        assert_eq!(world.inventory.selected(), 0);
        assert!(changes.movement_speed.is_none());
        assert!(changes.max_health.is_none());
        assert!(changes.vehicle.is_none());
        assert!(matches!(changes.windows[..], [WindowUpdate::Joined]));
    }

    #[test]
    fn respawn_in_another_dimension_unloads_the_world() {
        for (from, to, sky) in [(0, -1, false), (-1, 1, false), (1, 0, true)] {
            let mut world = loaded_world();
            let mut changes = stale_changes();
            apply_respawn(&mut world, &mut changes, from, to);
            assert_eq!(world.columns().count(), 0);
            assert_eq!(changes.dimension, Some(to));
            assert!(!changes.dirty.is_empty());
            assert_eq!(world.has_sky_light(), sky);
            assert!(world.effects.is_empty());
        }
    }

    fn property(key: &str, value: f64, modifiers: &[(u128, f64, i8)]) -> EntityProperty {
        EntityProperty {
            key: key.into(),
            value,
            modifiers: modifiers
                .iter()
                .map(|&(uuid, amount, operation)| {
                    mako_protocol::play::clientbound::AttributeModifier {
                        uuid,
                        amount,
                        operation,
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn attributes_reach_the_player_and_other_living_entities() {
        let properties = [
            property(MOVEMENT_SPEED_KEY, 0.1, &[(1, 0.5, 2)]),
            property(MAX_HEALTH_KEY, 20.0, &[(2, 10.0, 0), (3, 1.0, 1)]),
            property("generic.followRange", 16.0, &[]),
        ];
        let mut world = World::new();
        world.entities.spawn(
            9,
            mako_world::Entity::new(
                EntityKind::Mob { kind: 64 },
                mako_world::FixedPos { x: 0, y: 0, z: 0 },
                0,
                0,
            ),
        );
        let mut changes = Changes::default();
        apply_attributes(true, 5, &properties, &mut world, &mut changes);
        let (base, modifiers) = changes.movement_speed.clone().unwrap();
        assert_eq!(base, 0.1);
        assert_eq!(
            modifiers,
            vec![Modifier {
                uuid: 1,
                amount: 0.5,
                operation: 2
            }]
        );
        assert_eq!(changes.max_health, Some(60.0));
        assert!(changes.ui.is_empty());

        let mut changes = Changes::default();
        apply_attributes(false, 9, &properties, &mut world, &mut changes);
        assert!(changes.movement_speed.is_none());
        assert!(changes.max_health.is_none());
        assert!(changes.ui.is_empty());
        assert_eq!(world.entities.get(9).unwrap().max_health, Some(60.0));
    }

    #[test]
    fn parses_targets() {
        let t = Target::parse("localhost:25570", "Tester").unwrap();
        assert_eq!((t.host.as_str(), t.port), ("localhost", 25570));
        let t = Target::parse("mc.example.net", "Tester").unwrap();
        assert_eq!(t.port, 25565);
        assert!(Target::parse("host:notaport", "x").is_err());
    }

    #[test]
    fn the_signed_in_profile_name_replaces_the_offline_name() {
        let session = GameSession {
            name: "Notch".into(),
            uuid: "069a79f444e94726a5befca90e38aaf5".into(),
            access_token: mako_auth::Secret::new("SECRET-VALUE".into()),
        };
        let t = Target::parse("localhost", "MakoDev")
            .unwrap()
            .with_session(Some(session.clone()));
        assert_eq!(t.name, "Notch");
        assert_eq!(t.session, Some(session));
        assert!(!format!("{t:?}").contains("SECRET-VALUE"));
        let t = Target::parse("localhost", "MakoDev")
            .unwrap()
            .with_session(None);
        assert_eq!((t.name.as_str(), t.session), ("MakoDev", None));
    }

    #[test]
    fn a_partial_chunk_for_an_unloaded_column_is_dropped() {
        let (mut net, mut server) = Server::connect(7);
        let mut partial = Column::empty();
        let mut section = Section::empty();
        section.set(0, 0, 0, BlockState::new(1, 0));
        partial.sections[2] = Some(section);
        let stray = ColumnPos { x: 5, z: 5 };
        let marker = ColumnPos { x: 0, z: 0 };
        let mut base = Column::empty();
        base.sections[0] = Some(Section::empty());
        server.send(&cb::ChunkData::from_column(stray, &partial, false, true));
        server.send(&cb::ChunkData::from_column(marker, &base, true, true));
        server.send(&cb::ChunkData::from_column(marker, &partial, false, true));
        let mut world = World::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while world.column(marker).is_none_or(|c| c.sections[2].is_none()) {
            assert!(std::time::Instant::now() < deadline);
            net.poll(&mut world).unwrap();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(world.column(stray).is_none());
    }

    #[test]
    fn game_state_and_status_packets_reach_their_handlers() {
        let (mut net, mut server) = Server::connect(7);
        for (reason, value) in [(0, 0.0), (6, 0.0), (10, 0.0), (3, 2.6)] {
            server.send(&cb::ChangeGameState { reason, value });
        }
        for (entity_id, status) in [(7, 22), (9, 23), (7, 23), (7, 22)] {
            server.send(&mako_protocol::play::players::EntityStatus { entity_id, status });
        }
        server.send(&mako_protocol::play::sound::WorldEffect {
            id: 1005,
            position: mako_protocol::codec::Position { x: 1, y: 2, z: 3 },
            data: 2256,
            relative_volume_disabled: false,
        });
        let mut world = World::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut all = Changes::default();
        while !all
            .ui
            .iter()
            .any(|event| matches!(event, UiEvent::RainbowActionBar(_)))
        {
            assert!(std::time::Instant::now() < deadline);
            let changes = net.poll(&mut world).unwrap();
            all.chat.extend(changes.chat);
            all.sounds.extend(changes.sounds);
            all.ui.extend(changes.ui);
            all.gamemode = changes.gamemode.or(all.gamemode);
            all.reduced_debug = changes.reduced_debug.or(all.reduced_debug);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(all.chat.len(), 1);
        assert!(all.chat[0].0.contains("tile.bed.notValid"));
        assert_eq!(
            all.sounds[..2],
            [NetSound::HitDing, NetSound::GuardianCurse]
        );
        assert_eq!(all.gamemode, Some(3));
        assert_eq!(all.reduced_debug, Some(true));
        assert!(
            all.ui.iter().any(|event| matches!(event, UiEvent::RainbowActionBar(json) if json.contains("item.record.13.desc")))
        );
    }

    #[test]
    fn merge_keeps_old_sections() {
        let mut old = Column::empty();
        old.sections[0] = Some(Section::empty());
        let mut update = Column::empty();
        let mut s = Section::empty();
        s.set(0, 0, 0, BlockState::new(1, 0));
        update.sections[3] = Some(s);
        let merged = merge(old, update);
        assert!(merged.sections[0].is_some());
        assert!(merged.sections[3].is_some());
        assert!(merged.sections[1].is_none());
    }

    #[test]
    fn loaded_columns_expand_once_for_a_burst() {
        let mut changes = Changes::default();
        for x in 0..64 {
            for z in 0..64 {
                changes.dirty_columns.push(ColumnPos { x, z });
            }
        }
        expand_columns(&mut changes);
        assert_eq!(changes.dirty.len(), 66 * 66 * SECTIONS_PER_COLUMN);
        assert!(changes.dirty_columns.is_empty());
    }

    #[test]
    fn column_marks_neighbours() {
        let mut out = Vec::new();
        mark_column(ColumnPos { x: 2, z: -3 }, &mut out);
        assert_eq!(out.len(), 9 * SECTIONS_PER_COLUMN);
        assert!(out.contains(&SectionPos { x: 3, y: 15, z: -3 }));
        assert!(out.contains(&SectionPos { x: 2, y: 0, z: -4 }));
        assert!(out.contains(&SectionPos { x: 1, y: 3, z: -2 }));
    }

    #[test]
    fn ability_flags_match_the_protocol_bits() {
        let mut abilities = Abilities::default();
        assert_eq!(ability_flags(&abilities), 0);
        abilities.flying = true;
        abilities.allow_flying = true;
        assert_eq!(ability_flags(&abilities), 0x06);
        abilities.invulnerable = true;
        abilities.creative_mode = true;
        assert_eq!(ability_flags(&abilities), 0x0f);
    }

    fn digging(status: DigStatusPacket) -> ClientPacket {
        ClientPacket::PlayerDigging(PlayerDigging {
            status,
            position: Position { x: 0, y: 0, z: 0 },
            face: 0,
        })
    }

    #[test]
    fn drop_press_sends_one_drop_item_packet() {
        assert_eq!(
            drop_packets(1, false, false),
            vec![digging(DigStatusPacket::DropItem)]
        );
    }

    #[test]
    fn control_drop_sends_the_whole_stack() {
        assert_eq!(
            drop_packets(1, true, false),
            vec![digging(DigStatusPacket::DropStack)]
        );
    }

    #[test]
    fn key_repeat_drops_once_per_press() {
        assert_eq!(drop_packets(3, false, false).len(), 3);
        assert_eq!(drop_packets(3, true, false).len(), 3);
        assert!(
            drop_packets(3, false, false)
                .iter()
                .all(|p| *p == digging(DigStatusPacket::DropItem))
        );
    }

    #[test]
    fn spectators_and_idle_hands_send_nothing() {
        assert!(drop_packets(1, false, true).is_empty());
        assert!(drop_packets(1, true, true).is_empty());
        assert!(drop_packets(0, false, false).is_empty());
        assert!(drop_packets(0, true, false).is_empty());
    }

    #[test]
    fn drop_packets_match_the_vanilla_wire_bytes() {
        assert_eq!(
            drop_packets(1, false, false)[0].encode().unwrap(),
            vec![0x07, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            drop_packets(1, true, false)[0].encode().unwrap(),
            vec![0x07, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn plugin_messages_before_disconnect_in_one_poll_are_kept() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut s = Server {
                reader: BufReader::new(stream.try_clone().unwrap()),
                stream,
                codec: FrameCodec::new(),
            };
            s.read();
            s.read();
            s.send(&LoginSuccess {
                uuid: "11111111-2222-3333-4444-555555555555".into(),
                name: "Tester".into(),
            });
            s.send(&cb::JoinGame {
                entity_id: 7,
                gamemode: 0,
                dimension: 0,
                difficulty: 1,
                max_players: 20,
                level_type: "flat".into(),
                reduced_debug_info: false,
            });
            s.send(&cb::PluginMessage {
                channel: mako_mods::control::CHANNEL.into(),
                data: br#"{"v":1,"type":"disable","mods":["reconnect"]}"#.to_vec(),
            });
            s.send(&cb::Disconnect {
                reason: "{\"text\":\"Bye\"}".into(),
            });
            let _ = s.read();
            let _ = s.read();
        });
        let target = Target::parse(&format!("127.0.0.1:{port}"), "Tester").unwrap();
        let mut net = NetSession::connect(&target).unwrap();
        let mut world = World::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut seen_plugin = Vec::new();
        let mut disconnected = None;
        while disconnected.is_none() {
            assert!(std::time::Instant::now() < deadline);
            let changes = net.poll(&mut world).unwrap();
            seen_plugin.extend(changes.plugin);
            disconnected = changes.disconnected;
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(seen_plugin.len(), 1);
        assert_eq!(seen_plugin[0].0, mako_mods::control::CHANNEL);
        assert!(disconnected.unwrap().contains("Bye"));
        let _ = server.join();
    }
    #[test]
    fn closed_reason_finds_a_queued_kick_after_other_events() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(ServerEvent::ActionBar("x".into())).unwrap();
        tx.send(ServerEvent::Disconnected("Bot check failed".into()))
            .unwrap();
        assert_eq!(
            closed_reason(&rx, Duration::from_secs(1)).as_deref(),
            Some("Bot check failed")
        );
    }

    #[test]
    fn closed_reason_is_none_when_the_channel_ends_without_a_kick() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(ServerEvent::ActionBar("x".into())).unwrap();
        drop(tx);
        assert_eq!(closed_reason(&rx, Duration::from_secs(1)), None);
    }

    #[test]
    fn closed_reason_gives_up_after_the_wait() {
        let (_tx, rx) = std::sync::mpsc::channel::<ServerEvent>();
        let started = Instant::now();
        assert_eq!(closed_reason(&rx, Duration::from_millis(50)), None);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn closed_error_text_matches_the_disconnect_screen_format() {
        assert_eq!(
            closed_error(Some("Kicked".into())).to_string(),
            "disconnected: Kicked"
        );
        assert_eq!(
            closed_error(None).to_string(),
            "Connection closed by the server"
        );
    }

    #[test]
    fn a_failed_send_reports_the_kick_the_server_sent_first() {
        let (mut net, mut server) = Server::connect(7);
        server.send(&cb::Disconnect {
            reason: "{\"text\":\"Antibot check failed\"}".into(),
        });
        drop(server);
        let deadline = Instant::now() + Duration::from_secs(5);
        let error = loop {
            assert!(Instant::now() < deadline);
            if let Err(error) = net.send_respawn() {
                break error;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let text = error.to_string();
        assert!(text.starts_with("disconnected: "), "{text}");
        assert!(text.contains("Antibot check failed"), "{text}");
    }
}
