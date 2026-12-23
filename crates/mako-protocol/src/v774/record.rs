use std::borrow::Cow;
use std::io::Write;

use super::debug::clientbound as debug_cb;
use super::entities::clientbound as entity_cb;
use super::entities::serverbound as entity_sb;
use super::hud::clientbound as hud_cb;
use super::hud::serverbound as hud_sb;
use super::play::clientbound as play_cb;
use super::play::serverbound as play_sb;
use super::screens::clientbound as screens_cb;
use crate::error::Result;
use crate::frame::FrameCodec;
use crate::packet::{Packet, packet_id};
use crate::recording::{Direction, RecordSink};
use crate::status;

pub const MAX_BYTES: u64 = 256 * 1024 * 1024;

pub fn keeps_outgoing(payload: &[u8]) -> bool {
    packet_id(payload).is_ok_and(|id| {
        [
            play_sb::ConfirmTeleport::ID,
            play_sb::ChunkBatchReceived::ID,
            play_sb::ClientTickEnd::ID,
            play_sb::AcknowledgeConfiguration::ID,
            play_sb::PlayerLoaded::ID,
            play_sb::KeepAlive::ID,
            play_sb::Pong::ID,
            play_sb::ClientCommand::ID,
            play_sb::MovePlayerPos::ID,
            play_sb::MovePlayerPosRot::ID,
            play_sb::MovePlayerRot::ID,
            play_sb::MovePlayerStatusOnly::ID,
            play_sb::PlayerAbilities::ID,
            play_sb::PlayerInput::ID,
            play_sb::SetHeldSlot::ID,
            play_sb::SwingArm::ID,
            play_sb::MoveVehicle::ID,
            play_sb::SteerBoat::ID,
            entity_sb::ContainerClick::ID,
            entity_sb::CloseContainer::ID,
            entity_sb::Interact::ID,
            entity_sb::PlayerAction::ID,
            entity_sb::PlayerCommand::ID,
            entity_sb::UseItemOn::ID,
            entity_sb::UseItem::ID,
            hud_sb::ClientInformation::ID,
        ]
        .contains(&id)
    })
}

pub fn kept_incoming(payload: &[u8]) -> Option<Cow<'_, [u8]>> {
    let id = packet_id(payload).ok()?;
    let private = [
        hud_cb::PlayerChat::ID,
        hud_cb::DisguisedChat::ID,
        hud_cb::DeleteChat::ID,
        hud_cb::ChatSuggestions::ID,
        hud_cb::CommandCompletions::ID,
        play_cb::SystemChat::ID,
        play_cb::CookieRequest::ID,
        play_cb::StoreCookie::ID,
        play_cb::Transfer::ID,
        play_cb::PluginMessage::ID,
        play_cb::ResourcePackPush::ID,
        screens_cb::ShowDialog::ID,
        debug_cb::CustomReportDetails::ID,
    ];
    if private.contains(&id) {
        return None;
    }
    if id != entity_cb::PlayerInfoUpdate::ID {
        return Some(Cow::Borrowed(payload));
    }
    let mut update = entity_cb::PlayerInfoUpdate::decode(payload).ok()?;
    for entry in &mut update.entries {
        entry.chat_session = None;
        for property in &mut entry.properties {
            property.signature = None;
        }
    }
    update.encode().ok().map(Cow::Owned)
}

pub(crate) fn incoming(sink: &RecordSink, payload: &[u8]) {
    if let Some(kept) = kept_incoming(payload) {
        sink.record(Direction::ServerToClient, &kept);
    }
}

pub(crate) fn send_tapped<P: Packet, W: Write>(
    tap: Option<&RecordSink>,
    stream: &mut W,
    codec: &FrameCodec,
    packet: &P,
) -> Result<()> {
    if let Some(sink) = tap {
        let payload = packet.encode()?;
        if keeps_outgoing(&payload) {
            sink.record(Direction::ClientToServer, &payload);
        }
    }
    status::send(stream, codec, packet)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fs::File;

    use super::*;
    use crate::recording::{Recorder, RecordingReader};
    use crate::v774::PROTOCOL;
    use crate::v774::login::ProfileProperty;

    fn only_id(id: i32) -> Vec<u8> {
        let mut payload = Vec::new();
        crate::codec::write_var_int(&mut payload, id);
        payload.extend_from_slice(b"secret");
        payload
    }

    fn info_update() -> entity_cb::PlayerInfoUpdate {
        entity_cb::PlayerInfoUpdate {
            actions: entity_cb::ACTION_ADD_PLAYER | entity_cb::ACTION_INITIALIZE_CHAT,
            entries: vec![entity_cb::PlayerInfoEntry {
                uuid: 7,
                name: Some("Steve".into()),
                properties: vec![ProfileProperty {
                    name: "textures".into(),
                    value: "skin".into(),
                    signature: Some("SIGNATURE".into()),
                }],
                chat_session: Some(Some(entity_cb::ChatSessionData {
                    uuid: 9,
                    expire_time: 1,
                    key_bytes: b"KEYBYTES".to_vec(),
                    key_signature: b"KEYSIGNATURE".to_vec(),
                })),
                ..entity_cb::PlayerInfoEntry::default()
            }],
        }
    }

    #[test]
    fn chat_cookies_transfer_and_custom_payloads_are_left_out() {
        for id in [
            hud_cb::PlayerChat::ID,
            hud_cb::DisguisedChat::ID,
            hud_cb::DeleteChat::ID,
            play_cb::SystemChat::ID,
            play_cb::CookieRequest::ID,
            play_cb::StoreCookie::ID,
            play_cb::Transfer::ID,
            play_cb::PluginMessage::ID,
            screens_cb::ShowDialog::ID,
        ] {
            assert!(kept_incoming(&only_id(id)).is_none(), "{id:#x}");
        }
        for id in [
            hud_sb::ChatMessage::ID,
            hud_sb::ChatCommandSigned::ID,
            hud_sb::ChatSessionUpdate::ID,
            hud_sb::ChatAck::ID,
            hud_sb::TabComplete::ID,
            play_sb::ChatCommand::ID,
            play_sb::CookieResponse::ID,
            play_sb::PluginMessage::ID,
            play_sb::EditBook::ID,
            play_sb::NameItem::ID,
            play_sb::SignUpdate::ID,
            crate::v774::screens::serverbound::CustomClickAction::ID,
        ] {
            assert!(!keeps_outgoing(&only_id(id)), "{id:#x}");
        }
        assert!(keeps_outgoing(&only_id(play_sb::MovePlayerPosRot::ID)));
        assert!(!keeps_outgoing(&[]));
        assert!(kept_incoming(&[]).is_none());
    }

    #[test]
    fn player_info_loses_chat_keys_and_signatures() {
        let payload = info_update().encode().unwrap();
        let kept = kept_incoming(&payload).unwrap();
        for secret in [&b"SIGNATURE"[..], b"KEYBYTES", b"KEYSIGNATURE"] {
            assert!(!kept.windows(secret.len()).any(|w| w == secret));
        }
        let read = entity_cb::PlayerInfoUpdate::decode(&kept).unwrap();
        assert_eq!(read.entries[0].name.as_deref(), Some("Steve"));
        assert_eq!(read.entries[0].properties[0].value, "skin");
        assert!(kept_incoming(&payload[..payload.len() - 1]).is_none());
    }

    #[test]
    fn a_recording_holds_both_directions_without_the_secrets() {
        let dir = std::env::temp_dir().join(format!("mako-rec-774-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("a.makorec");
        let recorder = Recorder::create_for(&path, PROTOCOL, MAX_BYTES).unwrap();
        let sink = recorder.sink();
        let codec = FrameCodec::new();
        let mut wire = Vec::new();
        incoming(&sink, &only_id(play_cb::SystemChat::ID));
        incoming(&sink, &only_id(play_cb::KeepAlive::ID));
        send_tapped(
            Some(&sink),
            &mut wire,
            &codec,
            &play_sb::ChatCommand {
                command: "login hunter2".into(),
            },
        )
        .unwrap();
        send_tapped(Some(&sink), &mut wire, &codec, &play_sb::ClientTickEnd).unwrap();
        assert!(!wire.is_empty());
        drop(recorder);
        let mut reader =
            RecordingReader::for_protocol(File::open(&path).unwrap(), PROTOCOL).unwrap();
        let mut read = Vec::new();
        while let Some(record) = reader.next_record().unwrap() {
            read.push((record.direction, packet_id(&record.payload).unwrap()));
        }
        assert_eq!(
            read,
            vec![
                (Direction::ServerToClient, play_cb::KeepAlive::ID),
                (Direction::ClientToServer, play_sb::ClientTickEnd::ID),
            ]
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
