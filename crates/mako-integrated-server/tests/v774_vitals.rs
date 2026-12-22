#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use mako_integrated_server::v774::{
    FlatBlocks, LocalConnection, LocalServer, SavesV774, ServerConfig, WorldTypeV774,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_protocol::packet::{Handshake, NextState, Packet, packet_id};
use mako_protocol::v774::PROTOCOL;
use mako_protocol::v774::chunk::ChunkData;
use mako_protocol::v774::configuration::clientbound as cfg_cb;
use mako_protocol::v774::configuration::serverbound as cfg_sb;
use mako_protocol::v774::entities::serverbound::PlayerAction;
use mako_protocol::v774::hud::clientbound::DamageEvent;
use mako_protocol::v774::login::{LoginAcknowledged, LoginStart, LoginSuccess};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::play::serverbound as play_sb;
use mako_world_v774::{AIR, BlockRegistry, Dimension, ItemRegistry, World};

const WAIT: Duration = Duration::from_secs(10);
const UUID: u128 = 42;

const BLOCKS_REPORT: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:stone": {"states": [{"id": 1, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 2, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 3, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 4, "default": true}]},
    "minecraft:ladder": {"states": [
        {"id": 5, "default": true, "properties": {"facing": "north", "waterlogged": "false"}},
        {"id": 6, "properties": {"facing": "east", "waterlogged": "false"}}
    ]},
    "minecraft:water": {"states": [{"id": 7, "default": true, "properties": {"level": "0"}}]}
}"#;

const ITEMS_REPORT: &[u8] = br#"{
    "minecraft:stone": {"components": {"minecraft:item_name": {"translate": "block.minecraft.stone"}}},
    "minecraft:dirt": {"components": {"minecraft:item_name": {"translate": "block.minecraft.dirt"}}},
    "minecraft:ladder": {"components": {"minecraft:item_name": {"translate": "block.minecraft.ladder"}}}
}"#;

fn registries() -> (Arc<BlockRegistry>, Arc<ItemRegistry>) {
    (
        Arc::new(BlockRegistry::from_blocks_report(BLOCKS_REPORT).unwrap()),
        Arc::new(ItemRegistry::from_items_report(ITEMS_REPORT).unwrap()),
    )
}

fn create_world(dir: &std::path::Path, mode: GameMode) -> (SavesV774, String) {
    let saves = SavesV774::new(Some(dir.join("saves-1.21.11")));
    let (folder, _) = saves
        .create("Test", 0, mode, WorldTypeV774::Flat, now_ms())
        .unwrap();
    (saves, folder)
}

fn open_server(saves: &SavesV774, folder: &str) -> LocalServer {
    let (blocks, items) = registries();
    let target = saves.open_locked(folder, blocks.clone(), items).unwrap();
    let config = ServerConfig::default();
    let flat = FlatBlocks::from_registry(&blocks);
    LocalServer::spawn_saved(config, flat, target).unwrap()
}

struct Client {
    connection: LocalConnection,
    world: World,
    health: Option<play_cb::SetHealth>,
    hurts: usize,
    spawn: Option<play_cb::SyncPosition>,
}

impl Client {
    fn send(&self, packet: &impl Packet) {
        self.connection.send(packet.encode().unwrap()).unwrap();
    }

    fn next(&self) -> Vec<u8> {
        self.connection.recv_timeout(WAIT).unwrap()
    }

    fn expect<P: Packet>(&self) -> P {
        P::decode(&self.next()).unwrap()
    }

    fn note(&mut self, payload: &[u8]) -> bool {
        match packet_id(payload).unwrap() {
            play_cb::SetHealth::ID => {
                self.health = Some(play_cb::SetHealth::decode(payload).unwrap());
            }
            DamageEvent::ID => self.hurts += 1,
            _ => return false,
        }
        true
    }

    fn connect(server: &LocalServer, name: &str) -> Self {
        let connection = server.connect().unwrap();
        let mut client = Self {
            connection,
            world: World::new(Dimension::OVERWORLD),
            health: None,
            hurts: 0,
            spawn: None,
        };
        client.send(&Handshake {
            protocol_version: PROTOCOL,
            server_address: "localhost".into(),
            server_port: 25565,
            next_state: NextState::Login,
        });
        client.send(&LoginStart {
            name: name.into(),
            uuid: UUID,
        });
        let success: LoginSuccess = client.expect();
        assert_eq!(success.name, name);
        client.send(&LoginAcknowledged);
        client.configure();
        client.play_entry();
        client
    }

    fn configure(&mut self) {
        loop {
            let payload = self.next();
            match packet_id(&payload).unwrap() {
                cfg_cb::PluginMessage::ID | cfg_cb::FeatureFlags::ID => {}
                cfg_cb::KnownPacks::ID => {
                    self.send(&cfg_sb::ClientInformation::default());
                    self.send(&cfg_sb::KnownPacks { packs: Vec::new() });
                }
                cfg_cb::RegistryData::ID | cfg_cb::UpdateTags::ID => {}
                cfg_cb::FinishConfiguration::ID => {
                    self.send(&cfg_sb::AcknowledgeFinishConfiguration);
                    break;
                }
                other => panic!("unexpected configuration packet {other:#04x}"),
            }
        }
    }

    fn play_entry(&mut self) {
        let login: play_cb::Login = self.expect();
        assert_eq!(login.spawn.dimension, "minecraft:overworld");
        let mut positioned = false;
        loop {
            let payload = self.next();
            self.note(&payload);
            match packet_id(&payload).unwrap() {
                play_cb::SyncPosition::ID => {
                    let sync = play_cb::SyncPosition::decode(&payload).unwrap();
                    self.spawn = Some(sync);
                    self.send(&play_sb::ConfirmTeleport {
                        teleport_id: sync.teleport_id,
                    });
                    positioned = true;
                }
                ChunkData::ID => {
                    self.world
                        .load_chunk(&ChunkData::decode(&payload).unwrap())
                        .unwrap();
                }
                play_cb::ChunkBatchFinished::ID => {
                    self.send(&play_sb::ChunkBatchReceived {
                        chunks_per_tick: 10.0,
                    });
                    break;
                }
                _ => {}
            }
        }
        assert!(positioned);
    }

    fn move_to(&self, x: f64, y: f64, z: f64, on_ground: bool) {
        self.send(&play_sb::MovePlayerPos {
            x,
            y,
            z,
            flags: u8::from(on_ground),
        });
    }

    fn fall(&self, from_y: f64, ground_y: f64, step: f64) {
        self.move_to(0.5, from_y, 0.5, false);
        let mut y = from_y;
        while y > ground_y {
            y = (y - step).max(ground_y);
            self.move_to(0.5, y, 0.5, false);
        }
        self.move_to(0.5, ground_y, 0.5, true);
    }

    fn pump_until_health(&mut self) -> play_cb::SetHealth {
        loop {
            let payload = self.next();
            self.note(&payload);
            if packet_id(&payload).unwrap() == play_cb::SetHealth::ID {
                return self.health.unwrap();
            }
        }
    }

    fn pump_until_respawn(&mut self) {
        loop {
            let payload = self.next();
            self.note(&payload);
            if packet_id(&payload).unwrap() == play_cb::Respawn::ID {
                return;
            }
        }
    }

    fn drain_rest_of_spawn(&mut self) {
        loop {
            let payload = self.next();
            self.note(&payload);
            match packet_id(&payload).unwrap() {
                play_cb::SyncPosition::ID => {
                    let sync = play_cb::SyncPosition::decode(&payload).unwrap();
                    self.spawn = Some(sync);
                    self.send(&play_sb::ConfirmTeleport {
                        teleport_id: sync.teleport_id,
                    });
                }
                ChunkData::ID => {
                    self.world
                        .load_chunk(&ChunkData::decode(&payload).unwrap())
                        .unwrap();
                }
                play_cb::ChunkBatchFinished::ID => {
                    self.send(&play_sb::ChunkBatchReceived {
                        chunks_per_tick: 10.0,
                    });
                    break;
                }
                _ => {}
            }
        }
    }
}

#[test]
fn a_survival_world_reports_vitals_on_join() {
    let temp = tempfile::tempdir().unwrap();
    let (saves, folder) = create_world(temp.path(), GameMode::Survival);
    let server = open_server(&saves, &folder);
    let client = Client::connect(&server, "Survivor");
    let health = client.health.expect("health on join");
    assert_eq!(health.health, 20.0);
    assert_eq!(health.food, 20);
    assert_eq!(health.saturation, 5.0);
    let spawn = client.spawn.unwrap();
    assert_eq!(spawn.position, [0.5, -60.0, 0.5]);
    server.shutdown().unwrap();
}

#[test]
fn falling_in_survival_damages_and_reports() {
    let temp = tempfile::tempdir().unwrap();
    let (saves, folder) = create_world(temp.path(), GameMode::Survival);
    let server = open_server(&saves, &folder);
    let mut client = Client::connect(&server, "Faller");
    client.fall(-50.0, -60.0, 1.0);
    let health = client.pump_until_health();
    assert_eq!(health.health, 13.0, "ten blocks cost seven damage");
    assert!(client.hurts >= 1);
    server.shutdown().unwrap();
}

#[test]
fn death_and_respawn_reset_the_survivor() {
    let temp = tempfile::tempdir().unwrap();
    let (saves, folder) = create_world(temp.path(), GameMode::Survival);
    let server = open_server(&saves, &folder);
    let mut client = Client::connect(&server, "Doomed");
    client.fall(-30.0, -60.0, 1.5);
    let health = client.pump_until_health();
    assert_eq!(health.health, 0.0);
    client.send(&play_sb::ClientCommand { action: 0 });
    client.pump_until_respawn();
    client.drain_rest_of_spawn();
    let health = client.health.unwrap();
    assert_eq!(health.health, 20.0);
    assert_eq!(health.food, 20);
    assert_eq!(health.saturation, 5.0);
    let spawn = client.spawn.unwrap();
    assert_eq!(spawn.position, [0.5, -60.0, 0.5]);
    assert_eq!(client.world.len(), 17 * 17);
    server.shutdown().unwrap();
}

#[test]
fn edits_vitals_and_position_survive_a_restart() {
    let temp = tempfile::tempdir().unwrap();
    let (saves, folder) = create_world(temp.path(), GameMode::Survival);
    {
        let server = open_server(&saves, &folder);
        let mut client = Client::connect(&server, "Builder");
        client.move_to(0.5, -60.0, 0.5, true);
        let dig = |status, sequence| PlayerAction {
            status,
            location: BlockPos { x: 1, y: -61, z: 1 },
            face: 1,
            sequence,
        };
        client.send(&dig(0, 5));
        // Survival grass needs most of its 18 ticks between START and STOP.
        std::thread::sleep(Duration::from_millis(1500));
        client.send(&dig(2, 6));
        client.fall(-50.0, -60.0, 1.0);
        let health = client.pump_until_health();
        assert_eq!(health.health, 13.0);
        client.move_to(10.5, -60.0, 3.5, true);
        drop(client);
        server.shutdown().unwrap();
    }
    let server = open_server(&saves, &folder);
    let client = Client::connect(&server, "Builder");
    assert_eq!(
        client.world.block(1, -61, 1),
        Some(AIR),
        "the dug block stays gone"
    );
    assert_eq!(
        client.world.block(2, -61, 1),
        Some(FlatBlocks::from_registry(&registries().0).grass)
    );
    let health = client.health.expect("restored vitals");
    assert_eq!(health.health, 13.0);
    assert_eq!(health.food, 20);
    let spawn = client.spawn.unwrap();
    assert_eq!(spawn.position, [10.5, -60.0, 3.5], "position restored");
    server.shutdown().unwrap();
}

#[test]
fn a_variant_block_state_survives_a_restart() {
    let temp = tempfile::tempdir().unwrap();
    let (saves, folder) = create_world(temp.path(), GameMode::Creative);
    {
        let server = open_server(&saves, &folder);
        let mut client = Client::connect(&server, "Ladderer");
        let pos = BlockPos { x: 4, y: -60, z: 4 };
        server.set_block(pos, 6).unwrap();
        loop {
            let payload = client.next();
            client.note(&payload);
            if packet_id(&payload).unwrap() == play_cb::BlockUpdate::ID {
                let update = play_cb::BlockUpdate::decode(&payload).unwrap();
                if update.location == pos && update.block_state == 6 {
                    break;
                }
            }
        }
        drop(client);
        server.shutdown().unwrap();
    }
    let server = open_server(&saves, &folder);
    let client = Client::connect(&server, "Ladderer");
    assert_eq!(
        client.world.block(4, -60, 4),
        Some(6),
        "ladder[facing=east] round-trips by name"
    );
    server.shutdown().unwrap();
}

#[test]
fn creative_worlds_have_no_vitals() {
    let temp = tempfile::tempdir().unwrap();
    let (saves, folder) = create_world(temp.path(), GameMode::Creative);
    let server = open_server(&saves, &folder);
    let client = Client::connect(&server, "Creative");
    assert!(client.health.is_none());
    client.fall(-30.0, -60.0, 1.5);
    assert!(
        client
            .connection
            .recv_timeout(Duration::from_millis(300))
            .is_err(),
        "no damage packets in creative"
    );
    assert!(client.health.is_none());
    server.shutdown().unwrap();
}
