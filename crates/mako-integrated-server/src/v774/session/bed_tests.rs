//! Sleeping against the recordings `20_bed_day` to `26_bed_gone` of
//! `mako-difftest/traces/1.21.11-survival-loop`.

use std::sync::Arc;

use mako_protocol::packet::{Packet, packet_id};
use mako_protocol::v774::hud::clientbound::Animate;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;
use mako_world_v774::{BlockRegistry, Dimension};

use super::*;
use crate::v774::world::{FlatBlocks, ServerWorld};

const BLOCKS: &[u8] = br#"{
    "minecraft:air": {"states": [{"id": 0, "default": true}]},
    "minecraft:grass_block": {"states": [{"id": 9, "default": true}]},
    "minecraft:dirt": {"states": [{"id": 10, "default": true}]},
    "minecraft:bedrock": {"states": [{"id": 85, "default": true}]},
    "minecraft:red_bed": {"states": [
        {"id": 100, "default": true, "properties": {"facing": "south", "occupied": "false", "part": "foot"}},
        {"id": 101, "properties": {"facing": "south", "occupied": "false", "part": "head"}},
        {"id": 102, "properties": {"facing": "south", "occupied": "true", "part": "foot"}},
        {"id": 103, "properties": {"facing": "south", "occupied": "true", "part": "head"}}
    ]}
}"#;

struct Room {
    session: Session,
    world: ServerWorld,
    bed: BlockPos,
}

fn room() -> Room {
    let config = ServerConfig {
        game_mode: GameMode::Survival,
        blocks: Arc::new(BlockRegistry::from_blocks_report(BLOCKS).unwrap()),
        ..Default::default()
    };
    let mut session = Session::new(config);
    let mut world = ServerWorld::flat(Dimension::OVERWORLD, FlatBlocks::default());
    let y = world.surface_y();
    assert!(world.set_block(0, y, 1, 100));
    assert!(world.set_block(0, y, 2, 101));
    session.position = [0.5, f64::from(y), 0.5];
    session.phase = Phase::Play;
    Room {
        session,
        world,
        bed: BlockPos { x: 0, y, z: 1 },
    }
}

fn at(time_of_day: i64) -> SleepConditions {
    SleepConditions {
        time_of_day,
        raining: false,
        thundering: false,
        monsters_near: false,
    }
}

/// A player asleep in the bed at the returned position, for the server's own tests.
pub(in crate::v774) fn sleeper() -> (ServerConfig, ServerWorld, Session, BlockPos) {
    let mut room = room();
    room.click(at(13_000));
    assert!(room.session.is_sleeping());
    (
        room.session.config.clone(),
        room.world,
        room.session,
        room.bed,
    )
}

/// The chat messages of `out` as (translation key, action bar).
fn said(out: &Output) -> Vec<(String, bool)> {
    out.own
        .iter()
        .filter(|p| packet_id(p).unwrap() == play_cb::SystemChat::ID)
        .map(|p| {
            let chat = play_cb::SystemChat::decode(p).unwrap();
            let Nbt::Compound(fields) = chat.content else {
                panic!("not a translation");
            };
            let Some((_, Nbt::String(key))) = fields.into_iter().next() else {
                panic!("no key");
            };
            (key, chat.action_bar)
        })
        .collect()
}

impl Room {
    fn click(&mut self, conditions: SleepConditions) -> Output {
        let mut out = Output::default();
        self.session
            .use_bed(&mut self.world, self.bed, conditions, &mut out)
            .unwrap();
        out
    }
}

#[test]
fn a_bed_by_day_only_sets_the_spawn() {
    let mut room = room();
    let out = room.click(at(1000));
    assert_eq!(
        said(&out),
        [
            ("block.minecraft.set_spawn".into(), false),
            ("block.minecraft.bed.no_sleep".into(), true)
        ]
    );
    assert!(!room.session.is_sleeping());
    assert_eq!(
        said(&room.click(at(1000))),
        [("block.minecraft.bed.no_sleep".into(), true)]
    );
}

/// What the real server answered to these beds (`1.21.11-bed-rules`): neither sets the spawn.
#[test]
fn a_covered_foot_or_a_taken_bed_turns_the_player_away() {
    let mut covered = room();
    let y = covered.bed.y;
    assert!(covered.world.set_block(0, y + 1, 1, 1));
    assert_eq!(
        said(&covered.click(at(13_000))),
        [("block.minecraft.bed.obstructed".into(), true)]
    );
    assert!(!covered.session.is_sleeping());

    let mut taken = room();
    assert!(taken.world.set_block(0, y, 2, 103));
    assert_eq!(
        said(&taken.click(at(13_000))),
        [("block.minecraft.bed.occupied".into(), true)]
    );
    assert!(!taken.session.is_sleeping());
}

#[test]
fn a_sleeper_gets_up_when_the_day_storm_thins() {
    assert!(!SleepConditions::day_again(6_000, true));
    assert!(SleepConditions::day_again(6_000, false));
    // A night that has just passed its last bed time does not wake anyone.
    assert!(!SleepConditions::day_again(23_550, false));
}

#[test]
fn a_night_in_bed_ends_after_a_hundred_ticks_beside_the_bed() {
    let mut room = room();
    room.click(at(13_000));
    assert!(room.session.is_sleeping());
    let y = room.bed.y;
    assert_eq!(room.world.block(0, y, 2), Some(103));
    let ticks = std::iter::from_fn(|| (!room.session.sleep_tick()).then_some(())).count();
    assert_eq!(ticks + 1, 100);
    let mut out = Output::default();
    room.session.wake(&mut room.world, &mut out).unwrap();
    assert!(!room.session.is_sleeping());
    assert_eq!(room.world.block(0, y, 2), Some(101));
    let animate = out
        .broadcast
        .iter()
        .find(|p| packet_id(p).unwrap() == Animate::ID)
        .unwrap();
    assert_eq!(Animate::decode(animate).unwrap().animation, 2);
    assert_eq!(room.session.position(), [-0.5, f64::from(y), 2.5]);
    assert_eq!(room.session.yaw, -90.0);
    assert_eq!(at(13_000).morning(), 24_000);
}

#[test]
fn monsters_and_distance_keep_a_player_up() {
    let mut room = room();
    let out = room.click(SleepConditions {
        monsters_near: true,
        ..at(13_000)
    });
    assert_eq!(
        said(&out).last().unwrap(),
        &("block.minecraft.bed.not_safe".into(), true)
    );
    room.session.position[0] += 5.0;
    room.session.bed_spawn = None;
    assert_eq!(
        said(&room.click(at(13_000))),
        [("block.minecraft.bed.too_far_away".into(), true)]
    );
    assert_eq!(room.session.bed_spawn(), None);
}

#[test]
fn death_returns_to_the_bed_until_it_is_gone() {
    let mut room = room();
    room.click(at(1000));
    let y = room.bed.y;
    let mut out = Output::default();
    let (place, yaw) = room
        .session
        .respawn_place(&mut room.world, &mut out)
        .unwrap();
    assert_eq!((place, yaw), ([-0.5, f64::from(y), 2.5], -90.0));
    room.world.set_block(0, y, 1, mako_world_v774::AIR);
    room.world.set_block(0, y, 2, mako_world_v774::AIR);
    let (place, _) = room
        .session
        .respawn_place(&mut room.world, &mut out)
        .unwrap();
    assert_eq!(place, room.world.spawn_point());
    let event = out
        .own
        .iter()
        .find(|p| packet_id(p).unwrap() == play_cb::GameEvent::ID)
        .unwrap();
    assert_eq!(play_cb::GameEvent::decode(event).unwrap().reason, 0);
    assert_eq!(room.session.bed_spawn(), None);
}
