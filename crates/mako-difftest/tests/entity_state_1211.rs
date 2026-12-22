//! What our client holds for other entities against the real 1.21.11 client
//! (`traces/1.21.11-entity-state`, scenarios in `scenarios/1.21.11-entity-state`).
//!
//! The real client records, every tick, each nearby entity after it handled that tick's packets: all
//! its entity data entries (index, wire bytes of its own writer, whether still the default), the
//! flags, name, pose, health, baby and held and worn items through the entity's getters, the swing
//! fields (`swinging`, `swingTime`, `swingingArm`, `attackAnim`, `oAttackAnim`) and the hurt fields
//! (`hurtTime`, `hurtDuration`, `deathTime`), plus the entity packets it handled (wire bytes).
//! Our `EntityStore` and `Motions` take the same packets in the same order; every tick each entry,
//! typed fact, swing and hurt field must agree.

use std::collections::HashMap;
use std::error::Error;
use std::fs;
use std::path::Path;

use mako_protocol::Packet;
use mako_protocol::v774::entities::clientbound::{HurtAnimation, RemoveEntities, SpawnEntity};
use mako_protocol::v774::hud::clientbound::{Animate, DamageEvent};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::slot::clientbound::SetEquipment;
use mako_world_v774::{EntityStore, Motion, MotionEvent, Motions, TICK_SECONDS, motion_rules};
use serde_json::Value;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const SET: &str = "1.21.11-entity-state";

fn read(kind: &str, file: &str) -> Result<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(kind)
        .join(SET)
        .join(file);
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

fn bytes(wire: &str) -> Result<Vec<u8>> {
    Ok((0..wire.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&wire[i..i + 2], 16))
        .collect::<std::result::Result<Vec<u8>, _>>()?)
}

fn hex32(v: &Value) -> Result<f32> {
    // The recorder prints raw float bits without leading zeros; "0" is 0.0.
    Ok(f32::from_bits(u32::from_str_radix(
        v.as_str().ok_or("expected hex")?,
        16,
    )?))
}

/// Slot ids of the equipment packet, by the getter names the recorder uses.
const SLOTS: [(&str, u8); 6] = [
    ("mainhand", 0),
    ("offhand", 1),
    ("feet", 2),
    ("legs", 3),
    ("chest", 4),
    ("head", 5),
];

/// Entries the real client changes itself every tick or derives from the spawn packet, so they
/// differ from what the server sent: the air supply of mobs out of the water (a squid loses air,
/// dolphins and axolotls start with their own, longer maximum), a primed TNT's fuse counting
/// down, a falling block's start position taken from where it spawned. We keep what the server
/// sent; nothing we draw reads these.
const CLIENT_OWNED: &[(&str, u8)] = &[
    ("minecraft:squid", 1),
    ("minecraft:glow_squid", 1),
    ("minecraft:axolotl", 1),
    ("minecraft:dolphin", 1),
    ("minecraft:tnt", 8),
    ("minecraft:falling_block", 8),
];

/// What one replay found: the problems, and how many facts were compared.
#[derive(Default)]
struct Report {
    problems: Vec<String>,
    entries: usize,
    typed: usize,
    swing: usize,
    hurt: usize,
    equipment: usize,
}

fn flags(store: &EntityStore, id: i32) -> i8 {
    match store.get(id).and_then(|e| e.metadata.get(&0)) {
        Some(EntityDataValue::Byte(b)) => *b,
        _ => 0,
    }
}

fn replay(file: &str) -> Result<Report> {
    let trace = read("traces", file)?;
    let mut store = EntityStore::new();
    let mut motions = Motions::default();
    let mut report = Report::default();
    let mut names: HashMap<i32, String> = HashMap::new();
    for tick in trace["ticks"].as_array().ok_or("ticks")? {
        let n = tick["tick"].as_i64().unwrap_or(-1);
        for packet in tick["packets"].as_array().into_iter().flatten() {
            let (Some(kind), Some(wire)) = (packet["type"].as_str(), packet["wire"].as_str())
            else {
                continue;
            };
            let body = bytes(wire)?;
            let mut r = body.as_slice();
            match kind {
                "recv_add_entity" => store.spawn(&SpawnEntity::decode_body(&mut r)?),
                "recv_set_entity_data" => {
                    store.apply_metadata(&SetEntityData::decode_body(&mut r)?);
                }
                "recv_set_equipment" => {
                    store.apply_equipment(&SetEquipment::decode_body(&mut r)?);
                }
                "recv_animate" => {
                    let p = Animate::decode_body(&mut r)?;
                    if let Some(event) = MotionEvent::from_animation(p.animation) {
                        motions.event(p.entity_id, event);
                    }
                }
                "recv_damage_event" => {
                    motions.event(
                        DamageEvent::decode_body(&mut r)?.entity_id,
                        MotionEvent::Damage,
                    );
                }
                "recv_hurt_animation" => {
                    motions.event(
                        HurtAnimation::decode_body(&mut r)?.entity_id,
                        MotionEvent::Hurt,
                    );
                }
                "recv_remove_entities" => {
                    store.remove(&RemoveEntities::decode_body(&mut r)?);
                }
                _ => {}
            }
        }
        // The trace names each entity's type; the client reads it from the registry.
        for entity in tick["entity_state"].as_array().into_iter().flatten() {
            if let (Some(id), Some(name)) = (entity["id"].as_i64(), entity["type"].as_str()) {
                names.insert(id as i32, name.to_string());
            }
        }
        motions.track_rules(&store, |entity| {
            motion_rules(names.get(&entity.id).map_or("", String::as_str))
        });
        motions.advance(TICK_SECONDS as f32, &store);
        let Some(theirs) = tick["entity_state"].as_array() else {
            continue;
        };
        // The real client drops a lightning bolt by itself after a few ticks (its server sends
        // the removal later); our weather code owns the bolt's life, so a bolt it no longer
        // lists is not a difference here.
        let live: std::collections::HashSet<i64> =
            theirs.iter().filter_map(|e| e["id"].as_i64()).collect();
        let mut ours: Vec<i32> = store
            .iter()
            .map(|e| e.id)
            .filter(|id| {
                live.contains(&i64::from(*id))
                    || names.get(id).map(String::as_str) != Some("minecraft:lightning_bolt")
            })
            .collect();
        ours.sort_unstable();
        // The real client creates the ender dragon's eight body parts itself (the ids after the
        // dragon's, typed as the dragon): no packet sends them, so they are not in our store.
        let is_part = |e: &Value| {
            e["type"].as_str() == Some("minecraft:ender_dragon")
                && e["id"].as_i64().is_some_and(|id| {
                    (1..=8).any(|k| ours.binary_search(&((id - k) as i32)).is_ok())
                        && ours.binary_search(&(id as i32)).is_err()
                })
        };
        let mut real: Vec<i32> = theirs
            .iter()
            .filter(|e| !is_part(e))
            .filter_map(|e| e["id"].as_i64().map(|i| i as i32))
            .collect();
        real.sort_unstable();
        if ours != real {
            report.problems.push(format!(
                "{file} tick {n}: entities ours {ours:?} vs real {real:?}"
            ));
            continue;
        }
        for entity in theirs.iter().filter(|e| !is_part(e)) {
            compare(file, n, entity, &store, &motions, &mut report)?;
        }
    }
    Ok(report)
}

fn compare(
    file: &str,
    n: i64,
    entity: &Value,
    store: &EntityStore,
    motions: &Motions,
    report: &mut Report,
) -> Result {
    let id = entity["id"].as_i64().ok_or("id")? as i32;
    let kind = entity["type"].as_str().ok_or("type")?;
    let at = format!("{file} tick {n} {kind} #{id}");
    let ours = store.get(id).ok_or("entity")?;

    // 1. Every entity data entry: same bytes, and what we lack must be a default.
    let mut seen = Vec::new();
    for item in entity["meta"].as_array().ok_or("meta")? {
        let index = item["index"].as_u64().ok_or("index")? as u8;
        let wire = item["wire"].as_str().ok_or("wire")?;
        let default = item["default"].as_bool().ok_or("default")?;
        seen.push(index);
        if CLIENT_OWNED.contains(&(kind, index)) {
            continue;
        }
        report.entries += 1;
        match ours.metadata.get(&index) {
            Some(value) => {
                let mut out = vec![index];
                value.write(&mut out)?;
                let ours_hex: String = out.iter().map(|b| format!("{b:02x}")).collect();
                if ours_hex != wire {
                    report.problems.push(format!(
                        "{at}: entry {index} ours {ours_hex} vs real {wire}"
                    ));
                }
            }
            None if default => {}
            // The real client's own constructor sets this before the server's entity data
            // arrives (a vex floats); we only hold what the server sent.
            None if kind == "minecraft:vex" && index == 5 => {}
            None => report
                .problems
                .push(format!("{at}: entry {index} missing, real holds {wire}")),
        }
    }
    for index in ours.metadata.keys() {
        if !seen.contains(index) && !CLIENT_OWNED.contains(&(kind, *index)) {
            report.problems.push(format!(
                "{at}: we hold entry {index}, the real client has none"
            ));
        }
    }

    // 2. The typed facts, read from our entries the way the renderers read them.
    let typed = &entity["typed"];
    let mut check = |name: &str, ours: String, real: String| {
        report.typed += 1;
        if ours != real {
            report
                .problems
                .push(format!("{at}: {name} ours {ours} vs real {real}"));
        }
    };
    let bit = |mask: i8| (flags(store, id) & mask != 0).to_string();
    let b = |key: &str| typed[key].as_bool().unwrap_or(false).to_string();
    check("on_fire", bit(0x01), b("on_fire"));
    check("sprinting", bit(0x08), b("sprinting"));
    check("swimming", bit(0x10), b("swimming"));
    check("invisible", bit(0x20), b("invisible"));
    check("glowing", bit(0x40), b("glowing"));
    check(
        "crouching",
        matches!(ours.metadata.get(&6), Some(EntityDataValue::Pose(5))).to_string(),
        b("crouching"),
    );
    check(
        "name_visible",
        matches!(ours.metadata.get(&3), Some(EntityDataValue::Boolean(true))).to_string(),
        b("name_visible"),
    );
    check(
        "silent",
        matches!(ours.metadata.get(&4), Some(EntityDataValue::Boolean(true))).to_string(),
        b("silent"),
    );
    // A vex is created without gravity by the real client's own constructor.
    let floats = kind == "minecraft:vex" && !ours.metadata.contains_key(&5);
    check(
        "no_gravity",
        (floats || matches!(ours.metadata.get(&5), Some(EntityDataValue::Boolean(true))))
            .to_string(),
        b("no_gravity"),
    );
    let air = match ours.metadata.get(&1) {
        Some(EntityDataValue::Int(air)) => *air,
        _ => 300,
    };
    if !CLIENT_OWNED.contains(&(kind, 1)) {
        check("air", air.to_string(), typed["air"].to_string());
    }
    let frozen = match ours.metadata.get(&7) {
        Some(EntityDataValue::Int(frozen)) => *frozen,
        _ => 0,
    };
    check("frozen", frozen.to_string(), typed["frozen"].to_string());
    let name = match ours.metadata.get(&2) {
        Some(EntityDataValue::OptionalComponent(Some(name))) => Some(name.plain_text()),
        _ => None,
    };
    check(
        "custom_name",
        format!("{name:?}"),
        format!("{:?}", typed["custom_name"].as_str().map(str::to_string)),
    );
    check(
        "pose",
        match ours.metadata.get(&6) {
            Some(EntityDataValue::Pose(pose)) => pose.to_string(),
            _ => "0".into(),
        },
        match entity["pose"].as_str().ok_or("pose")? {
            "STANDING" => "0",
            "FALL_FLYING" => "1",
            "SLEEPING" => "2",
            "SWIMMING" => "3",
            "SPIN_ATTACK" => "4",
            "CROUCHING" => "5",
            "LONG_JUMPING" => "6",
            "DYING" => "7",
            other => return Err(format!("pose {other}").into()),
        }
        .to_string(),
    );
    let living = typed.get("health").is_some();
    if living {
        // Entity data 9 is the health of every living entity; 20 until the server says otherwise.
        let health = match ours.metadata.get(&9) {
            Some(EntityDataValue::Float(health)) => *health,
            _ => 1.0,
        };
        check(
            "health",
            format!("{:08x}", health.to_bits()),
            format!("{:08x}", hex32(&typed["health"])?.to_bits()),
        );
    }
    // The baby flag sits at entry 16 for the ageable mobs and zombies the scenarios use.
    if matches!(
        kind,
        "minecraft:zombie" | "minecraft:villager" | "minecraft:pig" | "minecraft:husk"
    ) {
        check(
            "baby",
            matches!(ours.metadata.get(&16), Some(EntityDataValue::Boolean(true))).to_string(),
            b("baby"),
        );
    }
    if kind == "minecraft:armor_stand" {
        let stand = match ours.metadata.get(&15) {
            Some(EntityDataValue::Byte(flags)) => *flags,
            _ => 0,
        };
        check("small", (stand & 1 != 0).to_string(), b("small"));
        check("marker", (stand & 16 != 0).to_string(), b("marker"));
    }
    if kind == "minecraft:item_frame" || kind == "minecraft:glow_item_frame" {
        // Entity data 8 is the facing, 9 the item and 10 the rotation (measured).
        let rotation = match ours.metadata.get(&10) {
            Some(EntityDataValue::Int(rotation)) => *rotation,
            _ => 0,
        };
        check(
            "frame_rotation",
            rotation.to_string(),
            typed["frame_rotation"].to_string(),
        );
    }

    // 3. Held and worn items, by registry id and count.
    if let Some(ids) = typed["equipment_ids"].as_object() {
        for (name, slot) in SLOTS {
            let real = &ids[name];
            let (item, count) = ours
                .equipment
                .get(&slot)
                .map_or((0, 0), |s| (s.item_id, s.count.max(0)));
            let (item, count) = if count == 0 { (0, 0) } else { (item, count) };
            report.equipment += 1;
            let want = (
                real[0].as_i64().ok_or("id")?,
                real[1].as_i64().ok_or("count")?,
            );
            if (i64::from(item), i64::from(count)) != want {
                report.problems.push(format!(
                    "{at}: {name} ours {item}x{count} vs real {}x{}",
                    want.0, want.1
                ));
            }
        }
    }

    // 4. Swing and hurt fields of living entities.
    if living {
        let motion = motions.get(id).ok_or("tracked")?;
        compare_swing(&at, &typed["swing"], motion, report)?;
        compare_hurt(&at, &typed["hurt"], motion, report)?;
        compare_walk(&at, typed, motion, report)?;
    }
    Ok(())
}

fn compare_swing(at: &str, swing: &Value, motion: &Motion, report: &mut Report) -> Result {
    let ours = motion.swing_state();
    let swinging = swing["swinging"].as_bool().unwrap_or(false);
    let time = swing["swing_time"].as_i64().ok_or("swing_time")?;
    report.swing += 1;
    if ours.swinging != swinging || i64::from(ours.ticks) != time {
        report.problems.push(format!(
            "{at}: swing ours ({}, {}) vs real ({swinging}, {time})",
            ours.swinging, ours.ticks
        ));
    }
    // The arm only matters from the first swing on (it starts as the main hand).
    if let Some(arm) = swing["arm"].as_str()
        && swinging
        && ours.off_hand != (arm == "OFF_HAND")
    {
        report.problems.push(format!(
            "{at}: swing arm ours off_hand {} vs real {arm}",
            ours.off_hand
        ));
    }
    // The drawn progress between the previous and the current tick (`getAttackAnim`): from
    // `oAttackAnim` to `attackAnim`, the long way round when it wrapped to 0.
    let (prev, now) = (hex32(&swing["anim_o"])?, hex32(&swing["anim"])?);
    let delta = if now < prev {
        now - prev + 1.0
    } else {
        now - prev
    };
    for t in [0.0, 0.5, 1.0] {
        let theirs = prev + delta * t;
        let mine = motion.sample(t).swing;
        report.swing += 1;
        if (mine - theirs).abs() > 1e-6 {
            report
                .problems
                .push(format!("{at}: swing at {t} ours {mine} vs real {theirs}"));
        }
    }
    Ok(())
}

fn compare_hurt(at: &str, hurt: &Value, motion: &Motion, report: &mut Report) -> Result {
    let time = hurt["time"].as_i64().ok_or("hurt time")?;
    let dead = hurt["death_time"].as_i64().ok_or("death time")?;
    report.hurt += 1;
    if i64::from(motion.hurt_time()) != time || i64::from(motion.death_time()) != dead {
        report.problems.push(format!(
            "{at}: hurt time ours ({}, {}) vs real ({time}, {dead})",
            motion.hurt_time(),
            motion.death_time()
        ));
    }
    let flash = motion.sample(1.0).hurt;
    report.hurt += 1;
    if flash != (time > 0 || dead > 0) {
        report.problems.push(format!(
            "{at}: hurt flash ours {flash} vs real {}",
            time > 0 || dead > 0
        ));
    }
    Ok(())
}

/// The limb swing, in recordings that hold it.
fn compare_walk(at: &str, typed: &Value, motion: &Motion, report: &mut Report) -> Result {
    if typed.get("walk_speed").is_none() {
        return Ok(());
    }
    let theirs = (
        hex32(&typed["walk_speed"])?,
        hex32(&typed["walk_position"])?,
    );
    let ours = motion.walk();
    report.hurt += 1;
    if (ours.0 - theirs.0).abs() > 1e-4 || (ours.1 - theirs.1).abs() > 1e-4 {
        report
            .problems
            .push(format!("{at}: limbs ours {ours:?} vs real {theirs:?}"));
    }
    Ok(())
}

fn run(files: &[&str], min_entries: usize) -> Result<Report> {
    let mut all = Report::default();
    for file in files {
        let one = replay(file)?;
        all.problems.extend(one.problems);
        all.entries += one.entries;
        all.typed += one.typed;
        all.swing += one.swing;
        all.hurt += one.hurt;
        all.equipment += one.equipment;
    }
    assert!(
        all.entries >= min_entries,
        "{} entries compared",
        all.entries
    );
    Ok(all)
}

fn assert_clean(report: &Report) {
    // One line per kind of difference (type and what differs), with how often it happened.
    let mut kinds: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for problem in &report.problems {
        let rest = problem
            .split_once(" tick ")
            .map_or(problem.as_str(), |(_, r)| r);
        let rest = rest.split_once(' ').map_or(rest, |(_, r)| r);
        let key: String = rest
            .split(" ours ")
            .next()
            .unwrap_or(rest)
            .split(" missing")
            .next()
            .unwrap_or(rest)
            .chars()
            .filter(|c| !c.is_ascii_digit() && *c != '#')
            .collect();
        *kinds.entry(key).or_default() += 1;
    }
    let summary: Vec<String> = kinds.iter().map(|(k, n)| format!("{n:5} x {k}")).collect();
    assert!(
        report.problems.is_empty(),
        "{} differences:\n{}\nfirst ones:\n{}",
        report.problems.len(),
        summary.join("\n"),
        report
            .problems
            .iter()
            .take(6)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn entity_data_and_typed_facts_match_the_real_client() -> Result {
    let report = run(
        &[
            "mobs_flags.json",
            "armor_stands.json",
            "frames_items.json",
            "mannequins.json",
            "serializers.json",
            "command_minecart.json",
            "other_player.json",
            "more_types.json",
            "more_types2.json",
        ],
        2000,
    )?;
    eprintln!(
        "entries {} typed {} equipment {}",
        report.entries, report.typed, report.equipment
    );
    assert_clean(&report);
    Ok(())
}

/// Which entity data serializers the real server used in the recordings (the type id after the
/// index in each entry's bytes): every one but `OptionalGlobalPos` (29), which no entity of the
/// scenarios carries (`String` (4) is the command block minecart's command).
#[test]
fn recordings_cover_the_serializers() -> Result {
    let mut seen = std::collections::BTreeSet::new();
    for file in fs::read_dir(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("traces")
            .join(SET),
    )? {
        let name = file?.file_name().to_string_lossy().into_owned();
        for tick in read("traces", &name)?["ticks"].as_array().ok_or("ticks")? {
            for entity in tick["entity_state"].as_array().into_iter().flatten() {
                for item in entity["meta"].as_array().ok_or("meta")? {
                    let wire = item["wire"].as_str().ok_or("wire")?;
                    seen.insert(i32::from(u8::from_str_radix(&wire[2..4], 16)?));
                }
            }
        }
    }
    let missing: Vec<i32> = (0..39).filter(|id| !seen.contains(id)).collect();
    assert_eq!(missing, vec![29]);
    Ok(())
}

#[test]
fn swing_and_hurt_fields_match_the_real_client() -> Result {
    let report = run(
        &[
            "swing.json",
            "swing_empty_hands.json",
            "swing_types.json",
            "swing_rest.json",
            "hurt.json",
            "other_player.json",
        ],
        500,
    )?;
    eprintln!("swing {} hurt {}", report.swing, report.hurt);
    assert!(report.swing > 200 && report.hurt > 200);
    assert_clean(&report);
    Ok(())
}

/// The real client's entity classes declare every serializer id but 29 (`OptionalGlobalPos`): the
/// oracle created all 156 creatable entity types of the registry (the player apart: its
/// recorded entries are in `other_player`) and listed the serializer of every static accessor
/// along each class chain (`traces/1.21.11-entity-state-users`, run 50587093188). No entity
/// has data of type 29, so no recording can carry it.
#[test]
fn no_entity_class_declares_the_global_pos_serializer() -> Result {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("traces/1.21.11-entity-state-users/serializer_users.json");
    let users: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    let by = users["users_by_serializer"].as_object().ok_or("users")?;
    assert!(!by.contains_key("29"));
    let missing: Vec<i32> = (0..39)
        .filter(|id| !by.contains_key(&id.to_string()))
        .collect();
    assert_eq!(missing, vec![29]);
    assert_eq!(
        users["not_created"],
        serde_json::json!(["minecraft:player"])
    );
    Ok(())
}
