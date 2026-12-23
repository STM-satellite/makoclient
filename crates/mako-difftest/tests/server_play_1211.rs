//! Server custom payloads, play-state resource packs and Server Links on 1.21.11, against the
//! real client.
//!
//! `traces/1.21.11-server-play/packserver.json` and `packsession.json` were recorded by the
//! oracle (`tools/oracle-1211`, pack server mode, run 50455189593) from the scenarios in
//! `scenarios/1.21.11-server-play/scenarios.json`: `tools/pack-fixture-server.py` joined the
//! real client to a play world and sent the scripted payloads, links and pack pushes, logged
//! every frame the client sent back, and the oracle read the screens it showed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use mako_client_base::pack_download::download;
use mako_client_base::server_packs::{Flow, Offer, REQUIRED_DISCONNECT, Step};
use mako_client_v774::mods::Mods;
use mako_client_v774::v774_hud_mods::ModHud;
use mako_client_v774::v774_server_screens::ServerScreens;
use mako_protocol::Packet;
use mako_protocol::v774::play::serverbound::ResourcePackResponse;
use mako_protocol::v774::screens::clientbound::{ServerLink, ServerLinkLabel, ServerLinks};
use serde_json::Value;

/// Play-state serverbound custom payload and the configuration-state one.
const PLAY_CUSTOM_PAYLOAD: u64 = 0x15;
const CONFIG_CUSTOM_PAYLOAD: u64 = 0x02;
const PLAY_PACK_RESPONSE: u64 = 0x30;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn json(path: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(root().join(path)).unwrap()).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn recorded(name: &str) -> Value {
    json("traces/1.21.11-server-play/packserver.json")["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("scenario {name} is not recorded"))
        .clone()
}

fn scripted(name: &str) -> Value {
    json("scenarios/1.21.11-server-play/scenarios.json")
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap()
        .clone()
}

fn session(name: &str, label: &str) -> Value {
    json("traces/1.21.11-server-play/packsession.json")
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["scenario"] == name && p["label"] == label)
        .unwrap_or_else(|| panic!("no {label} probe for {name}"))
        .clone()
}

fn widgets(probe: &Value) -> Vec<String> {
    probe["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_real_client_answers_no_custom_payload() {
    // In both states, four payloads each: minecraft:register, unregister, brand and an unknown
    // channel. The only configuration payload the client sends is its own brand, once.
    let channels = recorded("channels");
    let frames = channels["frames"].as_array().unwrap();
    let config_payloads = frames
        .iter()
        .filter(|f| f["state"] == "config" && f["id"] == CONFIG_CUSTOM_PAYLOAD)
        .count();
    assert_eq!(config_payloads, 1, "the client's own brand only");
    assert!(
        frames
            .iter()
            .all(|f| !(f["state"] == "play" && f["id"] == PLAY_CUSTOM_PAYLOAD)),
        "the real client answered a play payload"
    );
    assert_eq!(channels["config_events"], 4);
    assert_eq!(channels["sent"].as_array().unwrap().len(), 4);
}

#[test]
fn we_answer_no_custom_payload_either() {
    let scenario = scripted("channels");
    let mut hud = ModHud::new(Mods::paused(), Instant::now());
    let mut seen = 0;
    // The same four payloads are sent in configuration state and in play state.
    for event in scenario["config"]
        .as_array()
        .unwrap()
        .iter()
        .chain(scenario["script"].as_array().unwrap())
    {
        if event["kind"] != "payload" {
            continue;
        }
        let data = unhex(event["data"].as_str().unwrap_or(""));
        let replies = hud.plugin_message(event["channel"].as_str().unwrap(), &data);
        assert!(replies.is_empty(), "{event}");
        seen += 1;
    }
    assert_eq!(seen, 8);
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn serve(pack: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/zip\r\nConnection: close\r\n\r\n",
                pack.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&pack);
        }
    });
    format!("http://127.0.0.1:{port}")
}

/// The push of a scenario as the fixture server builds it: the id is the low half of the uuid
/// after "makoPack", `hash` "bad" is a wrong sha1, `url` "bad" is not a url.
fn offer_of(event: &Value, base: &str, sha1: &str) -> Offer {
    let id = event["id"].as_u64().unwrap_or(1);
    let mut bytes = b"makoPack".to_vec();
    bytes.extend(id.to_be_bytes());
    let hash = if event["hash"] == "bad" {
        "0123456789abcdef0123456789abcdef01234567".to_owned()
    } else {
        sha1.to_owned()
    };
    Offer {
        uuid: u128::from_be_bytes(bytes.try_into().unwrap()),
        url: if event["url"] == "bad" {
            "not a url".into()
        } else {
            format!("{base}/pack.zip")
        },
        hash,
        forced: event["forced"] == true,
        prompt: event["prompt"].as_str().map(str::to_owned),
    }
}

struct Outcome {
    frames: Vec<Vec<u8>>,
    disconnect: Option<String>,
    asked: usize,
}

/// Plays one pack push through the flow in play state like the game does, then runs the
/// scenario's pops.
fn run(scenario: &Value, base: &str, sha1: &str) -> Outcome {
    let mut flow = Flow::new();
    flow.enter_play();
    let presses: Vec<bool> = scenario["presses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p == 0)
        .collect();
    let mut out = Outcome {
        frames: Vec::new(),
        disconnect: None,
        asked: 0,
    };
    let cancelled = AtomicBool::new(false);
    for event in scenario["script"].as_array().unwrap() {
        let mut queue = match event["kind"].as_str().unwrap() {
            "pack" => flow.push(offer_of(event, base, sha1)),
            "pop" => {
                let uuid = event["id"]
                    .as_u64()
                    .map(|_| offer_of(event, base, sha1).uuid);
                flow.pop(uuid)
            }
            other => panic!("{other}"),
        };
        while !queue.is_empty() {
            let mut next = Vec::new();
            for step in queue {
                match step {
                    Step::Reply(uuid, result) => {
                        let mut body = Vec::new();
                        ResourcePackResponse { uuid, result }
                            .encode_body(&mut body)
                            .unwrap();
                        out.frames.push(body);
                    }
                    Step::Ask(offer) => {
                        let accept = presses.get(out.asked).copied().unwrap_or(false);
                        out.asked += 1;
                        next.extend(flow.answer(offer.uuid, accept));
                    }
                    Step::Download(offer) => {
                        let result =
                            download(&offer.url, &offer.hash, None, &cancelled, &|_, _| {})
                                .map_err(|error| format!("{error:#}"));
                        next.extend(flow.downloaded(offer.uuid, result));
                    }
                    Step::Reload => next.extend(flow.reloaded(true)),
                    Step::Disconnect(text) => out.disconnect = Some(text),
                }
            }
            queue = next;
        }
    }
    out
}

#[test]
fn play_pack_responses_match_the_real_client_byte_for_byte() {
    let pack = fs::read(root().join("fixtures/mako-test-pack.zip")).unwrap();
    let trace = json("traces/1.21.11-server-play/packserver.json");
    let sha1 = trace["sha1"].as_str().unwrap().to_owned();
    let base = serve(pack);
    for name in [
        "play_accept",
        "play_decline",
        "play_bad_hash",
        "play_invalid_url",
        "play_forced_accept",
        "play_forced_decline",
        "play_forced_bad_hash",
        "play_pop_unknown",
    ] {
        let real = recorded(name);
        let ours = run(&scripted(name), &base, &sha1);
        let real_frames: Vec<String> = real["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["state"] == "play" && f["id"] == PLAY_PACK_RESPONSE)
            .map(|f| f["hex"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            ours.frames.iter().map(|f| hex(f)).collect::<Vec<_>>(),
            real_frames,
            "{name}"
        );
    }
}

#[test]
fn a_refused_forced_pack_ends_with_the_real_disconnect_text() {
    let pack = fs::read(root().join("fixtures/mako-test-pack.zip")).unwrap();
    let sha1 = json("traces/1.21.11-server-play/packserver.json")["sha1"]
        .as_str()
        .unwrap()
        .to_owned();
    let ours = run(&scripted("play_forced_decline"), &serve(pack), &sha1);
    assert_eq!(ours.disconnect.as_deref(), Some(REQUIRED_DISCONNECT));
    let real = session("play_forced_decline", "disconnected");
    assert_eq!(real["title"], "Connection Lost");
    assert!(
        widgets(&real)
            .iter()
            .any(|w| w.starts_with(&format!("MultiLineTextWidget|{REQUIRED_DISCONNECT}|"))),
        "{:?}",
        widgets(&real)
    );
    // The recorded client left by itself, and did so in play only for a refused forced pack.
    assert_eq!(recorded("play_forced_decline")["closed_by_client"], true);
    // A forced pack that fails to download in play state keeps the player in the world: the
    // client sent only "accepted" and was still connected after 14 s.
    let bad = recorded("play_forced_bad_hash");
    assert_eq!(bad["statuses"].as_array().unwrap().len(), 1);
}

fn link_labels(scenario: &str, lang: &HashMap<String, String>) -> Vec<String> {
    let probe = session(scenario, "links");
    let _ = lang;
    widgets(&probe)
        .into_iter()
        .filter_map(|w| {
            let mut parts = w.split('|');
            (parts.next() == Some("Plain")).then(|| parts.next().unwrap().to_owned())
        })
        .filter(|label| label != "Back")
        .collect()
}

fn links_of(scenario: &str) -> ServerLinks {
    let scenario = scripted(scenario);
    let event = scenario["config"]
        .as_array()
        .unwrap()
        .iter()
        .chain(scenario["script"].as_array().unwrap())
        .rev()
        .find(|e| e["kind"] == "links")
        .unwrap()
        .clone();
    ServerLinks {
        links: event["links"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| ServerLink {
                label: match l["known"].as_i64() {
                    Some(id) => ServerLinkLabel::Known(id as i32),
                    None => ServerLinkLabel::Custom(mako_protocol::v774::nbt::Nbt::String(
                        l["label"].as_str().unwrap().into(),
                    )),
                },
                url: l["url"].as_str().unwrap().to_owned(),
            })
            .collect(),
    }
}

#[test]
fn server_link_labels_are_the_real_ones() {
    let lang = HashMap::new();
    for scenario in ["links_play", "links_replaced"] {
        let mut screens = ServerScreens::new();
        screens.set_links(&links_of(scenario), &lang);
        assert!(screens.has_links());
        let real = link_labels(scenario, &lang);
        assert!(!real.is_empty(), "{scenario}");
        assert_eq!(
            screens
                .link_labels()
                .iter()
                .map(|l| (*l).to_owned())
                .collect::<Vec<_>>(),
            real,
            "{scenario}"
        );
    }
}

#[test]
fn links_sent_in_configuration_state_give_the_same_menu() {
    // The real client's pause menu and links screen were identical for links sent in
    // configuration state and in play state.
    for label in ["pause", "links"] {
        assert_eq!(
            widgets(&session("links_config", label)),
            widgets(&session("links_play", label)),
            "{label}"
        );
    }
    assert_eq!(
        links_of("links_config").links.len(),
        links_of("links_play").links.len()
    );
}

/// Two packs pushed before the player answered (oracle run 50527630411, `play_two_packs`): one Yes
/// accepts both, both download, one reload loads both, and removing the first reloads the stack
/// again, which reports the second as loaded once more.
#[test]
fn two_packs_asked_together_answer_like_the_real_client() {
    let pack = fs::read(root().join("fixtures/mako-test-pack.zip")).unwrap();
    let sha1 = json("traces/1.21.11-server-play/packserver.json")["sha1"]
        .as_str()
        .unwrap()
        .to_owned();
    let base = serve(pack);
    let script = scripted("play_two_packs");
    let events = script["script"].as_array().unwrap();
    let first = offer_of(&events[0], &base, &sha1);
    let second = offer_of(&events[1], &base, &sha1);
    let mut flow = Flow::new();
    flow.enter_play();
    #[derive(Default)]
    struct Sink {
        frames: Vec<String>,
        downloads: Vec<Offer>,
        reload: bool,
    }
    impl Sink {
        fn take(&mut self, steps: Vec<Step>) {
            for step in steps {
                match step {
                    Step::Reply(uuid, result) => {
                        let mut body = Vec::new();
                        ResourcePackResponse { uuid, result }
                            .encode_body(&mut body)
                            .unwrap();
                        self.frames.push(hex(&body));
                    }
                    Step::Download(offer) => self.downloads.push(offer),
                    Step::Reload => self.reload = true,
                    Step::Ask(_) => {}
                    Step::Disconnect(text) => panic!("{text}"),
                }
            }
        }
    }
    let mut sink = Sink::default();
    let asked = flow.push(first.clone());
    assert!(matches!(asked.as_slice(), [Step::Ask(_)]));
    let asked = flow.push(second.clone());
    assert!(matches!(asked.as_slice(), [Step::Ask(_)]));
    sink.take(flow.answer(first.uuid, true));
    let cancelled = AtomicBool::new(false);
    while !sink.downloads.is_empty() {
        let offer = sink.downloads.remove(0);
        let result = download(&offer.url, &offer.hash, None, &cancelled, &|_, _| {})
            .map_err(|error| format!("{error:#}"));
        sink.take(flow.downloaded(offer.uuid, result));
    }
    assert!(std::mem::take(&mut sink.reload));
    sink.take(flow.reloaded(true));
    sink.take(flow.pop(Some(first.uuid)));
    assert!(std::mem::take(&mut sink.reload));
    sink.take(flow.reloaded(true));
    let frames = sink.frames;
    let real: Vec<String> = recorded("play_two_packs")["frames"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["state"] == "play" && f["id"] == PLAY_PACK_RESPONSE)
        .map(|f| f["hex"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(frames, real);
}

/// A pack accepted in configuration state, then a second one in play state, then both removed one
/// by one (oracle run 50913179606, `settled_then_second`): the play reload reports the first pack
/// as loaded again, and removing it reports the second once more.
#[test]
fn a_play_pack_after_a_configuration_pack_answers_like_the_real_client() {
    let pack = fs::read(root().join("fixtures/mako-test-pack.zip")).unwrap();
    let recording = json("traces/1.21.11-server-play/config_packs.json");
    let sha1 = recording["sha1"].as_str().unwrap().to_owned();
    let base = serve(pack);
    let scripts = json("scenarios/1.21.11-server-play/config_packs.json");
    let named = |list: &Value| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "settled_then_second")
            .unwrap()
            .clone()
    };
    let script = named(&scripts);
    let first = offer_of(&script["config"][0], &base, &sha1);
    let second = offer_of(&script["script"][0], &base, &sha1);
    let cancelled = AtomicBool::new(false);
    let mut statuses = Vec::new();
    let mut flow = Flow::new();
    let mut drive = |flow: &mut Flow, steps: Vec<Step>| {
        let mut queue = steps;
        while !queue.is_empty() {
            let mut next = Vec::new();
            for step in queue {
                match step {
                    Step::Reply(uuid, result) => statuses.push((uuid as u8 & 0xf, result)),
                    Step::Download(offer) => {
                        let result =
                            download(&offer.url, &offer.hash, None, &cancelled, &|_, _| {})
                                .map_err(|error| format!("{error:#}"));
                        next.extend(flow.downloaded(offer.uuid, result));
                    }
                    Step::Reload => next.extend(flow.reloaded(true)),
                    Step::Ask(_) => {}
                    Step::Disconnect(text) => panic!("{text}"),
                }
            }
            queue = next;
        }
    };
    let steps = flow.push(first.clone());
    drive(&mut flow, steps);
    let steps = flow.answer(first.uuid, true);
    drive(&mut flow, steps);
    let steps = flow.enter_play();
    drive(&mut flow, steps);
    let steps = flow.push(second.clone());
    drive(&mut flow, steps);
    let steps = flow.pop(Some(first.uuid));
    drive(&mut flow, steps);
    let steps = flow.pop(Some(second.uuid));
    drive(&mut flow, steps);
    let real: Vec<(u8, i32)> = named(&recording["scenarios"])["statuses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let uuid = s["uuid"].as_str().unwrap();
            let last = u8::from_str_radix(&uuid[uuid.len() - 1..], 16).unwrap();
            (last, i32::try_from(s["status"].as_i64().unwrap()).unwrap())
        })
        .collect();
    assert_eq!(statuses, real);
}
