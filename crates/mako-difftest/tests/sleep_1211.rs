//! A sleeper's movement packets against the real 1.21.11 client's
//! (`traces/1.21.11-survival-loop`, `21_bed_sleep` and `22_bed_leave`): the client keeps running
//! its physics in bed, falls onto the mattress, bounces once and reports its place every second.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::Path;

use mako_physics_v774::{
    BlockKind, BlockPhysics, CollisionWorld, Input, MovePacket, Player, Pose, collision,
};
use mako_protocol::Packet;
use serde_json::Value;

/// A stone floor under y 4 with a bed from (0, 4, 1) to its head at (0, 4, 2).
struct Room;

impl CollisionWorld for Room {
    fn block_physics(&self, x: i32, y: i32, z: i32) -> BlockPhysics {
        match (x, y, z) {
            (_, 3, _) => BlockPhysics::SOLID,
            (0, 4, 1 | 2) => BlockPhysics {
                kind: BlockKind::Bed,
                ..BlockPhysics::SOLID
            },
            _ => BlockPhysics::AIR,
        }
    }

    fn block_boxes(&self, x: i32, y: i32, z: i32, out: &mut Vec<mako_physics_v774::Aabb>) {
        collision::push_block_boxes(self.block_physics(x, y, z), x, y, z, out);
    }

    fn is_loaded(&self, _chunk_x: i32, _chunk_z: i32) -> bool {
        true
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .skip(1)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn encode(packet: MovePacket) -> (&'static str, String) {
    match packet {
        MovePacket::Pos(p) => ("move_player_pos", hex(&p.encode().unwrap())),
        MovePacket::PosRot(p) => ("move_player_pos_rot", hex(&p.encode().unwrap())),
        MovePacket::Rot(p) => ("move_player_rot", hex(&p.encode().unwrap())),
        MovePacket::StatusOnly(p) => ("move_player_status_only", hex(&p.encode().unwrap())),
    }
}

/// The movement packets of `name` from the tick after the bed click until `until`, as
/// (ticks after the click's tick, name, bytes).
fn recorded(name: &str, until: u64) -> Vec<(u64, String, String)> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-survival-loop")
        .join(format!("{name}.json"));
    let trace: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let traffic = trace["traffic"].as_array().unwrap();
    let start = traffic
        .iter()
        .position(|p| p["name"].as_str().unwrap().ends_with("use_item_on"))
        .unwrap();
    let click = traffic[start]["tick"].as_u64().unwrap();
    traffic[start..]
        .iter()
        .filter_map(|p| {
            let tick = p["tick"].as_u64().unwrap();
            let name = p["name"].as_str().unwrap().rsplit(':').next().unwrap();
            (p["dir"] == "serverbound" && name.starts_with("move_player") && tick < until).then(
                || {
                    let wire = p["wire"].as_str().unwrap();
                    (tick - click, name.to_string(), wire.to_string())
                },
            )
        })
        .collect()
}

fn ours(ticks: u64) -> Vec<(u64, String, String)> {
    let mut player = Player::new(0.5, 4.0, 0.5, 0.0, 47.0);
    for _ in 0..30 {
        player.tick(Input::default(), &Room);
    }
    player.lie_down([0, 4, 2]);
    let mut out = Vec::new();
    for tick in 1..=ticks {
        if let Some(packet) = player.tick(Input::default(), &Room).move_packet {
            let (name, wire) = encode(packet);
            out.push((tick, name.to_string(), wire));
        }
        assert_eq!(player.pose, Pose::Sleeping);
    }
    out
}

#[test]
fn a_night_in_bed_sends_what_the_real_client_sends() {
    assert_eq!(ours(99), recorded("21_bed_sleep", 110));
}

#[test]
fn a_short_lie_down_sends_what_the_real_client_sends() {
    assert_eq!(ours(39), recorded("22_bed_leave", 50));
}

/// Beds facing north, east and west: the client looks the same way in all of them.
#[test]
fn a_sleeper_looks_south_in_any_bed() {
    for (name, head) in [
        ("40_bed_north", [0, 4, 1]),
        ("41_bed_east", [1, 4, 1]),
        ("42_bed_west", [-1, 4, 1]),
    ] {
        let mut player = Player::new(0.5, 4.0, 0.5, 0.0, 47.0);
        for _ in 0..30 {
            player.tick(Input::default(), &Room);
        }
        player.lie_down(head);
        let (_, packet, wire) = recorded(name, 110).remove(0);
        // Position (the mattress of this bed is not in `Room`: the fall is the same) and look.
        let ours = player.tick(Input::default(), &Room).move_packet.map(encode);
        assert_eq!(ours, Some(("move_player_pos_rot", wire)), "{name} {packet}");
    }
}
