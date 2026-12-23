use std::fs;
use std::path::Path;

use mako_client_v774::v774_player::TickClock;
use serde_json::Value;

fn frames(name: &str) -> Vec<Vec<Value>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-stall")
        .join(format!("{name}.json"));
    let trace: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let ticks = &trace["ticks"].as_array().unwrap()[1..];
    ticks
        .chunk_by(|a, b| a["frame"] == b["frame"])
        .map(<[Value]>::to_vec)
        .collect()
}

fn class(packet: &Value) -> &str {
    packet["class"]
        .as_str()
        .or_else(|| packet["type"].as_str())
        .unwrap()
}

#[test]
fn the_tick_after_a_stall_count_matches_the_real_client() {
    for (name, stall) in [
        ("stall_200", 0.2),
        ("stall_500", 0.5),
        ("stall_3000", 3.0),
        ("stall_teleport", 0.5),
    ] {
        let frames = frames(name);
        let at = frames
            .iter()
            .position(|frame| frame.iter().any(|tick| tick["tick"] == 20))
            .unwrap();
        let before = frames[at][0]["partial_tick"].as_f64().unwrap();
        let mut clock = TickClock::default();
        clock.advance(before as f32 * 0.05);
        let owed = clock.advance(stall);
        assert_eq!(frames[at + 1].len(), owed as usize, "{name}");
        assert_eq!(frames[at + 2].len(), 1, "{name}: no backlog");
    }
}

#[test]
fn every_caught_up_tick_moves_once_and_ends() {
    for name in ["stall_200", "stall_500", "stall_3000", "slow_frames"] {
        for tick in frames(name).concat() {
            let packets = tick["packets"].as_array().unwrap();
            let sent: Vec<&str> = packets.iter().map(class).collect();
            assert_eq!(
                sent.last(),
                Some(&"ServerboundClientTickEndPacket"),
                "{name} tick {}",
                tick["tick"]
            );
            let moves = sent
                .iter()
                .filter(|kind| kind.starts_with("position") || **kind == "ground")
                .count();
            assert_eq!(moves, 1, "{name} tick {}", tick["tick"]);
        }
    }
}

#[test]
fn the_real_client_handles_queued_packets_before_the_caught_up_ticks() {
    let frames = frames("stall_teleport");
    let caught_up = frames.iter().find(|frame| frame.len() == 10).unwrap();
    let first = caught_up[0]["packets"].as_array().unwrap();
    assert_eq!(class(&first[0]), "ServerboundAcceptTeleportationPacket");
    assert_eq!(class(&first[1]), "position_look");
}
