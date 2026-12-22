//! The ten packets a normal server never sends, against the real 1.21.11 game's own encoding of
//! them (`traces/1.21.11-debug-packets`, oracle scenario `1.21.11-debug-packets`).

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Debug;
use std::fs;
use std::path::Path;

use mako_protocol::packet::Packet;
use mako_protocol::v774::debug::clientbound::*;
use mako_protocol::v774::debug::{
    BeeData, DebugData, DebugGoal, DebugUpdate, EntityPath, PathNode, StructureInfo,
    StructurePiece, VillagerBrain,
};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn check<P: Packet + PartialEq + Debug>(
    fixtures: &mut BTreeMap<String, String>,
    name: &str,
    expected: P,
) -> Result {
    let hex = fixtures
        .remove(name)
        .ok_or_else(|| format!("missing {name}"))?;
    let body = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<std::result::Result<Vec<u8>, _>>()?;
    let mut reader = body.as_slice();
    let decoded = P::decode_body(&mut reader).map_err(|e| format!("{name}: {e}"))?;
    assert!(reader.is_empty(), "{name}: bytes left over");
    assert_eq!(decoded, expected, "{name}");
    let mut encoded = Vec::new();
    expected.encode_body(&mut encoded)?;
    assert_eq!(encoded, body, "{name}");
    Ok(())
}

fn pos(x: i32, y: i32, z: i32) -> BlockPos {
    BlockPos { x, y, z }
}

fn node(i: i32) -> PathNode {
    PathNode {
        x: i,
        y: -i,
        z: i * 3,
        walked_distance: 1.5,
        cost_malus: -1.0,
        closed: i % 2 == 0,
        node_type: 25,
        f: 7.25,
    }
}

fn values() -> Vec<(&'static str, DebugData)> {
    vec![
        (
            "1_bee",
            DebugData::Bee(BeeData {
                hive: Some(pos(1, 2, 3)),
                flower: None,
                travel_ticks: 200,
                blacklisted_hives: vec![pos(-5, 64, 9), pos(0, 0, 0)],
            }),
        ),
        (
            "2_brain",
            DebugData::VillagerBrain(Box::new(VillagerBrain {
                name: "Bob".into(),
                profession: "minecraft:farmer".into(),
                xp: 12,
                health: 19.5,
                max_health: 20.0,
                inventory: "2 bread".into(),
                wants_golem: true,
                anger_level: 3,
                activities: vec!["core".into(), "work".into()],
                behaviors: vec![],
                memories: vec!["home".into()],
                gossips: vec!["a".into(), "b".into(), "c".into()],
                pois: vec![pos(4, 5, 6)],
                potential_pois: vec![],
            })),
        ),
        (
            "3_breeze",
            DebugData::Breeze {
                attack_target: Some(77),
                jump_target: Some(pos(9, 9, 9)),
            },
        ),
        (
            "4_goals",
            DebugData::GoalSelectors(vec![
                DebugGoal {
                    priority: 2,
                    running: true,
                    name: "LookAtPlayerGoal".into(),
                },
                DebugGoal {
                    priority: 7,
                    running: false,
                    name: "FloatGoal".into(),
                },
            ]),
        ),
        (
            "5_path",
            DebugData::EntityPath(Box::new(EntityPath {
                reached: false,
                next_block_index: 4,
                block_pos: pos(10, 70, -10),
                nodes: vec![node(1), node(2)],
                target_nodes: vec![PathNode {
                    x: 3,
                    y: -3,
                    z: 9,
                    walked_distance: 0.0,
                    cost_malus: 0.0,
                    closed: false,
                    node_type: 0,
                    f: 0.0,
                }],
                open_set: vec![],
                closed_set: vec![node(4)],
                max_node_distance: 16.0,
            })),
        ),
        ("6_intersection", DebugData::EntityBlockIntersection(2)),
        (
            "7_hive",
            DebugData::BeeHive {
                block_type: 5,
                occupants: 3,
                honey_level: 5,
                sedated: true,
            },
        ),
        (
            "8_poi",
            DebugData::Poi {
                pos: pos(1, 1, 1),
                poi_type: 8,
                free_tickets: 1,
            },
        ),
        ("9_orientation", DebugData::RedstoneWireOrientation(11)),
        ("10_village", DebugData::VillageSection),
        ("11_raid", DebugData::Raid(vec![pos(1, 2, 3), pos(3, 2, 1)])),
        (
            "12_structure",
            DebugData::Structure(vec![StructureInfo {
                min: pos(0, 0, 0),
                max: pos(15, 15, 15),
                pieces: vec![
                    StructurePiece {
                        min: pos(0, 0, 0),
                        max: pos(7, 7, 7),
                        is_start: true,
                    },
                    StructurePiece {
                        min: pos(8, 8, 8),
                        max: pos(15, 15, 15),
                        is_start: false,
                    },
                ],
            }]),
        ),
        ("13_listener", DebugData::GameEventListener(8)),
        ("14_neighbor", DebugData::NeighborUpdate(pos(-1, -2, -3))),
        (
            "15_game_event",
            DebugData::GameEvent {
                event: 3,
                x: 1.5,
                y: -2.5,
                z: 1e9,
            },
        ),
    ]
}

#[test]
fn the_games_own_encoding_of_the_ten_rare_packets_round_trips() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-debug-packets/debug-fixtures.json");
    let mut f: BTreeMap<String, String> = serde_json::from_str(&fs::read_to_string(path)?)?;
    for (name, data) in values() {
        let subscription = data.subscription_type();
        let update = DebugUpdate {
            subscription,
            data: Some(data.clone()),
        };
        check(
            &mut f,
            &format!("event_{name}"),
            DebugEvent { subscription, data },
        )?;
        check(
            &mut f,
            &format!("entity_{name}"),
            DebugEntityValue {
                entity_id: 4242,
                update: update.clone(),
            },
        )?;
        check(
            &mut f,
            &format!("block_{name}"),
            DebugBlockValue {
                pos: pos(100, -20, -300),
                update: update.clone(),
            },
        )?;
        check(
            &mut f,
            &format!("chunk_{name}"),
            DebugChunkValue {
                chunk_x: -4,
                chunk_z: 9,
                update,
            },
        )?;
        check(
            &mut f,
            &format!("entity_{name}_empty"),
            DebugEntityValue {
                entity_id: 4242,
                update: DebugUpdate {
                    subscription,
                    data: None,
                },
            },
        )?;
    }
    let text = |s: &str| Nbt::String(s.into());
    check(
        &mut f,
        "tag_query",
        TagQuery {
            transaction_id: 5,
            nbt: Some(Nbt::Compound(vec![
                ("id".into(), text("minecraft:pig")),
                ("Age".into(), Nbt::Int(-5)),
            ])),
        },
    )?;
    check(
        &mut f,
        "tag_query_none",
        TagQuery {
            transaction_id: 6,
            nbt: None,
        },
    )?;
    check(
        &mut f,
        "test_status_size",
        TestInstanceBlockStatus {
            status: text("Passed"),
            size: Some([5, 6, 300]),
        },
    )?;
    check(
        &mut f,
        "test_status",
        TestInstanceBlockStatus {
            status: text("Passed"),
            size: None,
        },
    )?;
    check(
        &mut f,
        "game_test_highlight",
        GameTestHighlightPos {
            absolute: pos(1, 2, 3),
            relative: pos(-1, -2, -3),
        },
    )?;
    check(
        &mut f,
        "projectile_power",
        ProjectilePower {
            entity_id: 12,
            power: -0.125,
        },
    )?;
    check(
        &mut f,
        "custom_report_details",
        CustomReportDetails {
            details: vec![
                ("Server".into(), "mako test".into()),
                ("Map".into(), String::new()),
            ],
        },
    )?;
    check(
        &mut f,
        "debug_sample",
        DebugSample {
            samples: vec![1, 2, 3, i64::MAX],
            sample_type: 0,
        },
    )?;
    assert!(f.is_empty(), "unchecked fixtures: {:?}", f.keys());
    Ok(())
}
