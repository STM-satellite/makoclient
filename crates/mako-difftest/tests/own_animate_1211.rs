//! What the real 1.21.11 client sends when the server animates its own arm (scenario
//! `1.21.11-own-animate`): a Swing of the same hand in the same tick, every time, also on
//! consecutive ticks, with chat open and on the death screen.

use std::error::Error;

use mako_client::v774_player::{LocalPlayer, Outgoing};
use mako_physics_v774::InteractionPacket;
use mako_protocol::Packet;
use mako_protocol::v774::hud::clientbound::Animate;
use mako_protocol::v774::session::PlayEvent;
use serde_json::Value;

const TRACE: &str = include_str!("../traces/1.21.11-own-animate/own_animate.json");

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn a_server_swing_of_our_own_arm_is_swung_back_1_21_11() -> Result<(), Box<dyn Error>> {
    let trace: Value = serde_json::from_str(TRACE)?;
    let traffic = trace["traffic"].as_array().ok_or("traffic")?;
    let mut local = LocalPlayer::new();
    let mut answered = 0;
    for received in traffic.iter().filter(|p| p["name"] == "minecraft:animate") {
        let wire = received["wire"].as_str().ok_or("wire")?;
        let animation = u8::from_str_radix(wire.get(wire.len() - 2..).ok_or("short")?, 16)?;
        let mut out = Vec::new();
        local.apply_event(
            &PlayEvent::Animate(Animate {
                entity_id: local.entity_id(),
                animation,
            }),
            &mut out,
        );
        let [Outgoing::Interact(InteractionPacket::Swing(swing))] = out.as_slice() else {
            return Err(format!("no swing for {wire} at tick {}", received["tick"]).into());
        };
        let mut ours = Vec::new();
        swing.encode_body(&mut ours)?;
        assert!(
            traffic.iter().any(|sent| sent["name"] == "minecraft:swing"
                && sent["tick"] == received["tick"]
                && sent["wire"] == hex(&ours).as_str()),
            "tick {}: the real client did not send {}",
            received["tick"],
            hex(&ours)
        );
        answered += 1;

        // Another entity's arm is not ours to report.
        out.clear();
        local.apply_event(
            &PlayEvent::Animate(Animate {
                entity_id: local.entity_id() + 1,
                animation,
            }),
            &mut out,
        );
        assert!(out.is_empty());
    }
    assert_eq!(answered, 11);
    Ok(())
}
