//! Beds: lying down, the spawn point they set and getting up (`1.21.11-survival-loop`).

use mako_physics_v774::Direction;
use mako_protocol::v774::hud::clientbound::Animate;
use mako_protocol::v774::metadata::clientbound::SetEntityData;
use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::clientbound as play_cb;

use super::{Output, Session, SessionError};
use crate::v774::placement::state_with;
use crate::v774::world::ServerWorld;

/// How long a player lies in bed before the night is over.
const SLEEP_TICKS: u32 = 100;
const DATA_POSE: u8 = 6;
const DATA_SLEEPING_POS: u8 = 14;
const POSE_STANDING: i32 = 0;
const POSE_SLEEPING: i32 = 2;
const ANIMATION_SWING: u8 = 0;
const ANIMATION_WAKE: u8 = 2;
const DAY: i64 = 24_000;
/// The times of day a bed can be slept in, in clear weather and in rain (the Wiki's Bed page).
const NIGHT: std::ops::RangeInclusive<i64> = 12_542..=23_459;
const RAINY_NIGHT: std::ops::RangeInclusive<i64> = 12_010..=23_991;

impl SleepConditions {
    /// Whether it is plainly day again for a sleeper, with no storm dark enough to sleep
    /// through (`dark_storm` is `Weather::dark_enough_to_sleep`).
    pub fn day_again(time_of_day: i64, dark_storm: bool) -> bool {
        !dark_storm && !RAINY_NIGHT.contains(&time_of_day.rem_euclid(DAY))
    }
}

/// The bed a player lies in, by the position of its head.
#[derive(Debug, Clone, Copy)]
pub struct Sleep {
    head: BlockPos,
    ticks: u32,
}

/// What the server knows that decides whether a player may sleep.
#[derive(Debug, Clone, Copy)]
pub struct SleepConditions {
    pub time_of_day: i64,
    pub raining: bool,
    pub thundering: bool,
    pub monsters_near: bool,
}

impl SleepConditions {
    fn night(&self) -> bool {
        let time = self.time_of_day.rem_euclid(DAY);
        self.thundering || NIGHT.contains(&time) || (self.raining && RAINY_NIGHT.contains(&time))
    }

    /// The next morning.
    pub fn morning(&self) -> i64 {
        (self.time_of_day.div_euclid(DAY) + 1) * DAY
    }
}

fn horizontal(name: &str) -> Option<Direction> {
    match name {
        "north" => Some(Direction::North),
        "south" => Some(Direction::South),
        "west" => Some(Direction::West),
        "east" => Some(Direction::East),
        _ => None,
    }
}

impl Session {
    /// The head and the facing of the bed with a half at `at`.
    fn bed_at(&self, world: &mut ServerWorld, at: BlockPos) -> Option<(BlockPos, Direction)> {
        let blocks = &self.config.blocks;
        let state = world.block(at.x, at.y, at.z)?;
        if !blocks.short_name(state)?.ends_with("_bed") {
            return None;
        }
        let facing = horizontal(blocks.property(state, "facing")?)?;
        let head = if blocks.property(state, "part") == Some("head") {
            at
        } else {
            let (dx, _, dz) = facing.offset();
            BlockPos {
                x: at.x + dx,
                y: at.y,
                z: at.z + dz,
            }
        };
        Some((head, facing))
    }

    fn foot(head: BlockPos, facing: Direction) -> BlockPos {
        let (dx, _, dz) = facing.offset();
        BlockPos {
            x: head.x - dx,
            y: head.y,
            z: head.z - dz,
        }
    }

    /// A place to stand beside the bed and the yaw that looks at it, `None` when there is no
    /// room (the order fits the recorded bed, which faces south and is left to the west).
    fn beside_bed(&self, world: &mut ServerWorld, head: BlockPos) -> Option<([f64; 3], f32)> {
        let (head, facing) = self.bed_at(world, head)?;
        let foot = Self::foot(head, facing);
        let (fx, _, fz) = facing.offset();
        let (sx, sz) = (-fz, fx);
        let candidates = [
            (head.x + sx, head.z + sz, (-sx, -sz)),
            (foot.x + sx, foot.z + sz, (-sx, -sz)),
            (head.x - sx, head.z - sz, (sx, sz)),
            (foot.x - sx, foot.z - sz, (sx, sz)),
            (foot.x - fx, foot.z - fz, (fx, fz)),
            (head.x + fx, head.z + fz, (-fx, -fz)),
        ];
        let blocks = self.config.blocks.clone();
        let mut free = |x: i32, y: i32, z: i32| {
            world
                .block(x, y, z)
                .is_some_and(|state| state == mako_world_v774::AIR || blocks.is_replaceable(state))
        };
        let (x, z, look) = candidates.into_iter().find(|&(x, z, _)| {
            free(x, head.y, z) && free(x, head.y + 1, z) && !free(x, head.y - 1, z)
        })?;
        let yaw = f64::from(-look.0).atan2(f64::from(look.1)).to_degrees() as f32;
        Some((
            [f64::from(x) + 0.5, f64::from(head.y), f64::from(z) + 0.5],
            yaw,
        ))
    }

    fn say(out: &mut Output, key: &str, action_bar: bool) -> Result<(), SessionError> {
        out.send(&play_cb::SystemChat {
            content: Nbt::Compound(vec![("translate".into(), Nbt::String(key.into()))]),
            action_bar,
        })
    }

    fn set_occupied(
        &mut self,
        world: &mut ServerWorld,
        head: BlockPos,
        occupied: bool,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        let Some((head, facing)) = self.bed_at(world, head) else {
            return Ok(());
        };
        for part in [head, Self::foot(head, facing)] {
            let state = world.block(part.x, part.y, part.z).and_then(|state| {
                state_with(
                    &self.config.blocks,
                    state,
                    &[("occupied", if occupied { "true" } else { "false" })],
                )
            });
            if let Some(state) = state {
                self.change_block(part, state, world, out)?;
            }
        }
        Ok(())
    }

    fn send_pose(
        &mut self,
        pose: i32,
        bed: Option<BlockPos>,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        out.send_all(&SetEntityData {
            entity_id: self.entity_id,
            entries: vec![
                EntityDataEntry {
                    index: DATA_POSE,
                    value: EntityDataValue::Pose(pose),
                },
                EntityDataEntry {
                    index: DATA_SLEEPING_POS,
                    value: EntityDataValue::OptionalBlockPos(bed),
                },
            ],
        })
    }

    /// A use click on a bed: it becomes the spawn point, and the player lies down at night.
    pub fn use_bed(
        &mut self,
        world: &mut ServerWorld,
        clicked: BlockPos,
        conditions: SleepConditions,
        out: &mut Output,
    ) -> Result<(), SessionError> {
        if self.vitals.dead || self.sleep.is_some() {
            return Ok(());
        }
        let Some((head, facing)) = self.bed_at(world, clicked) else {
            return Ok(());
        };
        out.send_all(&Animate {
            entity_id: self.entity_id,
            animation: ANIMATION_SWING,
        })?;
        let near = [head, Self::foot(head, facing)].iter().any(|part| {
            (self.position[0] - f64::from(part.x) - 0.5).abs() <= 3.0
                && (self.position[1] - f64::from(part.y)).abs() <= 2.0
                && (self.position[2] - f64::from(part.z) - 0.5).abs() <= 3.0
        });
        if !near {
            return Self::say(out, "block.minecraft.bed.too_far_away", true);
        }
        let covered = [head, Self::foot(head, facing)].iter().any(|part| {
            world
                .block(part.x, part.y + 1, part.z)
                .is_some_and(|state| {
                    self.config.blocks.render_class(state)
                        == mako_world_v774::BlockRenderClass::Opaque
                })
        });
        if covered {
            return Self::say(out, "block.minecraft.bed.obstructed", true);
        }
        let taken = world
            .block(head.x, head.y, head.z)
            .is_some_and(|state| self.config.blocks.property(state, "occupied") == Some("true"));
        if taken {
            return Self::say(out, "block.minecraft.bed.occupied", true);
        }
        let spawn = [head.x, head.y, head.z];
        if self.bed_spawn != Some(spawn) {
            self.bed_spawn = Some(spawn);
            Self::say(out, "block.minecraft.set_spawn", false)?;
        }
        if !conditions.night() {
            return Self::say(out, "block.minecraft.bed.no_sleep", true);
        }
        if conditions.monsters_near && self.vulnerable() {
            return Self::say(out, "block.minecraft.bed.not_safe", true);
        }
        self.set_occupied(world, head, true, out)?;
        self.sleep = Some(Sleep { head, ticks: 0 });
        self.position = [
            f64::from(head.x) + 0.5,
            f64::from(head.y) + 0.6875,
            f64::from(head.z) + 0.5,
        ];
        self.vitals.reset_fall();
        self.send_pose(POSE_SLEEPING, Some(head), out)
    }

    /// One tick in bed. True once the player has slept long enough for the night to end.
    pub fn sleep_tick(&mut self) -> bool {
        let Some(sleep) = &mut self.sleep else {
            return false;
        };
        sleep.ticks = sleep.ticks.saturating_add(1);
        sleep.ticks >= SLEEP_TICKS
    }

    /// Whether the bed under a sleeping player is gone.
    pub fn bed_broken(&self, world: &mut ServerWorld) -> bool {
        self.sleep
            .is_some_and(|sleep| self.bed_at(world, sleep.head).is_none())
    }

    pub fn is_sleeping(&self) -> bool {
        self.sleep.is_some()
    }

    /// Gets the player out of bed and onto the floor beside it.
    pub fn wake(&mut self, world: &mut ServerWorld, out: &mut Output) -> Result<(), SessionError> {
        let Some(sleep) = self.sleep.take() else {
            return Ok(());
        };
        out.send_all(&Animate {
            entity_id: self.entity_id,
            animation: ANIMATION_WAKE,
        })?;
        self.set_occupied(world, sleep.head, false, out)?;
        if let Some((position, yaw)) = self.beside_bed(world, sleep.head) {
            self.position = position;
            self.yaw = yaw;
            self.pitch = 0.0;
        }
        self.last_move = None;
        self.send_position(out)?;
        self.send_pose(POSE_STANDING, None, out)
    }

    /// Where the player comes back after a death: beside the bed, or the world's spawn when
    /// the bed is gone or walled in, which the client is told.
    pub(super) fn respawn_place(
        &mut self,
        world: &mut ServerWorld,
        out: &mut Output,
    ) -> Result<([f64; 3], f32), SessionError> {
        if let Some([x, y, z]) = self.bed_spawn {
            if let Some(place) = self.beside_bed(world, BlockPos { x, y, z }) {
                return Ok(place);
            }
            self.bed_spawn = None;
            out.send(&play_cb::GameEvent {
                reason: GAME_EVENT_NO_RESPAWN_BLOCK,
                value: 0.0,
            })?;
        }
        Ok((world.spawn_point(), 0.0))
    }
}

const GAME_EVENT_NO_RESPAWN_BLOCK: u8 = 0;
