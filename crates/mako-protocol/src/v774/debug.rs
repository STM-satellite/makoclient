//! Clientbound play packets a normal server rarely or never sends: the debug subscription
//! packets, game test highlight, tag query reply, test instance status, projectile power and
//! custom report details. Layouts are checked against the game's own encoding
//! (`traces/1.21.11-debug-packets` in mako-difftest); every array length is checked against the bytes left, so server data cannot make us
//! allocate or panic.

use std::io::Read;

use super::configuration::whole_body;
use super::nbt::{
    Nbt, read_network_nbt, read_optional_network_nbt, write_network_nbt, write_optional_network_nbt,
};
use super::play::BlockPos;
use super::{read_count, write_count};
use crate::codec::{
    read_bool, read_f32, read_f64, read_i32, read_i64, read_string, read_var_int, write_bool,
    write_f32, write_f64, write_i32, write_i64, write_string, write_var_int,
};
use crate::error::{Error, Result};
use crate::packet::Packet;

pub const MAX_DEBUG_NAME_CHARS: usize = 255;
pub const MAX_REPORT_DETAILS: usize = 32;
pub const MAX_REPORT_TITLE_CHARS: usize = 128;
pub const MAX_REPORT_DESCRIPTION_CHARS: usize = 4096;
/// Number of debug subscription types (0 to 15).
pub const DEBUG_SUBSCRIPTION_TYPES: i32 = 16;

fn read_pos(r: &mut &[u8]) -> Result<BlockPos> {
    Ok(BlockPos::from_packed(read_i64(r)?))
}

fn write_pos(out: &mut Vec<u8>, p: BlockPos) {
    write_i64(out, p.to_packed());
}

fn put_pos(out: &mut Vec<u8>, p: BlockPos) -> Result<()> {
    write_pos(out, p);
    Ok(())
}

fn put_var(out: &mut Vec<u8>, v: i32) -> Result<()> {
    write_var_int(out, v);
    Ok(())
}

fn read_opt<T>(r: &mut &[u8], f: impl FnOnce(&mut &[u8]) -> Result<T>) -> Result<Option<T>> {
    if read_bool(r)? {
        f(r).map(Some)
    } else {
        Ok(None)
    }
}

fn write_opt<T>(
    out: &mut Vec<u8>,
    v: &Option<T>,
    f: impl FnOnce(&mut Vec<u8>, &T) -> Result<()>,
) -> Result<()> {
    write_bool(out, v.is_some());
    if let Some(v) = v {
        f(out, v)?;
    }
    Ok(())
}

fn read_list<T>(
    r: &mut &[u8],
    min_bytes: usize,
    mut f: impl FnMut(&mut &[u8]) -> Result<T>,
) -> Result<Vec<T>> {
    let n = read_count(r, min_bytes)?;
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(f(r)?);
    }
    Ok(v)
}

fn write_list<T>(
    out: &mut Vec<u8>,
    v: &[T],
    mut f: impl FnMut(&mut Vec<u8>, &T) -> Result<()>,
) -> Result<()> {
    write_count(out, v.len())?;
    for x in v {
        f(out, x)?;
    }
    Ok(())
}

fn read_strings(r: &mut &[u8]) -> Result<Vec<String>> {
    read_list(r, 1, |s| {
        read_string(s, super::super::codec::MAX_STRING_CHARS)
    })
}

fn write_strings(out: &mut Vec<u8>, v: &[String]) -> Result<()> {
    write_list(out, v, |o, s| {
        write_string(o, s, super::super::codec::MAX_STRING_CHARS)
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathNode {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub walked_distance: f32,
    pub cost_malus: f32,
    pub closed: bool,
    pub node_type: i32,
    pub f: f32,
}

impl PathNode {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            x: read_i32(r)?,
            y: read_i32(r)?,
            z: read_i32(r)?,
            walked_distance: read_f32(r)?,
            cost_malus: read_f32(r)?,
            closed: read_bool(r)?,
            node_type: read_var_int(r)?,
            f: read_f32(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        write_i32(out, self.x);
        write_i32(out, self.y);
        write_i32(out, self.z);
        write_f32(out, self.walked_distance);
        write_f32(out, self.cost_malus);
        write_bool(out, self.closed);
        write_var_int(out, self.node_type);
        write_f32(out, self.f);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructurePiece {
    pub min: BlockPos,
    pub max: BlockPos,
    pub is_start: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructureInfo {
    pub min: BlockPos,
    pub max: BlockPos,
    pub pieces: Vec<StructurePiece>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BeeData {
    pub hive: Option<BlockPos>,
    pub flower: Option<BlockPos>,
    pub travel_ticks: i32,
    pub blacklisted_hives: Vec<BlockPos>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VillagerBrain {
    pub name: String,
    pub profession: String,
    pub xp: i32,
    pub health: f32,
    pub max_health: f32,
    pub inventory: String,
    pub wants_golem: bool,
    pub anger_level: i32,
    pub activities: Vec<String>,
    pub behaviors: Vec<String>,
    pub memories: Vec<String>,
    pub gossips: Vec<String>,
    pub pois: Vec<BlockPos>,
    pub potential_pois: Vec<BlockPos>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugGoal {
    pub priority: i32,
    pub running: bool,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EntityPath {
    pub reached: bool,
    pub next_block_index: i32,
    pub block_pos: BlockPos,
    pub nodes: Vec<PathNode>,
    pub target_nodes: Vec<PathNode>,
    pub open_set: Vec<PathNode>,
    pub closed_set: Vec<PathNode>,
    pub max_node_distance: f32,
}

/// The data of one debug subscription, by its subscription type id (0 to 15).
#[derive(Debug, Clone, PartialEq)]
pub enum DebugData {
    DedicatedServerTickTime,
    Bee(BeeData),
    VillagerBrain(Box<VillagerBrain>),
    Breeze {
        attack_target: Option<i32>,
        jump_target: Option<BlockPos>,
    },
    GoalSelectors(Vec<DebugGoal>),
    EntityPath(Box<EntityPath>),
    EntityBlockIntersection(i32),
    BeeHive {
        block_type: i32,
        occupants: i32,
        honey_level: i32,
        sedated: bool,
    },
    Poi {
        pos: BlockPos,
        poi_type: i32,
        free_tickets: i32,
    },
    RedstoneWireOrientation(i32),
    VillageSection,
    Raid(Vec<BlockPos>),
    Structure(Vec<StructureInfo>),
    GameEventListener(i32),
    NeighborUpdate(BlockPos),
    GameEvent {
        event: i32,
        x: f64,
        y: f64,
        z: f64,
    },
}

impl DebugData {
    pub fn subscription_type(&self) -> i32 {
        match self {
            Self::DedicatedServerTickTime => 0,
            Self::Bee(_) => 1,
            Self::VillagerBrain(_) => 2,
            Self::Breeze { .. } => 3,
            Self::GoalSelectors(_) => 4,
            Self::EntityPath(_) => 5,
            Self::EntityBlockIntersection(_) => 6,
            Self::BeeHive { .. } => 7,
            Self::Poi { .. } => 8,
            Self::RedstoneWireOrientation(_) => 9,
            Self::VillageSection => 10,
            Self::Raid(_) => 11,
            Self::Structure(_) => 12,
            Self::GameEventListener(_) => 13,
            Self::NeighborUpdate(_) => 14,
            Self::GameEvent { .. } => 15,
        }
    }

    fn read(r: &mut &[u8], kind: i32) -> Result<Self> {
        Ok(match kind {
            0 => Self::DedicatedServerTickTime,
            1 => Self::Bee(BeeData {
                hive: read_opt(r, read_pos)?,
                flower: read_opt(r, read_pos)?,
                travel_ticks: read_var_int(r)?,
                blacklisted_hives: read_list(r, 8, read_pos)?,
            }),
            2 => Self::VillagerBrain(Box::new(VillagerBrain {
                name: read_string(r, MAX_DEBUG_NAME_CHARS)?,
                profession: read_string(r, MAX_DEBUG_NAME_CHARS)?,
                xp: read_i32(r)?,
                health: read_f32(r)?,
                max_health: read_f32(r)?,
                inventory: read_string(r, super::super::codec::MAX_STRING_CHARS)?,
                wants_golem: read_bool(r)?,
                anger_level: read_i32(r)?,
                activities: read_strings(r)?,
                behaviors: read_strings(r)?,
                memories: read_strings(r)?,
                gossips: read_strings(r)?,
                pois: read_list(r, 8, read_pos)?,
                potential_pois: read_list(r, 8, read_pos)?,
            })),
            3 => Self::Breeze {
                attack_target: read_opt(r, |s| read_var_int(s))?,
                jump_target: read_opt(r, read_pos)?,
            },
            4 => Self::GoalSelectors(read_list(r, 3, |s| {
                Ok(DebugGoal {
                    priority: read_var_int(s)?,
                    running: read_bool(s)?,
                    name: read_string(s, MAX_DEBUG_NAME_CHARS)?,
                })
            })?),
            5 => Self::EntityPath(Box::new(EntityPath {
                reached: read_bool(r)?,
                next_block_index: read_i32(r)?,
                block_pos: read_pos(r)?,
                nodes: read_list(r, 30, PathNode::read)?,
                target_nodes: read_list(r, 30, PathNode::read)?,
                open_set: read_list(r, 30, PathNode::read)?,
                closed_set: read_list(r, 30, PathNode::read)?,
                max_node_distance: read_f32(r)?,
            })),
            6 => Self::EntityBlockIntersection(read_var_int(r)?),
            7 => Self::BeeHive {
                block_type: read_var_int(r)?,
                occupants: read_var_int(r)?,
                honey_level: read_var_int(r)?,
                sedated: read_bool(r)?,
            },
            8 => Self::Poi {
                pos: read_pos(r)?,
                poi_type: read_var_int(r)?,
                free_tickets: read_var_int(r)?,
            },
            9 => Self::RedstoneWireOrientation(read_var_int(r)?),
            10 => Self::VillageSection,
            11 => Self::Raid(read_list(r, 8, read_pos)?),
            12 => Self::Structure(read_list(r, 17, |s| {
                Ok(StructureInfo {
                    min: read_pos(s)?,
                    max: read_pos(s)?,
                    pieces: read_list(s, 17, |p| {
                        Ok(StructurePiece {
                            min: read_pos(p)?,
                            max: read_pos(p)?,
                            is_start: read_bool(p)?,
                        })
                    })?,
                })
            })?),
            13 => Self::GameEventListener(read_var_int(r)?),
            14 => Self::NeighborUpdate(read_pos(r)?),
            15 => Self::GameEvent {
                event: read_var_int(r)?,
                x: read_f64(r)?,
                y: read_f64(r)?,
                z: read_f64(r)?,
            },
            value => {
                return Err(Error::InvalidAction {
                    what: "debug subscription type",
                    value,
                });
            }
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        match self {
            Self::DedicatedServerTickTime | Self::VillageSection => {}
            Self::Bee(b) => {
                write_opt(out, &b.hive, |o, p| put_pos(o, *p))?;
                write_opt(out, &b.flower, |o, p| put_pos(o, *p))?;
                write_var_int(out, b.travel_ticks);
                write_list(out, &b.blacklisted_hives, |o, p| put_pos(o, *p))?;
            }
            Self::VillagerBrain(v) => {
                write_string(out, &v.name, MAX_DEBUG_NAME_CHARS)?;
                write_string(out, &v.profession, MAX_DEBUG_NAME_CHARS)?;
                write_i32(out, v.xp);
                write_f32(out, v.health);
                write_f32(out, v.max_health);
                write_string(out, &v.inventory, super::super::codec::MAX_STRING_CHARS)?;
                write_bool(out, v.wants_golem);
                write_i32(out, v.anger_level);
                write_strings(out, &v.activities)?;
                write_strings(out, &v.behaviors)?;
                write_strings(out, &v.memories)?;
                write_strings(out, &v.gossips)?;
                write_list(out, &v.pois, |o, p| put_pos(o, *p))?;
                write_list(out, &v.potential_pois, |o, p| put_pos(o, *p))?;
            }
            Self::Breeze {
                attack_target,
                jump_target,
            } => {
                write_opt(out, attack_target, |o, v| put_var(o, *v))?;
                write_opt(out, jump_target, |o, p| put_pos(o, *p))?;
            }
            Self::GoalSelectors(goals) => write_list(out, goals, |o, g| {
                write_var_int(o, g.priority);
                write_bool(o, g.running);
                write_string(o, &g.name, MAX_DEBUG_NAME_CHARS)
            })?,
            Self::EntityPath(p) => {
                write_bool(out, p.reached);
                write_i32(out, p.next_block_index);
                write_pos(out, p.block_pos);
                for set in [&p.nodes, &p.target_nodes, &p.open_set, &p.closed_set] {
                    write_list(out, set, |o, n| {
                        n.write(o);
                        Ok(())
                    })?;
                }
                write_f32(out, p.max_node_distance);
            }
            Self::EntityBlockIntersection(v)
            | Self::RedstoneWireOrientation(v)
            | Self::GameEventListener(v) => write_var_int(out, *v),
            Self::BeeHive {
                block_type,
                occupants,
                honey_level,
                sedated,
            } => {
                write_var_int(out, *block_type);
                write_var_int(out, *occupants);
                write_var_int(out, *honey_level);
                write_bool(out, *sedated);
            }
            Self::Poi {
                pos,
                poi_type,
                free_tickets,
            } => {
                write_pos(out, *pos);
                write_var_int(out, *poi_type);
                write_var_int(out, *free_tickets);
            }
            Self::Raid(v) => write_list(out, v, |o, p| put_pos(o, *p))?,
            Self::Structure(v) => write_list(out, v, |o, s| {
                write_pos(o, s.min);
                write_pos(o, s.max);
                write_list(o, &s.pieces, |o, p| {
                    write_pos(o, p.min);
                    write_pos(o, p.max);
                    write_bool(o, p.is_start);
                    Ok(())
                })
            })?,
            Self::NeighborUpdate(p) => write_pos(out, *p),
            Self::GameEvent { event, x, y, z } => {
                write_var_int(out, *event);
                write_f64(out, *x);
                write_f64(out, *y);
                write_f64(out, *z);
            }
        }
        Ok(())
    }
}

/// A subscription type plus an optional value: `None` means the server cleared it.
#[derive(Debug, Clone, PartialEq)]
pub struct DebugUpdate {
    pub subscription: i32,
    pub data: Option<DebugData>,
}

impl DebugUpdate {
    fn read(r: &mut &[u8]) -> Result<Self> {
        let subscription = read_var_int(r)?;
        let data = if read_bool(r)? {
            Some(DebugData::read(r, subscription)?)
        } else {
            None
        };
        if data.is_none() && !(0..DEBUG_SUBSCRIPTION_TYPES).contains(&subscription) {
            return Err(Error::InvalidAction {
                what: "debug subscription type",
                value: subscription,
            });
        }
        Ok(Self { subscription, data })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_var_int(out, self.subscription);
        write_bool(out, self.data.is_some());
        if let Some(d) = &self.data {
            if d.subscription_type() != self.subscription {
                return Err(Error::InvalidAction {
                    what: "debug subscription type",
                    value: self.subscription,
                });
            }
            d.write(out)?;
        }
        Ok(())
    }
}

pub mod clientbound {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    pub struct DebugBlockValue {
        pub pos: BlockPos,
        pub update: DebugUpdate,
    }

    impl Packet for DebugBlockValue {
        const ID: i32 = 0x1a;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_pos(out, self.pos);
            self.update.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    pos: read_pos(s)?,
                    update: DebugUpdate::read(s)?,
                })
            })
        }
    }

    /// The chunk position travels as one big-endian long, so Z comes before X on the wire.
    #[derive(Debug, Clone, PartialEq)]
    pub struct DebugChunkValue {
        pub chunk_x: i32,
        pub chunk_z: i32,
        pub update: DebugUpdate,
    }

    impl Packet for DebugChunkValue {
        const ID: i32 = 0x1b;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i32(out, self.chunk_z);
            write_i32(out, self.chunk_x);
            self.update.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let chunk_z = read_i32(s)?;
                let chunk_x = read_i32(s)?;
                Ok(Self {
                    chunk_x,
                    chunk_z,
                    update: DebugUpdate::read(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct DebugEntityValue {
        pub entity_id: i32,
        pub update: DebugUpdate,
    }

    impl Packet for DebugEntityValue {
        const ID: i32 = 0x1c;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.entity_id);
            self.update.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    entity_id: read_var_int(s)?,
                    update: DebugUpdate::read(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct DebugEvent {
        pub subscription: i32,
        pub data: DebugData,
    }

    impl Packet for DebugEvent {
        const ID: i32 = 0x1d;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.data.subscription_type());
            self.data.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let subscription = read_var_int(s)?;
                Ok(Self {
                    subscription,
                    data: DebugData::read(s, subscription)?,
                })
            })
        }
    }

    /// Server tick timing samples (sample type 0: full tick, server tick, tasks, idle, in
    /// nanoseconds). Only sent to operators.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct DebugSample {
        pub samples: Vec<i64>,
        pub sample_type: i32,
    }

    impl Packet for DebugSample {
        const ID: i32 = 0x1e;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_list(out, &self.samples, |o, v| {
                write_i64(o, *v);
                Ok(())
            })?;
            write_var_int(out, self.sample_type);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    samples: read_list(s, 8, |p| read_i64(p))?,
                    sample_type: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct GameTestHighlightPos {
        pub absolute: BlockPos,
        pub relative: BlockPos,
    }

    impl Packet for GameTestHighlightPos {
        const ID: i32 = 0x27;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_pos(out, self.absolute);
            write_pos(out, self.relative);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    absolute: read_pos(s)?,
                    relative: read_pos(s)?,
                })
            })
        }
    }

    /// Reply to a block or entity data query; `nbt` is `None` when the server sent an end tag.
    #[derive(Debug, Clone, PartialEq)]
    pub struct TagQuery {
        pub transaction_id: i32,
        pub nbt: Option<Nbt>,
    }

    impl Packet for TagQuery {
        const ID: i32 = 0x79;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.transaction_id);
            write_optional_network_nbt(out, self.nbt.as_ref())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    transaction_id: read_var_int(s)?,
                    nbt: read_optional_network_nbt(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct TestInstanceBlockStatus {
        pub status: Nbt,
        pub size: Option<[i32; 3]>,
    }

    impl Packet for TestInstanceBlockStatus {
        const ID: i32 = 0x7c;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_network_nbt(out, &self.status)?;
            write_opt(out, &self.size, |o, s| {
                for v in s {
                    write_var_int(o, *v);
                }
                Ok(())
            })
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    status: read_network_nbt(s)?,
                    size: read_opt(s, |p| {
                        Ok([read_var_int(p)?, read_var_int(p)?, read_var_int(p)?])
                    })?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct ProjectilePower {
        pub entity_id: i32,
        pub power: f64,
    }

    impl Packet for ProjectilePower {
        const ID: i32 = 0x85;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.entity_id);
            write_f64(out, self.power);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    entity_id: read_var_int(s)?,
                    power: read_f64(s)?,
                })
            })
        }
    }

    /// Extra lines the server wants in a crash report: up to 32 title and description pairs.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CustomReportDetails {
        pub details: Vec<(String, String)>,
    }

    impl Packet for CustomReportDetails {
        const ID: i32 = 0x86;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            if self.details.len() > MAX_REPORT_DETAILS {
                return Err(Error::TooManyEntries {
                    len: self.details.len(),
                    max: MAX_REPORT_DETAILS,
                });
            }
            write_list(out, &self.details, |o, (t, d)| {
                write_string(o, t, MAX_REPORT_TITLE_CHARS)?;
                write_string(o, d, MAX_REPORT_DESCRIPTION_CHARS)
            })
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let n = read_count(s, 2)?;
                if n > MAX_REPORT_DETAILS {
                    return Err(Error::TooManyEntries {
                        len: n,
                        max: MAX_REPORT_DETAILS,
                    });
                }
                let mut details = Vec::with_capacity(n);
                for _ in 0..n {
                    details.push((
                        read_string(s, MAX_REPORT_TITLE_CHARS)?,
                        read_string(s, MAX_REPORT_DESCRIPTION_CHARS)?,
                    ));
                }
                Ok(Self { details })
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::clientbound::*;
    use super::*;

    fn round_trip<P: Packet + PartialEq + std::fmt::Debug>(packet: P) {
        let encoded = packet.encode().unwrap();
        assert_eq!(P::decode(&encoded).unwrap(), packet);
    }

    fn pos(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos { x, y, z }
    }

    fn node(i: i32) -> PathNode {
        PathNode {
            x: i,
            y: -i,
            z: i * 3,
            walked_distance: 1.5,
            cost_malus: -1.0,
            closed: i % 2 == 0,
            node_type: 25,
            f: 7.25,
        }
    }

    fn every_data() -> Vec<DebugData> {
        vec![
            DebugData::DedicatedServerTickTime,
            DebugData::Bee(BeeData {
                hive: Some(pos(1, 2, 3)),
                flower: None,
                travel_ticks: 200,
                blacklisted_hives: vec![pos(-5, 64, 9), pos(0, 0, 0)],
            }),
            DebugData::VillagerBrain(Box::new(VillagerBrain {
                name: "Bob".into(),
                profession: "minecraft:farmer".into(),
                xp: 12,
                health: 19.5,
                max_health: 20.0,
                inventory: "2 bread".into(),
                wants_golem: true,
                anger_level: 3,
                activities: vec!["core".into(), "work".into()],
                behaviors: vec![],
                memories: vec!["home".into()],
                gossips: vec!["a".into(), "b".into(), "c".into()],
                pois: vec![pos(4, 5, 6)],
                potential_pois: vec![],
            })),
            DebugData::Breeze {
                attack_target: Some(77),
                jump_target: Some(pos(9, 9, 9)),
            },
            DebugData::GoalSelectors(vec![DebugGoal {
                priority: 2,
                running: true,
                name: "LookAtPlayerGoal".into(),
            }]),
            DebugData::EntityPath(Box::new(EntityPath {
                reached: false,
                next_block_index: 4,
                block_pos: pos(10, 70, -10),
                nodes: vec![node(1), node(2)],
                target_nodes: vec![node(3)],
                open_set: vec![],
                closed_set: vec![node(4)],
                max_node_distance: 16.0,
            })),
            DebugData::EntityBlockIntersection(2),
            DebugData::BeeHive {
                block_type: 5,
                occupants: 3,
                honey_level: 5,
                sedated: true,
            },
            DebugData::Poi {
                pos: pos(1, 1, 1),
                poi_type: 8,
                free_tickets: 1,
            },
            DebugData::RedstoneWireOrientation(11),
            DebugData::VillageSection,
            DebugData::Raid(vec![pos(1, 2, 3), pos(3, 2, 1)]),
            DebugData::Structure(vec![StructureInfo {
                min: pos(0, 0, 0),
                max: pos(15, 15, 15),
                pieces: vec![
                    StructurePiece {
                        min: pos(0, 0, 0),
                        max: pos(7, 7, 7),
                        is_start: true,
                    },
                    StructurePiece {
                        min: pos(8, 8, 8),
                        max: pos(15, 15, 15),
                        is_start: false,
                    },
                ],
            }]),
            DebugData::GameEventListener(8),
            DebugData::NeighborUpdate(pos(-1, -2, -3)),
            DebugData::GameEvent {
                event: 3,
                x: 1.5,
                y: -2.5,
                z: 1e9,
            },
        ]
    }

    #[test]
    fn every_subscription_type_round_trips_in_every_packet() {
        let all = every_data();
        assert_eq!(all.len(), DEBUG_SUBSCRIPTION_TYPES as usize);
        for (i, d) in all.into_iter().enumerate() {
            assert_eq!(d.subscription_type(), i as i32);
            for data in [Some(d.clone()), None] {
                let update = DebugUpdate {
                    subscription: i as i32,
                    data,
                };
                round_trip(DebugBlockValue {
                    pos: pos(100, -20, -300),
                    update: update.clone(),
                });
                round_trip(DebugChunkValue {
                    chunk_x: -4,
                    chunk_z: 9,
                    update: update.clone(),
                });
                round_trip(DebugEntityValue {
                    entity_id: 4242,
                    update,
                });
            }
            round_trip(DebugEvent {
                subscription: i as i32,
                data: d,
            });
        }
    }

    #[test]
    fn debug_bytes_are_byte_exact() {
        // Chunk value: Z (int) then X (int), then subscription 4, present, one goal:
        // priority 2, running, name "ab".
        let mut b = vec![
            0x1b, 0, 0, 0, 9, 0xff, 0xff, 0xff, 0xfc, 4, 1, 1, 2, 1, 2, b'a', b'b',
        ];
        let p = DebugChunkValue::decode(&b).unwrap();
        assert_eq!((p.chunk_x, p.chunk_z), (-4, 9));
        assert_eq!(
            p.update.data,
            Some(DebugData::GoalSelectors(vec![DebugGoal {
                priority: 2,
                running: true,
                name: "ab".into()
            }]))
        );
        assert_eq!(p.encode().unwrap(), b);
        b.push(0);
        assert!(DebugChunkValue::decode(&b).is_err());
    }

    #[test]
    fn hostile_debug_data_fails_without_panicking() {
        // Unknown subscription type, with and without a value.
        assert!(DebugEvent::decode(&[0x1d, 16]).is_err());
        assert!(DebugEntityValue::decode(&[0x1c, 1, 99, 0]).is_err());
        assert!(DebugEntityValue::decode(&[0x1c, 1, 99, 1]).is_err());
        // A lying array length.
        let mut lying = vec![0x1d, 11];
        write_var_int(&mut lying, i32::MAX);
        lying.extend_from_slice(&[0; 16]);
        assert!(matches!(
            DebugEvent::decode(&lying),
            Err(Error::TooManyEntries { max: 2, .. })
        ));
        let mut lying = vec![0x1e];
        write_var_int(&mut lying, 1 << 28);
        assert!(DebugSample::decode(&lying).is_err());
        // Truncations of every valid packet never panic.
        for d in every_data() {
            let bytes = DebugEvent {
                subscription: d.subscription_type(),
                data: d,
            }
            .encode()
            .unwrap();
            for cut in 0..bytes.len() {
                let _ = DebugEvent::decode(&bytes[..cut]);
            }
        }
        // A mismatched subscription type cannot be encoded.
        assert!(
            DebugEntityValue {
                entity_id: 1,
                update: DebugUpdate {
                    subscription: 0,
                    data: Some(DebugData::VillageSection)
                }
            }
            .encode()
            .is_err()
        );
    }

    #[test]
    fn small_packets_round_trip_and_match_bytes() {
        round_trip(DebugSample {
            samples: vec![1, 2, 3, i64::MAX],
            sample_type: 0,
        });
        round_trip(GameTestHighlightPos {
            absolute: pos(1, 2, 3),
            relative: pos(-1, -2, -3),
        });
        round_trip(ProjectilePower {
            entity_id: 12,
            power: -0.125,
        });
        round_trip(TagQuery {
            transaction_id: 5,
            nbt: Some(Nbt::String("x".into())),
        });
        round_trip(TagQuery {
            transaction_id: 5,
            nbt: None,
        });
        assert_eq!(
            TagQuery::decode(&[0x79, 7, 0]).unwrap(),
            TagQuery {
                transaction_id: 7,
                nbt: None
            }
        );
        round_trip(TestInstanceBlockStatus {
            status: Nbt::String("ok".into()),
            size: Some([3, 4, 5]),
        });
        round_trip(TestInstanceBlockStatus {
            status: Nbt::String("ok".into()),
            size: None,
        });
        round_trip(CustomReportDetails {
            details: vec![("a".into(), "b".into()), ("c".into(), "d".into())],
        });
        // Sample packet: three longs and type 0.
        let mut b = vec![0x1e, 3];
        for v in [1i64, 2, 3] {
            b.extend(v.to_be_bytes());
        }
        b.push(0);
        assert_eq!(DebugSample::decode(&b).unwrap().samples, vec![1, 2, 3]);
        // More than 32 report details is refused.
        let mut many = vec![0x86, 0x01, 33];
        for _ in 0..33 {
            many.extend([1, b'a', 1, b'b']);
        }
        assert!(CustomReportDetails::decode(&many).is_err());
        // Projectile power bytes.
        let mut b = vec![0x85, 0x01, 9];
        b.extend(1.0f64.to_be_bytes());
        assert_eq!(
            ProjectilePower::decode(&b).unwrap(),
            ProjectilePower {
                entity_id: 9,
                power: 1.0
            }
        );
    }
}
