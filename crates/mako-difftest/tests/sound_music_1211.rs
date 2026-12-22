//! Background music of the 1.21.11 client checked against the real client's music manager in the
//! "Oracle traces" workflow (`scenarios/1.21.11-sound-music`): which track each place asks for,
//! when the first and the following tracks start under the three frequency options, and how the
//! wait behaves while nothing is to play.
//!
//! The real client ran with its master volume at 0, so a track it starts is over by the next tick
//! and the manager re-rolls its wait at once; the tests feed our manager the same ("not playing")
//! and compare the start ticks. Which file of an event plays, and the default and frequent waits
//! after a track, are random: only their ranges are checked.

use std::error::Error;
use std::fs;
use std::path::Path;

use mako_audio::{Frequency, Track, TrackMusic};
use mako_client_v774::v774_music::{Place, Places, Situation, choose, target_gain};
use mako_protocol::v774::configuration::{Registry, RegistryEntry};
use mako_protocol::v774::nbt::Nbt;
use mako_world_v774::RegistryLookups;
use serde_json::Value;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn read(name: &str) -> Result<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-sound-more")
        .join(format!("{name}.json"));
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

/// The tick and event of every music track the real client started.
fn starts(trace: &Value) -> Result<Vec<(usize, String)>> {
    let mut out = Vec::new();
    for (i, tick) in trace["ticks"].as_array().ok_or("ticks")?.iter().enumerate() {
        for s in tick["sounds"].as_array().into_iter().flatten() {
            if s["source"] == "music" {
                let id = s["id"].as_str().ok_or("id")?;
                out.push((i, id.strip_prefix("minecraft:").unwrap_or(id).to_string()));
            }
        }
    }
    Ok(out)
}

/// The wait the real manager holds after each tick.
fn delays(trace: &Value) -> Result<Vec<i64>> {
    trace["ticks"]
        .as_array()
        .ok_or("ticks")?
        .iter()
        .skip(1)
        .map(|t| Ok(t["music"]["nextSongDelay"].as_i64().ok_or("delay")?))
        .collect()
}

fn scenario_situation(name: &str) -> Situation {
    let biome = name
        .strip_prefix("biome_")
        .or_else(|| name.strip_prefix("underwater_"))
        .map(|b| match b {
            "deep_ocean" | "frozen_ocean" | "river" => b,
            "plains" => "plains",
            other => other,
        });
    Situation {
        in_world: true,
        in_end: name.contains("dimension_end"),
        // The End's dragon fight shows its boss bar the whole time.
        boss_music: name.contains("dimension_end"),
        creative: name.contains("creative"),
        eyes_in_water: name.starts_with("underwater_"),
        place: Place::builtin(
            Some(biome.unwrap_or("plains")),
            name.contains("dimension_end"),
        ),
    }
}

/// The track the real client asks for in every place: forest, desert, caves, Nether biomes, the
/// pale garden (nothing), the End biomes outside the End (the usual game music), creative, and
/// under water in an ocean or a river and in a plains pool.
#[test]
fn music_choice_matches_vanilla_1_21_11() -> Result<()> {
    let names = [
        "constant_plains",
        "constant_creative",
        "biome_forest",
        "biome_flower_forest",
        "biome_old_growth_pine_taiga",
        "biome_taiga",
        "biome_swamp",
        "biome_jungle",
        "biome_bamboo_jungle",
        "biome_desert",
        "biome_badlands",
        "biome_meadow",
        "biome_cherry_grove",
        "biome_grove",
        "biome_frozen_peaks",
        "biome_lush_caves",
        "biome_dripstone_caves",
        "biome_deep_dark",
        "biome_nether_wastes",
        "biome_crimson_forest",
        "biome_soul_sand_valley",
        "biome_pale_garden",
        "biome_the_end",
        "biome_end_highlands",
        "biome_plains",
        "underwater_deep_ocean",
        "underwater_plains",
        "underwater_frozen_ocean",
        "underwater_river",
        "dimension_end",
    ];
    let mut failures = Vec::new();
    for name in names {
        let Ok(trace) = read(name) else {
            failures.push(format!("{name}: no trace"));
            continue;
        };
        let started = starts(&trace)?;
        let wanted = choose(&scenario_situation(name)).map(|w| w.track.event);
        match (wanted, started.first()) {
            (Some(ours), Some((_, real))) if ours == real => {}
            (None, None) => {}
            (ours, real) => failures.push(format!("{name}: ours {ours:?}, real {real:?}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// Every other biome of the game (`scenarios/1.21.11-sound-music2`, 41 more places): the first
/// track the real client started is the one our table names, in the overworld biomes with their
/// own music, those that play the usual game music, the Nether biomes and the End biomes outside
/// the End.
#[test]
fn every_other_biome_asks_for_the_track_vanilla_does() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/1.21.11-sound-more");
    let mut failures = Vec::new();
    let mut checked = 0;
    for entry in fs::read_dir(dir)? {
        let file = entry?.file_name().to_string_lossy().into_owned();
        let Some(name) = file
            .strip_suffix(".json")
            .filter(|n| n.starts_with("biome_"))
        else {
            continue;
        };
        let trace = read(name)?;
        let started = starts(&trace)?;
        let wanted = choose(&scenario_situation(name)).map(|w| w.track.event);
        match (wanted, started.first()) {
            (Some(ours), Some((_, real))) if ours == real => {}
            (None, None) => {}
            (ours, real) => failures.push(format!("{name}: ours {ours:?}, real {real:?}")),
        }
        checked += 1;
    }
    assert!(checked >= 60, "only {checked} biomes");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}

/// Plays the manager like the real client's silent run: every track is over the tick after it
/// starts. `first` is the index of the first tick the manager runs in the trace's time.
fn simulate(frequency: Frequency, track: Option<&Track>, first: i64, ticks: i64) -> Vec<i64> {
    let mut manager = TrackMusic::new();
    manager.stopped_outside();
    let mut roll = |min: i32, max: i32| min + (max - min) / 2;
    manager.set_frequency(frequency, track, &mut roll);
    let mut out = Vec::new();
    let mut playing = false;
    for tick in first..ticks {
        let outcome = manager.tick(track, 1.0, false, &mut roll);
        if outcome.start.is_some() {
            playing = true;
            out.push(tick);
        }
        let _ = playing;
    }
    out
}

/// With the music frequency on constant the first track starts a hundred ticks after the option
/// changed and the next ones 101 ticks apart (a wait of 100, one tick to notice the track is
/// over): the same start ticks as ours, in the overworld, in creative, under biomes and water.
#[test]
fn constant_music_starts_when_vanilla_does() -> Result<()> {
    for name in [
        "constant_plains",
        "constant_creative",
        "constant_again",
        "biome_forest",
        "biome_desert",
        "biome_the_end",
        "underwater_deep_ocean",
    ] {
        let trace = read(name)?;
        let real: Vec<i64> = starts(&trace)?.iter().map(|(t, _)| *t as i64).collect();
        let wait = delays(&trace)?;
        // The wait shown at tick 1 tells when the option changed: 100 minus the ticks since.
        let first = 1 - (100 - wait[0]) + 1;
        let situation = scenario_situation(name);
        let wanted = choose(&situation).ok_or("no track")?;
        let ours = simulate(
            Frequency::Constant,
            Some(&wanted.track),
            first,
            trace["ticks"].as_array().ok_or("ticks")?.len() as i64,
        );
        assert!(real.len() >= 2, "{name}: {real:?}");
        assert_eq!(ours, real, "{name}");
    }
    Ok(())
}

/// Changing dimension adds a hundred ticks to the wait, which the constant frequency then caps at
/// its hundred: the real manager's wait jumps to 99 when the player arrives in the End or the
/// Nether and when they come back, and counts down one a tick everywhere else. The dragon track
/// in the End starts a hundred ticks after the arrival.
#[test]
fn changing_dimension_resets_the_wait_as_in_vanilla_1_21_11() -> Result<()> {
    for (name, wanted) in [
        ("dimension_nether", vec![Track::GAME]),
        ("dimension_end", vec![Track::GAME, Track::DRAGON]),
    ] {
        let trace = read(name)?;
        let real = delays(&trace)?;
        let jumps: Vec<usize> = real
            .windows(2)
            .enumerate()
            .filter(|(_, w)| w[1] > w[0])
            .map(|(i, _)| i + 2)
            .collect();
        assert!(!jumps.is_empty(), "{name}: the wait never jumped");
        let mut manager = TrackMusic::new();
        manager.stopped_outside();
        let mut roll = |min: i32, _max: i32| min;
        let first = 1 - (100 - real[0]) + 1;
        let mut track = wanted[0];
        manager.set_frequency(Frequency::Constant, Some(&track), &mut roll);
        let start = real
            .iter()
            .position(|w| *w == 0)
            .map_or(real.len(), |i| i + 1);
        let mut series = Vec::new();
        let mut arrivals = 0;
        for tick in first..(real.len() as i64 + 1) {
            if jumps.contains(&(tick as usize)) {
                manager.dimension_changed();
                arrivals += 1;
                if arrivals == 1 {
                    track = *wanted.last().ok_or("track")?;
                }
            }
            let outcome = manager.tick(Some(&track), 1.0, false, &mut roll);
            if tick >= 1 {
                series.push(i64::from(manager.wait()));
            }
            if outcome.start.is_some() {
                break;
            }
        }
        let compared = start.min(series.len()).min(real.len());
        assert_eq!(&series[..compared - 1], &real[..compared - 1], "{name}");
    }
    Ok(())
}

/// The pale garden asks for nothing: the wait is held at 100 and no track starts.
#[test]
fn the_pale_garden_holds_the_wait_at_a_hundred() -> Result<()> {
    let trace = read("biome_pale_garden")?;
    assert!(starts(&trace)?.is_empty());
    let waits = delays(&trace)?;
    assert!(waits.iter().skip(2).all(|w| *w == 100), "{waits:?}");
    let mut manager = TrackMusic::new();
    let mut roll = |min: i32, _max: i32| min;
    manager.set_frequency(Frequency::Constant, None, &mut roll);
    for _ in 0..50 {
        let outcome = manager.tick(None, 0.0, false, &mut roll);
        assert!(outcome.start.is_none());
    }
    Ok(())
}

/// The first wait the real manager rolls: 12000 ticks exactly on frequent, between 12000 and 24000
/// on the default (22 ticks pass between the option and the first recorded tick).
#[test]
fn first_waits_follow_the_frequency_option() -> Result<()> {
    let frequent = delays(&read("frequent_plains")?)?[0] + 22;
    assert_eq!(frequent, 12_000);
    let default = delays(&read("default_plains")?)?[0] + 22;
    assert!((12_000..=24_000).contains(&default), "{default}");
    let track = Track::GAME;
    let mut roll = |min: i32, max: i32| (min + max) / 2;
    let mut manager = TrackMusic::new();
    manager.stopped_outside();
    manager.set_frequency(Frequency::Frequent, Some(&track), &mut roll);
    let mut waited = 0;
    while manager
        .tick(Some(&track), 1.0, false, &mut roll)
        .start
        .is_none()
    {
        waited += 1;
    }
    assert_eq!(waited, 12_000);
    Ok(())
}

/// A forty thousand tick run on the frequent option (`scenarios/1.21.11-sound-music-long`, 33
/// minutes of the real client): the track starts three times, 12001 ticks apart; the wait drops
/// by one every tick, jumps to the "playing" value when a track starts and to 11999 the tick
/// after. Ours does the same from the same option.
#[test]
fn frequent_music_repeats_every_twelve_thousand_and_one_ticks() -> Result<()> {
    let trace = read("long_frequent")?;
    let starts: Vec<i64> = trace["starts"]
        .as_array()
        .ok_or("starts")?
        .iter()
        .map(|s| s[0].as_i64().ok_or("tick"))
        .collect::<std::result::Result<_, _>>()?;
    assert_eq!(starts.len(), 3, "{starts:?}");
    let breaks = trace["breaks"].as_array().ok_or("breaks")?;
    // Only the start, the playing value and the first wait after it break the countdown.
    assert_eq!(breaks.len(), 2 * starts.len());
    for pair in breaks.chunks(2) {
        assert_eq!(pair[0][2].as_i64(), Some(i64::from(i32::MAX)));
        assert_eq!(pair[1][1].as_i64(), Some(i64::from(i32::MAX)));
        assert_eq!(pair[1][2].as_i64(), Some(11_999));
    }
    let real_gaps: Vec<i64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
    assert_eq!(real_gaps, [12_001, 12_001]);
    let ours = simulate(Frequency::Frequent, Some(&Track::GAME), 0, 40_000);
    let ours_gaps: Vec<i64> = ours.windows(2).map(|w| w[1] - w[0]).collect();
    assert_eq!(&ours_gaps[..2], &real_gaps[..], "{ours:?}");
    Ok(())
}

/// A 26500 tick run on the default option (`scenarios/1.21.11-sound-music-long2`): the wait the
/// real manager rolls after a track starts anywhere in 12000 to 24000 (14932, 17921 and 12374
/// here), then keeps the lower of itself and a fresh roll every tick, so the next track comes
/// about 12250 ticks later whatever it first rolled. Ours does the same: over many seeds its
/// gaps sit in the same narrow band, and the real gaps are inside it.
#[test]
fn default_music_waits_settle_near_twelve_thousand_two_hundred_ticks() -> Result<()> {
    let trace = read("long_default")?;
    let starts: Vec<i64> = trace["starts"]
        .as_array()
        .ok_or("starts")?
        .iter()
        .map(|s| s[0].as_i64().ok_or("tick"))
        .collect::<std::result::Result<_, _>>()?;
    assert_eq!(starts.len(), 3, "{starts:?}");
    let real: Vec<i64> = starts.windows(2).map(|w| w[1] - w[0]).collect();
    let breaks = trace["breaks"].as_array().ok_or("breaks")?;
    // The wait never rises except to the "playing" value when a track starts.
    assert_eq!(breaks.len(), starts.len());
    let waits: Vec<i64> = trace["waits"]
        .as_array()
        .ok_or("waits")?
        .iter()
        .map(|w| w[1].as_i64().ok_or("wait"))
        .collect::<std::result::Result<_, _>>()?;
    assert!(waits.iter().any(|w| (12_000..=24_000).contains(w)));
    let (mut lo, mut hi) = (i64::MAX, i64::MIN);
    for seed in 1..=30_u64 {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut roll = |min: i32, max: i32| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            min + ((state >> 33) % ((max - min + 1).max(1) as u64)) as i32
        };
        let mut manager = TrackMusic::new();
        manager.stopped_outside();
        manager.set_frequency(Frequency::Default, Some(&Track::GAME), &mut roll);
        let mut seen = Vec::new();
        for tick in 0..60_000_i64 {
            if manager
                .tick(Some(&Track::GAME), 1.0, false, &mut roll)
                .start
                .is_some()
            {
                seen.push(tick);
            }
        }
        for gap in seen.windows(2).map(|w| w[1] - w[0]) {
            lo = lo.min(gap);
            hi = hi.max(gap);
        }
    }
    assert!(lo >= 12_000 && hi < 12_600, "{lo}..{hi}");
    for gap in real {
        assert!((lo..=hi).contains(&gap), "{gap} outside {lo}..{hi}");
    }
    Ok(())
}

fn nbt(value: &Value) -> Nbt {
    match value {
        Value::Bool(v) => Nbt::Byte(i8::from(*v)),
        Value::Number(v) => match v.as_i64() {
            Some(v) => Nbt::Int(v as i32),
            None => Nbt::Float(v.as_f64().unwrap_or_default() as f32),
        },
        Value::String(v) => Nbt::String(v.clone()),
        Value::Array(v) => Nbt::List(v.iter().map(nbt).collect()),
        Value::Object(v) => Nbt::Compound(v.iter().map(|(k, v)| (k.clone(), nbt(v))).collect()),
        Value::Null => Nbt::Compound(Vec::new()),
    }
}

/// The real client's biomes and dimension types, as the network carries them.
fn server_registries() -> Result<(RegistryLookups, Vec<String>, Vec<String>)> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/1.21.11-sound-music3/registry.json");
    let data: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let mut registries = Vec::new();
    let mut names = Vec::new();
    for id in ["minecraft:worldgen/biome", "minecraft:dimension_type"] {
        let map = data[id].as_object().ok_or("registry")?;
        names.push(map.keys().cloned().collect::<Vec<_>>());
        registries.push(Registry {
            id: id.to_string(),
            entries: map
                .iter()
                .map(|(name, entry)| RegistryEntry {
                    id: name.clone(),
                    data: Some(nbt(entry)),
                })
                .collect(),
        });
    }
    let dimensions = names.pop().ok_or("dimensions")?;
    let biomes = names.pop().ok_or("biomes")?;
    Ok((
        RegistryLookups::from_registries(&registries, &[])?,
        biomes,
        dimensions,
    ))
}

/// Read from the server's registry data, every place asks for the track the real client started,
/// and every biome of the game gives what our built-in table (for a server that leaves the data
/// out) gives.
#[test]
fn server_registry_music_matches_vanilla_1_21_11() -> Result<()> {
    let (lookups, biomes, dimensions) = server_registries()?;
    let places = Places::new(&lookups);
    let index = |list: &[String], name: &str| {
        let name = format!("minecraft:{name}");
        list.iter().position(|n| *n == name).ok_or("unknown name")
    };
    let place = |dimension: &str, biome: &str| -> Result<Place> {
        Ok(places.at(
            index(&dimensions, dimension)? as i32,
            Some(index(&biomes, biome)? as i32),
            Some(biome),
            dimension == "the_end",
        ))
    };
    for biome in &biomes {
        let biome = biome.trim_start_matches("minecraft:");
        assert_eq!(
            place("overworld", biome)?,
            Place::builtin(Some(biome), false),
            "{biome}"
        );
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/1.21.11-sound-more");
    let mut checked = 0;
    for entry in fs::read_dir(dir)? {
        let file = entry?.file_name().to_string_lossy().into_owned();
        let Some(name) = file.strip_suffix(".json").filter(|n| {
            n.starts_with("biome_")
                || n.starts_with("underwater_")
                || matches!(
                    *n,
                    "constant_plains" | "constant_creative" | "dimension_end"
                )
        }) else {
            continue;
        };
        let mut situation = scenario_situation(name);
        let biome = name
            .strip_prefix("biome_")
            .or_else(|| name.strip_prefix("underwater_"))
            .unwrap_or("plains");
        situation.place = if situation.in_end {
            place("the_end", "the_end")?
        } else {
            place("overworld", biome)?
        };
        let started = starts(&read(name)?)?;
        let wanted = choose(&situation).map(|w| w.track.event);
        assert_eq!(wanted, started.first().map(|(_, e)| e.as_str()), "{name}");
        checked += 1;
    }
    assert!(checked >= 60, "only {checked} places");
    Ok(())
}

/// The real client with a sound device (`scenarios/1.21.11-sound-music3`): a track plays in the
/// plains, the biome around the player turns into the pale garden at tick 202 and back at tick
/// 502. Its music volume falls and climbs tick for tick as ours, bit for bit, and the track is
/// never cut.
#[test]
fn the_music_volume_fades_as_in_vanilla_1_21_11() -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("traces/1.21.11-sound-music3/fade.json");
    let trace: Vec<Value> = serde_json::from_str(&fs::read_to_string(path)?)?;
    let started = trace
        .iter()
        .position(|t| t["playing"] == true)
        .ok_or("never played")?;
    let mut manager = TrackMusic::new();
    let mut roll = |min: i32, _max: i32| min;
    manager.set_frequency(Frequency::Constant, Some(&Track::GAME), &mut roll);
    while manager
        .tick(Some(&Track::GAME), 1.0, false, &mut roll)
        .start
        .is_none()
    {}
    let (lookups, biomes, _) = server_registries()?;
    let places = Places::new(&lookups);
    let garden = biomes
        .iter()
        .position(|n| n == "minecraft:pale_garden")
        .ok_or("pale garden")?;
    let plains = biomes
        .iter()
        .position(|n| n == "minecraft:plains")
        .ok_or("plains")?;
    for (i, tick) in trace.iter().enumerate().skip(started + 1) {
        let biome = if (201..501).contains(&i) {
            garden
        } else {
            plains
        };
        let situation = Situation {
            in_world: true,
            place: places.at(0, Some(biome as i32), None, false),
            ..Situation::default()
        };
        let wanted = choose(&situation).map(|w| w.track);
        let outcome = manager.tick(wanted.as_ref(), target_gain(&situation), true, &mut roll);
        assert!(!outcome.stop, "tick {i}: the track was cut");
        let real = u32::from_str_radix(tick["gain"].as_str().ok_or("gain")?, 16)?;
        assert_eq!(
            manager.gain().to_bits(),
            real,
            "tick {i}: {}",
            manager.gain()
        );
    }
    Ok(())
}
