use std::error::Error;
use std::fs;
use std::path::Path;

use mako_client_v774::v774_player::TickClock;
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

fn frames(name: &str) -> Result<Vec<Vec<Value>>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-stall")
        .join(format!("{name}.json"));
    let trace: Value = serde_json::from_slice(&fs::read(path)?)?;
    let ticks = trace["ticks"].as_array().ok_or("a trace without ticks")?;
    Ok(ticks[1..]
        .chunk_by(|a, b| a["frame"] == b["frame"])
        .map(<[Value]>::to_vec)
        .collect())
}

fn packets(tick: &Value) -> Vec<&str> {
    tick["packets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|packet| packet["class"].as_str().or_else(|| packet["type"].as_str()))
        .collect()
}

#[test]
fn the_tick_count_after_a_stall_matches_the_real_client() -> Result {
    for (name, stall) in [
        ("stall_200", 0.2),
        ("stall_500", 0.5),
        ("stall_3000", 3.0),
        ("stall_teleport", 0.5),
    ] {
        let frames = frames(name)?;
        let at = frames
            .iter()
            .position(|frame| frame.iter().any(|tick| tick["tick"] == 20))
            .ok_or("no stalled tick")?;
        let before = frames[at][0]["partial_tick"]
            .as_f64()
            .ok_or("no partial tick")?;
        let mut clock = TickClock::default();
        clock.advance(before as f32 * 0.05);
        let owed = clock.advance(stall);
        assert_eq!(frames[at + 1].len(), owed as usize, "{name}");
        assert_eq!(frames[at + 2].len(), 1, "{name}: no backlog");
    }
    Ok(())
}

#[test]
fn every_caught_up_tick_moves_once_and_ends() -> Result {
    for name in ["stall_200", "stall_500", "stall_3000", "slow_frames"] {
        for tick in frames(name)?.concat() {
            let sent = packets(&tick);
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
    Ok(())
}

#[test]
fn queued_packets_are_handled_before_the_caught_up_ticks() -> Result {
    let frames = frames("stall_teleport")?;
    let caught_up = frames
        .iter()
        .find(|frame| frame.len() == 10)
        .ok_or("no caught-up frame")?;
    let first = packets(&caught_up[0]);
    assert_eq!(
        first[..2],
        ["ServerboundAcceptTeleportationPacket", "position_look"]
    );
    Ok(())
}
