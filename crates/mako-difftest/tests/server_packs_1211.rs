//! Server resource packs on 1.21.11: the Resource Pack Response statuses our flow sends must
//! be the bytes the real client sent, in the same order.
//!
//! `traces/1.21.11-packs/packserver.json` was recorded from the real 1.21.11 client by the
//! oracle (`tools/oracle-1211`, pack server mode of the Oracle traces workflow): a fixture
//! server pushed a pack it serves itself, the oracle pressed the buttons of the consent
//! screen named in `scenarios/1.21.11-packserver/scenarios.json`, and the server logged every
//! response frame it received. Here the same push goes through `server_packs::Flow`, with the
//! consent answer of the scenario, a real download of the committed test pack from a local
//! HTTP server, and a reload that succeeds.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use mako_client_base::pack_download::download;
use mako_client_base::server_packs::{Flow, Offer, Step};
use mako_protocol::Packet;
use mako_protocol::v774::configuration::clientbound::AddResourcePack;
use mako_protocol::v774::play::serverbound::ResourcePackResponse;
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn json(path: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(root().join(path)).unwrap()).unwrap()
}

/// Serves `pack` to every request until the test ends; returns the base address.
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

/// Runs the flow like the game does and returns the response frames it sends, in order.
fn run(offer: Offer, press: Option<u64>, base: &str) -> Vec<Vec<u8>> {
    let mut offer = offer;
    // The recorded URL points at the recording's own server; ours serves the same bytes.
    if let Some(path) = offer.url.strip_prefix("http://127.0.0.1:") {
        let path = path.split_once('/').map_or("", |(_, rest)| rest);
        offer.url = format!("{base}/{path}");
    }
    let mut flow = Flow::new();
    let mut frames = Vec::new();
    let mut queue = flow.push(offer);
    let cancelled = AtomicBool::new(false);
    while !queue.is_empty() {
        let mut next = Vec::new();
        for step in queue {
            match step {
                Step::Reply(uuid, result) => {
                    let mut body = Vec::new();
                    ResourcePackResponse { uuid, result }
                        .encode_body(&mut body)
                        .unwrap();
                    frames.push(body);
                }
                Step::Ask(offer) => {
                    next.extend(flow.answer(offer.uuid, press == Some(0)));
                }
                Step::Download(offer) => {
                    let result = download(&offer.url, &offer.hash, None, &cancelled, &|_, _| {})
                        .map_err(|error| format!("{error:#}"));
                    next.extend(flow.downloaded(offer.uuid, result));
                }
                Step::Reload => next.extend(flow.reloaded(true)),
                Step::Disconnect(_) => {}
            }
        }
        queue = next;
    }
    frames
}

#[test]
fn responses_match_the_real_client_byte_for_byte() {
    let pack = fs::read(root().join("fixtures/mako-test-pack.zip")).unwrap();
    let trace = json("traces/1.21.11-packs/packserver.json");
    let scenarios = json("scenarios/1.21.11-packserver/scenarios.json");
    let base = serve(pack);
    let recorded = trace["scenarios"].as_array().unwrap();
    assert!(recorded.len() >= 9, "{} scenarios", recorded.len());
    for scenario in recorded {
        let name = scenario["name"].as_str().unwrap();
        let press = scenarios
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .and_then(|s| s["press"].as_u64());
        let push = unhex(scenario["push"].as_str().unwrap());
        let AddResourcePack {
            uuid,
            url,
            hash,
            forced,
            prompt,
        } = AddResourcePack::decode_body(&mut Cursor::new(push)).unwrap();
        let offer = Offer {
            uuid,
            url,
            hash,
            forced,
            prompt: prompt.map(|p| p.plain_text()),
        };
        let ours = run(offer, press, &base);
        let real: Vec<Vec<u8>> = scenario["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["id"] == 6)
            .map(|f| unhex(f["hex"].as_str().unwrap()))
            .collect();
        assert_eq!(
            ours.iter().map(|f| hex(f)).collect::<Vec<_>>(),
            real.iter().map(|f| hex(f)).collect::<Vec<_>>(),
            "{name}"
        );
    }
}

#[test]
fn the_test_pack_is_the_one_the_oracle_served() {
    use sha1::{Digest, Sha1};
    let pack = fs::read(root().join("fixtures/mako-test-pack.zip")).unwrap();
    let trace = json("traces/1.21.11-packs/packserver.json");
    assert_eq!(
        hex(&Sha1::digest(&pack)),
        trace["sha1"].as_str().unwrap(),
        "tools/make-test-pack.py changed the pack: record the trace again"
    );
}
