//! Which file the 1.21.11 client plays for the events of a resource pack's `sounds.json`, checked
//! against the real client with the same pack (`scenarios/1.21.11-pack-sound`, run 51201637184;
//! each event was played 24 times).

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;

use mako_assets::{AssetStore, ResourcePack};
use mako_audio::{Catalog, SoundFiles};
use mako_client_v774::v774_sounds::PackSounds;
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The game's side, under made-up hashes: a sound list with the files the recording names for the
/// two events the pack adds to or points at.
fn game(root: &Path) -> Result<AssetStore> {
    let numbered = |name: &str| -> Vec<String> { (1..=4).map(|n| format!("{name}{n}")).collect() };
    let (wool, wood) = (numbered("dig/cloth"), numbered("dig/wood"));
    let list = json!({
        "block.wool.break": {"sounds": wool},
        "block.wood.break": {"sounds": wood},
        "block.stone.break": {"sounds": ["dig/cloth1"]},
        "block.gravel.break": {"sounds": ["dig/cloth1"]},
    });
    let hash = "a".repeat(40);
    fs::create_dir_all(root.join("aa"))?;
    fs::write(root.join("aa").join(&hash), list.to_string())?;
    let mut objects = json!({"minecraft/sounds.json": {"hash": hash}});
    for file in wool.iter().chain(&wood) {
        objects[format!("minecraft/sounds/{file}.ogg")] = json!({"hash": hash});
    }
    let index = json!({"objects": objects}).to_string();
    Ok(AssetStore::from_index(
        index.as_bytes(),
        root.to_path_buf(),
    )?)
}

#[test]
fn a_packs_sounds_are_picked_as_the_real_client_does() -> Result<()> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let real: BTreeMap<String, BTreeMap<String, Value>> = serde_json::from_str(
        &fs::read_to_string(here.join("traces/1.21.11-pack-sound/picked.json"))?,
    )?;
    assert_eq!(real.len(), 9);
    let dir = tempfile::tempdir()?;
    let pack = ResourcePack::open(&here.join("fixtures/mako-sound-pack.zip"))?;
    let files = PackSounds(game(dir.path())?.with_packs(vec![pack]));
    let catalog = Catalog::load(&files).ok_or("no sound list")?;
    for (event, theirs) in &real {
        let mut ours: BTreeMap<String, (u32, f32)> = BTreeMap::new();
        for roll in 0..1000 {
            let Some(picked) = catalog.pick(event, roll as f32 / 1000.0) else {
                continue;
            };
            assert!(
                files
                    .read(&format!("minecraft/sounds/{}.ogg", picked.file))
                    .is_some(),
                "{event}: {} cannot be read",
                picked.file
            );
            let name = if picked.file.contains(':') {
                picked.file
            } else {
                format!("minecraft:{}", picked.file)
            };
            ours.entry(name).or_insert((0, picked.attenuation)).0 += 1;
        }
        // The real client calls the silence of an event without sounds `minecraft:empty`.
        let theirs: BTreeMap<_, _> = theirs
            .iter()
            .filter(|(file, _)| *file != "minecraft:empty")
            .collect();
        assert_eq!(
            ours.keys().collect::<Vec<_>>(),
            theirs.keys().copied().collect::<Vec<_>>(),
            "{event}"
        );
        let weights: u64 = theirs.values().filter_map(|v| v["weight"].as_u64()).sum();
        for (file, (times, attenuation)) in &ours {
            let real = theirs[file];
            assert_eq!(
                Some(f64::from(*attenuation)),
                real["attenuation_distance"].as_f64(),
                "{event} {file}"
            );
            let share = real["weight"].as_f64().ok_or("weight")? / weights as f64;
            let ours = f64::from(*times) / 1000.0;
            assert!(
                (ours - share).abs() < 0.01,
                "{event} {file}: {ours} {share}"
            );
        }
    }
    Ok(())
}
