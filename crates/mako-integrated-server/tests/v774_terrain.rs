#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use mako_integrated_server::v774::{
    HostConfig, LocalConnection, LocalServer, SavesV774, ServerConfig, TcpHost, TerrainBlocks,
    TerrainWorld, WorldTypeV774,
};
use mako_integrated_server::{GameMode, now_ms};
use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::chunk::ChunkData;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_protocol::v774::{ConnectOptions, PlayEvent, connect};
use mako_world_v774::{AIR, BlockRegistry, Dimension, ItemRegistry, World};

const WAIT: Duration = Duration::from_secs(20);
const SEED: i64 = 774;

const BLOCKS_REPORT: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:stone": {"states": [{"id": 1, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 2, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 3, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 4, "default": true}]},
    "minecraft:sand": {"states": [{"id": 12, "default": true}]},
    "minecraft:gravel": {"states": [{"id": 13, "default": true}]},
    "minecraft:water": {"states": [{"id": 90, "default": true, "properties": {"level": "0"}}]},
    "minecraft:oak_log": {"states": [{"id": 100, "default": true, "properties": {"axis": "y"}}]},
    "minecraft:oak_leaves": {"states": [{"id": 101, "default": true, "properties": {"persistent": "false", "waterlogged": "false"}}]},
    "minecraft:coal_ore": {"states": [{"id": 110, "default": true}]},
    "minecraft:iron_ore": {"states": [{"id": 111, "default": true}]}
}"#;

const ITEMS_REPORT: &[u8] = br#"{
    "minecraft:stone": {"components": {"minecraft:item_name": {"translate": "block.minecraft.stone"}}},
    "minecraft:dirt": {"components": {"minecraft:item_name": {"translate": "block.minecraft.dirt"}}}
}"#;

fn registries() -> (Arc<BlockRegistry>, Arc<ItemRegistry>) {
    (
        Arc::new(BlockRegistry::from_blocks_report(BLOCKS_REPORT).unwrap()),
        Arc::new(ItemRegistry::from_items_report(ITEMS_REPORT).unwrap()),
    )
}

fn terrain_blocks() -> TerrainBlocks {
    TerrainBlocks::from_registry(&registries().0)
}

fn reference() -> TerrainWorld {
    TerrainWorld::new(Dimension::OVERWORLD, terrain_blocks(), SEED)
}

fn host_generated() -> TcpHost {
    let server =
        LocalServer::spawn_generated(ServerConfig::default(), terrain_blocks(), SEED).unwrap();
    TcpHost::start(server, HostConfig::localhost(0)).unwrap()
}

struct TestClient {
    world: World,
    spawn: play_cb::SyncPosition,
    flat: bool,
    chunks: usize,
}

fn join(play: &mut mako_protocol::v774::PlaySession, options: &ConnectOptions) -> TestClient {
    let mut world = None;
    let mut spawn = None;
    let mut flat = true;
    let mut chunks = 0;
    let expected = (2 * ServerConfig::default().view_distance + 1).pow(2) as usize;
    let deadline = Instant::now() + WAIT;
    while spawn.is_none() || chunks < expected {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the spawn and chunks"
        );
        match play.next_event(options).unwrap() {
            PlayEvent::Joined(login) => {
                flat = login.spawn.flat;
                let dimension = play
                    .configured()
                    .dimension_info(login.spawn.dimension_type)
                    .and_then(|(min_y, height)| Dimension::from_min_y_height(min_y, height))
                    .unwrap();
                world = Some(World::new(dimension));
            }
            PlayEvent::Position(sync) => spawn = Some(sync),
            PlayEvent::Chunk(chunk) => {
                chunks += 1;
                if let Some(world) = &mut world {
                    world.load_chunk(&chunk).unwrap();
                }
            }
            _ => {}
        }
    }
    TestClient {
        world: world.unwrap(),
        spawn: spawn.unwrap(),
        flat,
        chunks,
    }
}

#[test]
fn a_generated_world_streams_over_tcp_and_matches_the_generator() {
    let host = host_generated();
    let addr = host.local_addr();
    let options = ConnectOptions::default();
    let configured = connect(
        &addr.ip().to_string(),
        addr.port(),
        "Explorer",
        12,
        None,
        &options,
    )
    .unwrap();
    let mut play = configured.play().unwrap();
    let client = join(&mut play, &options);
    assert_eq!(client.chunks, 17 * 17);
    assert!(!client.flat, "a generated world is not a flat world");

    let mut reference = reference();
    let bedrock = terrain_blocks().bedrock;
    for &(x, z) in &[(0, 0), (5, -9), (-33, 41), (100, 100), (-128, 7)] {
        let height = reference.height_at(x, z);
        let expected_surface = reference.block(x, height, z).unwrap();
        assert_eq!(
            client.world.block(x, height, z),
            Some(expected_surface),
            "surface block at {x},{z}"
        );
        assert_eq!(
            client.world.block(x, Dimension::OVERWORLD.min_y, z),
            Some(bedrock),
            "bedrock floor at {x},{z}"
        );
        assert_ne!(expected_surface, AIR, "the surface is never air at {x},{z}");
    }
    let spawn_y = client.spawn.position[1];
    let ground = reference.height_at(0, 0);
    assert!(
        spawn_y >= f64::from(ground),
        "the player spawns at or above the ground: {spawn_y} vs {ground}"
    );
    host.stop().unwrap();
}

#[test]
fn generated_terrain_and_edits_survive_a_restart() {
    let temp = tempfile::tempdir().unwrap();
    let saves = SavesV774::new(Some(temp.path().join("saves-1.21.11")));
    let (folder, meta) = saves
        .create(
            "Generated",
            SEED,
            GameMode::Creative,
            WorldTypeV774::Generated,
            now_ms(),
        )
        .unwrap();
    assert_eq!(meta.world_type, WorldTypeV774::Generated);

    // A new save is made with the current generator.
    let mut reference = TerrainWorld::current(Dimension::OVERWORLD, &registries().0, SEED);
    let height = reference.height_at(0, 0);
    let surface = reference.block(0, height, 0).unwrap();
    let stone = terrain_blocks().stone;
    let placed = mako_protocol::v774::play::BlockPos {
        x: 2,
        y: height + 1,
        z: 0,
    };

    {
        let (blocks, items) = registries();
        let target = saves.open_locked(&folder, blocks.clone(), items).unwrap();
        let flat = mako_integrated_server::v774::FlatBlocks::from_registry(&blocks);
        let server = LocalServer::spawn_saved(ServerConfig::default(), flat, target).unwrap();
        let connection = server.connect().unwrap();
        fn send<P: Packet>(connection: &LocalConnection, packet: &P) {
            connection.send(packet.encode().unwrap()).unwrap();
        }
        send(
            &connection,
            &mako_protocol::packet::Handshake {
                protocol_version: mako_protocol::v774::PROTOCOL,
                server_address: "localhost".into(),
                server_port: 25565,
                next_state: mako_protocol::packet::NextState::Login,
            },
        );
        send(
            &connection,
            &mako_protocol::v774::login::LoginStart {
                name: "Builder".into(),
                uuid: 1,
            },
        );
        use mako_protocol::v774::configuration::clientbound as cfg_cb;
        use mako_protocol::v774::configuration::serverbound as cfg_sb;
        let mut chunks = 0;
        loop {
            let payload = connection.recv_timeout(WAIT).unwrap();
            match packet_id(&payload).unwrap() {
                id if id == mako_protocol::v774::login::LoginSuccess::ID => {
                    send(&connection, &mako_protocol::v774::login::LoginAcknowledged);
                }
                id if id == cfg_cb::KnownPacks::ID => {
                    send(&connection, &cfg_sb::ClientInformation::default());
                    send(&connection, &cfg_sb::KnownPacks { packs: Vec::new() });
                }
                id if id == cfg_cb::FinishConfiguration::ID => {
                    send(&connection, &cfg_sb::AcknowledgeFinishConfiguration);
                }
                id if id == ChunkData::ID => chunks += 1,
                id if id == play_cb::ChunkBatchFinished::ID => break,
                _ => {}
            }
        }
        assert_eq!(chunks, 17 * 17);
        assert_eq!(
            server.block(0, height, 0).unwrap(),
            Some(surface),
            "the generated terrain matches the generator"
        );
        server.set_block(placed, stone).unwrap();
        assert_eq!(
            server.block(placed.x, placed.y, placed.z).unwrap(),
            Some(stone)
        );
        server.shutdown().unwrap();
    }

    let (blocks, items) = registries();
    let target = saves.open_locked(&folder, blocks.clone(), items).unwrap();
    let flat = mako_integrated_server::v774::FlatBlocks::from_registry(&blocks);
    let server = LocalServer::spawn_saved(ServerConfig::default(), flat, target).unwrap();
    assert_eq!(
        server.block(placed.x, placed.y, placed.z).unwrap(),
        Some(stone),
        "the edit round-trips through chunks.bin by state name"
    );
    assert_eq!(
        server.block(0, height, 0).unwrap(),
        Some(surface),
        "unedited terrain still matches the generator"
    );
    for &(x, z) in &[(8, 8), (-64, 32)] {
        let h = reference.height_at(x, z);
        assert_eq!(
            server.block(x, h, z).unwrap(),
            reference.block(x, h, z),
            "untouched columns regenerate identically at {x},{z}"
        );
    }
    server.shutdown().unwrap();
}
