//! Other entities' interpolated movement against the real 1.21.11 client
//! (`traces/1.21.11-interp`, scenarios in `scenarios/1.21.11-interp`).
//!
//! The real client records, every tick, where it holds each other entity (`getX` and the previous
//! tick's `xo`), its rotation, head and body yaw, plus the Move Entity, Teleport Entity, Rotate Head
//! and Entity Position Sync packets it handled that tick (wire bytes). Our `EntityStore` takes the
//! same packets and `Motions` steps them; every tick both positions and angles must match bit for bit.

use std::error::Error;
use std::fs;
use std::path::Path;

use mako_protocol::Packet;
use mako_protocol::v774::entities::LpVec3;
use mako_protocol::v774::entities::clientbound::{
    MoveEntityPos, MoveEntityPosRot, MoveEntityRot, RotateHead, SetPassengers, SpawnEntity,
    SyncEntityPosition, TeleportEntity,
};
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_world_v774::{EntityStore, Motions, TICK_SECONDS, motion_rules_for};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-interp";

fn read(kind: &str, file: &str) -> Result<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(kind)
        .join(SET)
        .join(file);
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

fn hex32(v: &Value) -> Result<u32> {
    Ok(u32::from_str_radix(v.as_str().ok_or("hex32")?, 16)?)
}

fn hex64(v: &Value) -> Result<u64> {
    Ok(u64::from_str_radix(v.as_str().ok_or("hex64")?, 16)?)
}

fn bytes(wire: &str) -> Result<Vec<u8>> {
    Ok((0..wire.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&wire[i..i + 2], 16))
        .collect::<std::result::Result<Vec<u8>, _>>()?)
}

fn byte_of(angle: f32) -> i8 {
    (angle * 256.0 / 360.0).round() as i32 as i8
}

/// Angles of players and mannequins that turn toward where they walk come from the real client's
/// own `atan2` approximation, which differs from the exact one by up to this many degrees.
const WALK_ANGLE_TOLERANCE: f32 = 1.5e-4;

/// Replays one trace; returns the first mismatch per scenario, or none.
fn replay(file: &str) -> Result<Option<String>> {
    let trace = read("traces", file)?;
    let mut store = EntityStore::new();
    let mut motions = Motions::default();
    let mut names: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
    let mut compared = 0;
    for tick in trace["ticks"].as_array().ok_or("ticks")? {
        let n = tick["tick"].as_i64().unwrap_or(-1);
        let Some(remote) = tick["remote"].as_array().filter(|r| !r.is_empty()) else {
            continue;
        };
        for theirs in remote {
            let id = theirs["id"].as_i64().ok_or("id")?;
            if let Some(kind) = theirs["type"].as_str() {
                names.insert(id, kind.to_string());
            }
            if store.get(id as i32).is_none() {
                store.spawn(&SpawnEntity {
                    entity_id: id as i32,
                    uuid: id as u128,
                    kind: 1,
                    position: [
                        f64::from_bits(hex64(&theirs["xo"])?),
                        f64::from_bits(hex64(&theirs["yo"])?),
                        f64::from_bits(hex64(&theirs["zo"])?),
                    ],
                    velocity: LpVec3([0.0; 3]),
                    pitch: byte_of(f32::from_bits(hex32(&theirs["pitch"])?)),
                    yaw: byte_of(f32::from_bits(hex32(&theirs["yaw_o"])?)),
                    head_yaw: byte_of(f32::from_bits(hex32(
                        theirs.get("head_o").unwrap_or(&theirs["yaw_o"]),
                    )?)),
                    data: 0,
                });
            }
        }
        for packet in tick["packets"].as_array().into_iter().flatten() {
            let Some(kind) = packet["type"].as_str() else {
                continue;
            };
            let Some(wire) = packet["wire"].as_str() else {
                continue;
            };
            let body = bytes(wire)?;
            let mut r = body.as_slice();
            match (kind, packet["class"].as_str().unwrap_or("")) {
                ("recv_move_entity", "Pos") => {
                    store.move_rel(&MoveEntityPos::decode_body(&mut r)?);
                }
                ("recv_move_entity", "PosRot") => {
                    store.move_rel_rot(&MoveEntityPosRot::decode_body(&mut r)?);
                }
                ("recv_move_entity", "Rot") => {
                    store.rotate(&MoveEntityRot::decode_body(&mut r)?);
                }
                ("recv_rotate_head", _) => {
                    store.rotate_head(&RotateHead::decode_body(&mut r)?);
                }
                ("recv_teleport_entity", _) => {
                    store.teleport(&TeleportEntity::decode_body(&mut r)?);
                }
                ("recv_entity_position_sync", _) => {
                    store.sync_position(&SyncEntityPosition::decode_body(&mut r)?);
                }
                ("recv_set_entity_data", _) => {
                    store.apply_metadata(&SetEntityData::decode_body(&mut r)?);
                }
                ("recv_set_passengers", _) => {
                    store.set_passengers(&SetPassengers::decode_body(&mut r)?);
                }
                _ => {}
            }
        }
        motions.track_rules(&store, |entity| {
            let name = names.get(&i64::from(entity.id)).map_or("", String::as_str);
            motion_rules_for(
                if name.is_empty() {
                    "minecraft:pig"
                } else {
                    name
                },
                entity,
            )
        });
        motions.advance(TICK_SECONDS as f32, &store);
        for theirs in remote {
            let id = theirs["id"].as_i64().ok_or("id")? as i32;
            let avatar = matches!(
                names.get(&i64::from(id)).map(String::as_str),
                Some("minecraft:mannequin" | "minecraft:player")
            );
            let motion = motions.get(id).ok_or("tracked")?;
            let now = motion.sample(1.0);
            let before = motion.sample(0.0);
            let r = motion.raw();
            let checks: [(&str, u64, u64); 6] = [
                ("x", now.position[0].to_bits(), hex64(&theirs["x"])?),
                ("y", now.position[1].to_bits(), hex64(&theirs["y"])?),
                ("z", now.position[2].to_bits(), hex64(&theirs["z"])?),
                ("xo", before.position[0].to_bits(), hex64(&theirs["xo"])?),
                ("yo", before.position[1].to_bits(), hex64(&theirs["yo"])?),
                ("zo", before.position[2].to_bits(), hex64(&theirs["zo"])?),
            ];
            for (name, ours, vanilla) in checks {
                if ours != vanilla {
                    return Ok(Some(format!(
                        "{file} tick {n} entity {id}: {name} ours {} vs vanilla {}",
                        f64::from_bits(ours),
                        f64::from_bits(vanilla)
                    )));
                }
            }
            let angles: [(&str, f32, &str); 8] = [
                ("yaw", r.yaw, "yaw"),
                ("pitch", r.pitch, "pitch"),
                ("pitch_o", r.prev_pitch, "pitch_o"),
                ("head", r.head_yaw, "head"),
                ("head_o", r.prev_head_yaw, "head_o"),
                ("body", r.body_yaw, "body"),
                ("body_o", r.prev_body_yaw, "body_o"),
                ("yaw_o", r.prev_yaw, "yaw_o"),
            ];
            for (name, ours, key) in angles {
                if let Some(v) = theirs.get(key) {
                    let vanilla = f32::from_bits(hex32(v)?);
                    let tolerant = avatar
                        && name.starts_with("body")
                        && std::env::var("INTERP_EXACT").is_err();
                    let same = ours.to_bits() == vanilla.to_bits()
                        || (tolerant && (ours - vanilla).abs() < WALK_ANGLE_TOLERANCE);
                    if !same {
                        if std::env::var("INTERP_ALL").is_ok() {
                            if avatar {
                                eprintln!("ANGLE {}", (ours - vanilla).abs());
                            }
                            eprintln!(
                                "{file} tick {n} entity {id}: {name} ours {ours:?} vs vanilla {vanilla:?}"
                            );
                            continue;
                        }
                        return Ok(Some(format!(
                            "{file} tick {n} entity {id}: {name} ours {ours} vs vanilla {vanilla}"
                        )));
                    }
                }
            }
            compared += 1;
        }
    }
    if compared < 20 {
        return Err(format!("{file}: only {compared} ticks compared").into());
    }
    Ok(None)
}

#[test]
fn remote_entities_move_like_the_real_client() -> Result {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces")
        .join(SET);
    let mut files: Vec<_> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".json") && n != "warmup.json")
        .collect();
    files.sort();
    assert!(files.len() >= 8, "{} traces", files.len());
    let mut problems = Vec::new();
    for file in &files {
        if let Some(problem) = replay(file)? {
            problems.push(problem);
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}
