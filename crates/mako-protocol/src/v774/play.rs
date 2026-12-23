use std::io::Read;

use super::chunk::{ChunkBiomes, ChunkData, LightData, UnloadChunk};
use super::configuration::whole_body;
use super::hud::{SoundHolder, read_opt_nbt, write_opt_nbt};
use super::login;
use super::metadata::Particle;
use super::nbt::{Nbt, read_network_nbt, read_optional_network_nbt, write_network_nbt};
use super::{read_count, write_count};
use crate::codec::{
    MAX_STRING_CHARS, read_bool, read_f32, read_f64, read_i8, read_i16, read_i32, read_i64,
    read_remaining, read_string, read_u8, read_uuid, read_var_int, read_var_long, write_bool,
    write_f32, write_f64, write_i8, write_i16, write_i32, write_i64, write_string, write_u8,
    write_uuid, write_var_int, write_var_long,
};
use crate::error::{Error, Result};
use crate::packet::{Packet, packet_id};

pub const MAX_CHAT_COMMAND_CHARS: usize = 256;
pub const MAX_PLUGIN_MESSAGE_BYTES: usize = 1 << 20;
pub const MAX_MAP_COLORS: usize = 128 * 128;
pub const MAX_BOOK_PAGES: usize = 100;
pub const MAX_BOOK_PAGE_CHARS: usize = 8191;
pub const MAX_BOOK_TITLE_CHARS: usize = 32;
pub const MAX_SIGN_LINE_CHARS: usize = 384;

pub const COMMAND_NODE_ROOT: u8 = 0;
pub const COMMAND_NODE_LITERAL: u8 = 1;
pub const COMMAND_NODE_ARGUMENT: u8 = 2;

fn bounded_count(r: &mut &[u8], max: usize) -> Result<usize> {
    let n = read_var_int(r)?;
    usize::try_from(n)
        .ok()
        .filter(|&v| v <= max)
        .ok_or(Error::TooManyEntries {
            len: n.max(0) as usize,
            max,
        })
}

fn check_len(len: usize, max: usize) -> Result<i32> {
    if len > max {
        return Err(Error::TooManyEntries { len, max });
    }
    Ok(len as i32)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl BlockPos {
    pub const fn from_packed(raw: i64) -> Self {
        Self {
            x: (raw >> 38) as i32,
            z: ((raw << 26) >> 38) as i32,
            y: ((raw << 52) >> 52) as i32,
        }
    }

    pub const fn to_packed(self) -> i64 {
        ((self.x as i64 & 0x3ff_ffff) << 38)
            | ((self.z as i64 & 0x3ff_ffff) << 12)
            | (self.y as i64 & 0xfff)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SectionPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl SectionPos {
    pub const fn from_packed(raw: i64) -> Self {
        Self {
            x: (raw >> 42) as i32,
            z: ((raw << 22) >> 42) as i32,
            y: ((raw << 44) >> 44) as i32,
        }
    }

    pub const fn to_packed(self) -> i64 {
        ((self.x as i64 & 0x3f_ffff) << 42)
            | ((self.z as i64 & 0x3f_ffff) << 20)
            | (self.y as i64 & 0xf_ffff)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionBlockChange {
    pub x: u8,
    pub y: u8,
    pub z: u8,
    pub state: u32,
}

impl SectionBlockChange {
    fn read(r: &mut &[u8]) -> Result<Self> {
        let raw = read_var_long(r)? as u64;
        let state = u32::try_from(raw >> 12).map_err(|_| Error::InvalidBlockState(i32::MAX))?;
        let pos = (raw & 0xfff) as u16;
        Ok(Self {
            x: ((pos >> 8) & 15) as u8,
            z: ((pos >> 4) & 15) as u8,
            y: (pos & 15) as u8,
            state,
        })
    }

    fn write(self, out: &mut Vec<u8>) {
        let raw = ((u64::from(self.state) << 12)
            | (u64::from(self.x & 15) << 8)
            | (u64::from(self.z & 15) << 4)
            | u64::from(self.y & 15)) as i64;
        write_var_long(out, raw);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalPos {
    pub dimension: String,
    pub position: i64,
}

impl GlobalPos {
    pub const fn block_pos(&self) -> BlockPos {
        BlockPos::from_packed(self.position)
    }

    pub(super) fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            dimension: read_string(r, MAX_STRING_CHARS)?,
            position: read_i64(r)?,
        })
    }

    pub(super) fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_string(out, &self.dimension, MAX_STRING_CHARS)?;
        write_i64(out, self.position);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnInfo {
    pub dimension_type: i32,
    pub dimension: String,
    pub hashed_seed: i64,
    pub game_mode: i8,
    pub previous_game_mode: u8,
    pub debug: bool,
    pub flat: bool,
    pub death: Option<GlobalPos>,
    pub portal_cooldown: i32,
    pub sea_level: i32,
}

impl SpawnInfo {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            dimension_type: read_var_int(r)?,
            dimension: read_string(r, MAX_STRING_CHARS)?,
            hashed_seed: read_i64(r)?,
            game_mode: read_i8(r)?,
            previous_game_mode: read_u8(r)?,
            debug: read_bool(r)?,
            flat: read_bool(r)?,
            death: if read_bool(r)? {
                Some(GlobalPos::read(r)?)
            } else {
                None
            },
            portal_cooldown: read_var_int(r)?,
            sea_level: read_var_int(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_var_int(out, self.dimension_type);
        write_string(out, &self.dimension, MAX_STRING_CHARS)?;
        write_i64(out, self.hashed_seed);
        write_i8(out, self.game_mode);
        write_u8(out, self.previous_game_mode);
        write_bool(out, self.debug);
        write_bool(out, self.flat);
        write_bool(out, self.death.is_some());
        if let Some(death) = &self.death {
            death.write(out)?;
        }
        write_var_int(out, self.portal_cooldown);
        write_var_int(out, self.sea_level);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CommandProperties {
    None,
    Float { min: Option<f32>, max: Option<f32> },
    Double { min: Option<f64>, max: Option<f64> },
    Int { min: Option<i32>, max: Option<i32> },
    Long { min: Option<i64>, max: Option<i64> },
    StringMode(i32),
    Entity(u8),
    ScoreHolder(u8),
    Time(i32),
    Registry(String),
}

fn command_parser_has_properties(parser: i32) -> bool {
    matches!(parser, 1..=6 | 31 | 43 | 44..=48)
}

fn read_command_properties(r: &mut &[u8], parser: i32) -> Result<CommandProperties> {
    Ok(match parser {
        1 => {
            let flags = read_u8(r)?;
            CommandProperties::Float {
                min: if flags & 1 != 0 {
                    Some(read_f32(r)?)
                } else {
                    None
                },
                max: if flags & 2 != 0 {
                    Some(read_f32(r)?)
                } else {
                    None
                },
            }
        }
        2 => {
            let flags = read_u8(r)?;
            CommandProperties::Double {
                min: if flags & 1 != 0 {
                    Some(read_f64(r)?)
                } else {
                    None
                },
                max: if flags & 2 != 0 {
                    Some(read_f64(r)?)
                } else {
                    None
                },
            }
        }
        3 => {
            let flags = read_u8(r)?;
            CommandProperties::Int {
                min: if flags & 1 != 0 {
                    Some(read_i32(r)?)
                } else {
                    None
                },
                max: if flags & 2 != 0 {
                    Some(read_i32(r)?)
                } else {
                    None
                },
            }
        }
        4 => {
            let flags = read_u8(r)?;
            CommandProperties::Long {
                min: if flags & 1 != 0 {
                    Some(read_i64(r)?)
                } else {
                    None
                },
                max: if flags & 2 != 0 {
                    Some(read_i64(r)?)
                } else {
                    None
                },
            }
        }
        5 => CommandProperties::StringMode(read_var_int(r)?),
        6 => CommandProperties::Entity(read_u8(r)?),
        31 => CommandProperties::ScoreHolder(read_u8(r)?),
        43 => CommandProperties::Time(read_i32(r)?),
        44..=48 => CommandProperties::Registry(read_string(r, MAX_STRING_CHARS)?),
        _ => CommandProperties::None,
    })
}

fn write_command_properties(
    out: &mut Vec<u8>,
    parser: i32,
    properties: &CommandProperties,
) -> Result<()> {
    match (parser, properties) {
        (1, CommandProperties::Float { min, max }) => {
            write_u8(out, u8::from(min.is_some()) | u8::from(max.is_some()) << 1);
            if let Some(v) = min {
                write_f32(out, *v);
            }
            if let Some(v) = max {
                write_f32(out, *v);
            }
            Ok(())
        }
        (2, CommandProperties::Double { min, max }) => {
            write_u8(out, u8::from(min.is_some()) | u8::from(max.is_some()) << 1);
            if let Some(v) = min {
                write_f64(out, *v);
            }
            if let Some(v) = max {
                write_f64(out, *v);
            }
            Ok(())
        }
        (3, CommandProperties::Int { min, max }) => {
            write_u8(out, u8::from(min.is_some()) | u8::from(max.is_some()) << 1);
            if let Some(v) = min {
                write_i32(out, *v);
            }
            if let Some(v) = max {
                write_i32(out, *v);
            }
            Ok(())
        }
        (4, CommandProperties::Long { min, max }) => {
            write_u8(out, u8::from(min.is_some()) | u8::from(max.is_some()) << 1);
            if let Some(v) = min {
                write_i64(out, *v);
            }
            if let Some(v) = max {
                write_i64(out, *v);
            }
            Ok(())
        }
        (5, CommandProperties::StringMode(mode)) => {
            write_var_int(out, *mode);
            Ok(())
        }
        (6, CommandProperties::Entity(flags)) | (31, CommandProperties::ScoreHolder(flags)) => {
            write_u8(out, *flags);
            Ok(())
        }
        (43, CommandProperties::Time(min)) => {
            write_i32(out, *min);
            Ok(())
        }
        (44..=48, CommandProperties::Registry(registry)) => {
            write_string(out, registry, MAX_STRING_CHARS)
        }
        (parser, CommandProperties::None) if !command_parser_has_properties(parser) => Ok(()),
        _ => Err(Error::InvalidAction {
            what: "command properties",
            value: parser,
        }),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandNode {
    pub kind: u8,
    pub executable: bool,
    pub restricted: bool,
    pub children: Vec<i32>,
    pub redirect: Option<i32>,
    pub name: Option<String>,
    pub parser: Option<i32>,
    pub properties: CommandProperties,
    pub suggestion: Option<String>,
}

impl CommandNode {
    fn read(r: &mut &[u8]) -> Result<Self> {
        let flags = read_u8(r)?;
        let kind = flags & 3;
        if kind > COMMAND_NODE_ARGUMENT {
            return Err(Error::InvalidAction {
                what: "command node kind",
                value: i32::from(kind),
            });
        }
        let count = read_count(r, 1)?;
        let mut children = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            children.push(read_var_int(r)?);
        }
        let redirect = if flags & 8 != 0 {
            Some(read_var_int(r)?)
        } else {
            None
        };
        let mut node = Self {
            kind,
            executable: flags & 4 != 0,
            restricted: flags & 32 != 0,
            children,
            redirect,
            name: None,
            parser: None,
            properties: CommandProperties::None,
            suggestion: None,
        };
        match kind {
            COMMAND_NODE_LITERAL => {
                node.name = Some(read_string(r, MAX_STRING_CHARS)?);
            }
            COMMAND_NODE_ARGUMENT => {
                node.name = Some(read_string(r, MAX_STRING_CHARS)?);
                let parser = read_var_int(r)?;
                node.parser = Some(parser);
                node.properties = read_command_properties(r, parser)?;
                if flags & 16 != 0 {
                    node.suggestion = Some(read_string(r, MAX_STRING_CHARS)?);
                }
            }
            _ => {}
        }
        Ok(node)
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        if self.kind > COMMAND_NODE_ARGUMENT {
            return Err(Error::InvalidAction {
                what: "command node kind",
                value: i32::from(self.kind),
            });
        }
        let mut flags = self.kind;
        if self.executable {
            flags |= 4;
        }
        if self.redirect.is_some() {
            flags |= 8;
        }
        if self.kind == COMMAND_NODE_ARGUMENT && self.suggestion.is_some() {
            flags |= 16;
        }
        if self.restricted {
            flags |= 32;
        }
        write_u8(out, flags);
        write_count(out, self.children.len())?;
        for &child in &self.children {
            write_var_int(out, child);
        }
        if let Some(redirect) = self.redirect {
            write_var_int(out, redirect);
        }
        match self.kind {
            COMMAND_NODE_LITERAL | COMMAND_NODE_ARGUMENT => {
                let name = self.name.as_ref().ok_or(Error::InvalidAction {
                    what: "command node name",
                    value: i32::from(self.kind),
                })?;
                write_string(out, name, MAX_STRING_CHARS)?;
                if self.kind == COMMAND_NODE_ARGUMENT {
                    let parser = self.parser.ok_or(Error::InvalidAction {
                        what: "command parser",
                        value: i32::from(self.kind),
                    })?;
                    write_var_int(out, parser);
                    write_command_properties(out, parser, &self.properties)?;
                    if let Some(suggestion) = &self.suggestion {
                        write_string(out, suggestion, MAX_STRING_CHARS)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

pub mod clientbound {
    use super::*;

    macro_rules! empty_packet {
        ($name:ident, $id:expr) => {
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $name;

            impl Packet for $name {
                const ID: i32 = $id;

                fn encode_body(&self, _out: &mut Vec<u8>) -> Result<()> {
                    Ok(())
                }

                fn decode_body<R: Read>(_r: &mut R) -> Result<Self> {
                    Ok(Self)
                }
            }
        };
    }

    empty_packet!(BundleDelimiter, 0x00);
    empty_packet!(ChunkBatchStart, 0x0c);
    empty_packet!(StartConfiguration, 0x74);

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Login {
        pub entity_id: i32,
        pub hardcore: bool,
        pub world_names: Vec<String>,
        pub max_players: i32,
        pub view_distance: i32,
        pub simulation_distance: i32,
        pub reduced_debug_info: bool,
        pub respawn_screen: bool,
        pub limited_crafting: bool,
        pub spawn: SpawnInfo,
        pub enforces_secure_chat: bool,
    }

    impl Packet for Login {
        const ID: i32 = 0x30;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i32(out, self.entity_id);
            write_bool(out, self.hardcore);
            write_count(out, self.world_names.len())?;
            for name in &self.world_names {
                write_string(out, name, MAX_STRING_CHARS)?;
            }
            write_var_int(out, self.max_players);
            write_var_int(out, self.view_distance);
            write_var_int(out, self.simulation_distance);
            write_bool(out, self.reduced_debug_info);
            write_bool(out, self.respawn_screen);
            write_bool(out, self.limited_crafting);
            self.spawn.write(out)?;
            write_bool(out, self.enforces_secure_chat);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let entity_id = read_i32(s)?;
                let hardcore = read_bool(s)?;
                let count = read_count(s, 1)?;
                let mut world_names = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    world_names.push(read_string(s, MAX_STRING_CHARS)?);
                }
                Ok(Self {
                    entity_id,
                    hardcore,
                    world_names,
                    max_players: read_var_int(s)?,
                    view_distance: read_var_int(s)?,
                    simulation_distance: read_var_int(s)?,
                    reduced_debug_info: read_bool(s)?,
                    respawn_screen: read_bool(s)?,
                    limited_crafting: read_bool(s)?,
                    spawn: SpawnInfo::read(s)?,
                    enforces_secure_chat: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct SyncPosition {
        pub teleport_id: i32,
        pub position: [f64; 3],
        pub motion: [f64; 3],
        pub yaw: f32,
        pub pitch: f32,
        pub relative: u32,
    }

    impl Packet for SyncPosition {
        const ID: i32 = 0x46;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.teleport_id);
            for v in self.position.into_iter().chain(self.motion) {
                write_f64(out, v);
            }
            write_f32(out, self.yaw);
            write_f32(out, self.pitch);
            write_i32(out, self.relative as i32);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    teleport_id: read_var_int(s)?,
                    position: [read_f64(s)?, read_f64(s)?, read_f64(s)?],
                    motion: [read_f64(s)?, read_f64(s)?, read_f64(s)?],
                    yaw: read_f32(s)?,
                    pitch: read_f32(s)?,
                    relative: read_i32(s)? as u32,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct KeepAlive {
        pub id: i64,
    }

    impl Packet for KeepAlive {
        const ID: i32 = 0x2b;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i64(out, self.id);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| Ok(Self { id: read_i64(s)? }))
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Ping {
        pub id: i32,
    }

    impl Packet for Ping {
        const ID: i32 = 0x3b;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i32(out, self.id);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| Ok(Self { id: read_i32(s)? }))
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Disconnect {
        pub reason: Nbt,
    }

    impl Packet for Disconnect {
        const ID: i32 = 0x20;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_network_nbt(out, &self.reason)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    reason: read_network_nbt(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct SystemChat {
        pub content: Nbt,
        pub action_bar: bool,
    }

    impl Packet for SystemChat {
        const ID: i32 = 0x77;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_network_nbt(out, &self.content)?;
            write_bool(out, self.action_bar);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    content: read_network_nbt(s)?,
                    action_bar: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ChunkBatchFinished {
        pub size: i32,
    }

    impl Packet for ChunkBatchFinished {
        const ID: i32 = 0x0b;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.size);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    size: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct BlockEntityData {
        pub location: BlockPos,
        pub kind: i32,
        pub data: Option<Nbt>,
    }

    impl Packet for BlockEntityData {
        const ID: i32 = 0x06;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i64(out, self.location.to_packed());
            write_var_int(out, self.kind);
            match &self.data {
                Some(tag) => write_network_nbt(out, tag)?,
                None => write_u8(out, 0),
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    location: BlockPos::from_packed(read_i64(s)?),
                    kind: read_var_int(s)?,
                    data: read_optional_network_nbt(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct BlockUpdate {
        pub location: BlockPos,
        pub block_state: i32,
    }

    impl Packet for BlockUpdate {
        const ID: i32 = 0x08;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i64(out, self.location.to_packed());
            write_var_int(out, self.block_state);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    location: BlockPos::from_packed(read_i64(s)?),
                    block_state: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct GameEvent {
        pub reason: u8,
        pub value: f32,
    }

    impl Packet for GameEvent {
        const ID: i32 = 0x26;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_u8(out, self.reason);
            write_f32(out, self.value);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    reason: read_u8(s)?,
                    value: read_f32(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct UpdateLight {
        pub chunk_x: i32,
        pub chunk_z: i32,
        pub light: LightData,
    }

    impl Packet for UpdateLight {
        const ID: i32 = 0x2f;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.chunk_x);
            write_var_int(out, self.chunk_z);
            self.light.write(out);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    chunk_x: read_var_int(s)?,
                    chunk_z: read_var_int(s)?,
                    light: LightData::read(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct PlayerAbilities {
        pub flags: i8,
        pub flying_speed: f32,
        pub walking_speed: f32,
    }

    impl Packet for PlayerAbilities {
        const ID: i32 = 0x3e;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i8(out, self.flags);
            write_f32(out, self.flying_speed);
            write_f32(out, self.walking_speed);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    flags: read_i8(s)?,
                    flying_speed: read_f32(s)?,
                    walking_speed: read_f32(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Respawn {
        pub spawn: SpawnInfo,
        pub copy_metadata: u8,
    }

    impl Packet for Respawn {
        const ID: i32 = 0x50;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.spawn.write(out)?;
            write_u8(out, self.copy_metadata);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    spawn: SpawnInfo::read(s)?,
                    copy_metadata: read_u8(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct SectionBlocksUpdate {
        pub section: SectionPos,
        pub records: Vec<SectionBlockChange>,
    }

    impl Packet for SectionBlocksUpdate {
        const ID: i32 = 0x52;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i64(out, self.section.to_packed());
            write_count(out, self.records.len())?;
            for record in &self.records {
                record.write(out);
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let section = SectionPos::from_packed(read_i64(s)?);
                // A section has 4096 blocks, but nothing stops a server from
                // repeating a position, so only the packet bytes bound this.
                let count = read_count(s, 1)?;
                let mut records = Vec::with_capacity(count.min(4096));
                for _ in 0..count {
                    records.push(SectionBlockChange::read(s)?);
                }
                Ok(Self { section, records })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SetChunkCacheCenter {
        pub chunk_x: i32,
        pub chunk_z: i32,
    }

    impl Packet for SetChunkCacheCenter {
        const ID: i32 = 0x5c;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.chunk_x);
            write_var_int(out, self.chunk_z);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    chunk_x: read_var_int(s)?,
                    chunk_z: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SetChunkCacheRadius {
        pub view_distance: i32,
    }

    impl Packet for SetChunkCacheRadius {
        const ID: i32 = 0x5d;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.view_distance);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    view_distance: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct SetDefaultSpawnPosition {
        pub global_pos: GlobalPos,
        pub yaw: f32,
        pub pitch: f32,
    }

    impl Packet for SetDefaultSpawnPosition {
        const ID: i32 = 0x5f;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.global_pos.write(out)?;
            write_f32(out, self.yaw);
            write_f32(out, self.pitch);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    global_pos: GlobalPos::read(s)?,
                    yaw: read_f32(s)?,
                    pitch: read_f32(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct SetExperience {
        pub progress: f32,
        pub level: i32,
        pub total: i32,
    }

    impl Packet for SetExperience {
        const ID: i32 = 0x65;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_f32(out, self.progress);
            write_var_int(out, self.level);
            write_var_int(out, self.total);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    progress: read_f32(s)?,
                    level: read_var_int(s)?,
                    total: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct SetHealth {
        pub health: f32,
        pub food: i32,
        pub saturation: f32,
    }

    impl Packet for SetHealth {
        const ID: i32 = 0x66;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_f32(out, self.health);
            write_var_int(out, self.food);
            write_f32(out, self.saturation);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    health: read_f32(s)?,
                    food: read_var_int(s)?,
                    saturation: read_f32(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SetHeldSlot {
        pub slot: i32,
    }

    impl Packet for SetHeldSlot {
        const ID: i32 = 0x67;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.slot);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    slot: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SetSimulationDistance {
        pub distance: i32,
    }

    impl Packet for SetSimulationDistance {
        const ID: i32 = 0x6d;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.distance);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    distance: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct UpdateTime {
        pub world_age: i64,
        pub time_of_day: i64,
        pub tick_day_time: bool,
    }

    impl Packet for UpdateTime {
        const ID: i32 = 0x6f;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i64(out, self.world_age);
            write_i64(out, self.time_of_day);
            write_bool(out, self.tick_day_time);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    world_age: read_i64(s)?,
                    time_of_day: read_i64(s)?,
                    tick_day_time: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Commands {
        pub nodes: Vec<CommandNode>,
        pub root: i32,
    }

    impl Packet for Commands {
        const ID: i32 = 0x10;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_count(out, self.nodes.len())?;
            for node in &self.nodes {
                node.write(out)?;
            }
            write_var_int(out, self.root);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                // Each node is at least a flags byte and a child count.
                let count = read_count(s, 2)?;
                let mut nodes = Vec::with_capacity(count.min(1024));
                for _ in 0..count {
                    nodes.push(CommandNode::read(s)?);
                }
                let root = read_var_int(s)?;
                let check_index = |index: i32| -> Result<()> {
                    if index < 0 || index as usize >= nodes.len() {
                        return Err(Error::InvalidAction {
                            what: "command node index",
                            value: index,
                        });
                    }
                    Ok(())
                };
                check_index(root)?;
                for node in &nodes {
                    if let Some(redirect) = node.redirect {
                        check_index(redirect)?;
                    }
                    for &child in &node.children {
                        check_index(child)?;
                    }
                }
                Ok(Self { nodes, root })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PluginMessage {
        pub channel: String,
        pub data: Vec<u8>,
    }

    impl Packet for PluginMessage {
        const ID: i32 = 0x18;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_string(out, &self.channel, MAX_STRING_CHARS)?;
            out.extend_from_slice(&self.data);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    channel: read_string(s, MAX_STRING_CHARS)?,
                    data: read_remaining(s, MAX_PLUGIN_MESSAGE_BYTES)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CookieRequest(pub login::CookieRequest);

    impl Packet for CookieRequest {
        const ID: i32 = 0x15;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.0.write_fields(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            login::CookieRequest::read_fields(r).map(Self)
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct StoreCookie(pub config_cb::StoreCookie);

    impl Packet for StoreCookie {
        const ID: i32 = 0x76;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.0.encode_body(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            config_cb::StoreCookie::decode_body(r).map(Self)
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct ResourcePackPush(pub config_cb::AddResourcePack);

    impl Packet for ResourcePackPush {
        const ID: i32 = 0x4f;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.0.encode_body(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            config_cb::AddResourcePack::decode_body(r).map(Self)
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ResourcePackPop(pub config_cb::RemoveResourcePack);

    impl Packet for ResourcePackPop {
        const ID: i32 = 0x4e;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.0.encode_body(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            config_cb::RemoveResourcePack::decode_body(r).map(Self)
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Transfer(pub config_cb::Transfer);

    impl Packet for Transfer {
        const ID: i32 = 0x7f;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.0.encode_body(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            config_cb::Transfer::decode_body(r).map(Self)
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct UpdateTags(pub config_cb::UpdateTags);

    impl Packet for UpdateTags {
        const ID: i32 = 0x84;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.0.encode_body(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            config_cb::UpdateTags::decode_body(r).map(Self)
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct LevelParticles {
        pub long_distance: bool,
        pub always_show: bool,
        pub position: [f64; 3],
        pub offset: [f32; 3],
        pub speed: f32,
        pub count: i32,
        pub particle: Particle,
    }

    impl Packet for LevelParticles {
        const ID: i32 = 0x2e;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_bool(out, self.long_distance);
            write_bool(out, self.always_show);
            for v in self.position {
                write_f64(out, v);
            }
            for v in self.offset {
                write_f32(out, v);
            }
            write_f32(out, self.speed);
            write_i32(out, self.count);
            self.particle.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let long_distance = read_bool(s)?;
                let always_show = read_bool(s)?;
                let position = [read_f64(s)?, read_f64(s)?, read_f64(s)?];
                let offset = [read_f32(s)?, read_f32(s)?, read_f32(s)?];
                let speed = read_f32(s)?;
                // The count is a plain Int with no limit. It is not an array
                // length, so it allocates nothing here; the client decides how
                // many particles to spawn for zero, negative or huge counts.
                let count = read_i32(s)?;
                Ok(Self {
                    long_distance,
                    always_show,
                    position,
                    offset,
                    speed,
                    count,
                    particle: Particle::read(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct ExplosionParticle {
        pub particle: Particle,
        pub scaling: f32,
        pub speed: f32,
        pub weight: i32,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Explosion {
        pub center: [f64; 3],
        pub radius: f32,
        pub block_count: i32,
        pub player_knockback: Option<[f64; 3]>,
        pub particle: Particle,
        pub sound: SoundHolder,
        pub block_particles: Vec<ExplosionParticle>,
    }

    impl Packet for Explosion {
        const ID: i32 = 0x24;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            for v in self.center {
                write_f64(out, v);
            }
            write_f32(out, self.radius);
            write_i32(out, self.block_count);
            write_bool(out, self.player_knockback.is_some());
            if let Some(knockback) = self.player_knockback {
                for v in knockback {
                    write_f64(out, v);
                }
            }
            self.particle.write(out)?;
            self.sound.write(out)?;
            write_count(out, self.block_particles.len())?;
            for entry in &self.block_particles {
                entry.particle.write(out)?;
                write_f32(out, entry.scaling);
                write_f32(out, entry.speed);
                write_var_int(out, entry.weight);
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let center = [read_f64(s)?, read_f64(s)?, read_f64(s)?];
                let radius = read_f32(s)?;
                let block_count = read_i32(s)?;
                let player_knockback = if read_bool(s)? {
                    Some([read_f64(s)?, read_f64(s)?, read_f64(s)?])
                } else {
                    None
                };
                let particle = Particle::read(s)?;
                let sound = SoundHolder::read(s)?;
                // Each entry is at least a particle id, two floats and a weight.
                let count = read_count(s, 10)?;
                let mut block_particles = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    block_particles.push(ExplosionParticle {
                        particle: Particle::read(s)?,
                        scaling: read_f32(s)?,
                        speed: read_f32(s)?,
                        weight: read_var_int(s)?,
                    });
                }
                Ok(Self {
                    center,
                    radius,
                    block_count,
                    player_knockback,
                    particle,
                    sound,
                    block_particles,
                })
            })
        }
    }

    empty_packet!(PlayerCombatEnter, 0x41);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PlayerCombatEnd {
        pub duration: i32,
    }

    impl Packet for PlayerCombatEnd {
        const ID: i32 = 0x40;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.duration);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    duration: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum LookAtAnchor {
        Feet,
        Eyes,
    }

    impl LookAtAnchor {
        fn read(r: &mut &[u8]) -> Result<Self> {
            match read_var_int(r)? {
                0 => Ok(Self::Feet),
                1 => Ok(Self::Eyes),
                value => Err(Error::InvalidAction {
                    what: "look-at anchor",
                    value,
                }),
            }
        }

        fn write(self, out: &mut Vec<u8>) {
            write_var_int(out, self as i32);
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct LookAtEntity {
        pub entity_id: i32,
        pub anchor: LookAtAnchor,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct PlayerLookAt {
        pub anchor: LookAtAnchor,
        pub position: [f64; 3],
        pub entity: Option<LookAtEntity>,
    }

    impl Packet for PlayerLookAt {
        const ID: i32 = 0x45;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.anchor.write(out);
            for v in self.position {
                write_f64(out, v);
            }
            write_bool(out, self.entity.is_some());
            if let Some(entity) = self.entity {
                write_var_int(out, entity.entity_id);
                entity.anchor.write(out);
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    anchor: LookAtAnchor::read(s)?,
                    position: [read_f64(s)?, read_f64(s)?, read_f64(s)?],
                    entity: if read_bool(s)? {
                        Some(LookAtEntity {
                            entity_id: read_var_int(s)?,
                            anchor: LookAtAnchor::read(s)?,
                        })
                    } else {
                        None
                    },
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum WaypointOperation {
        Track,
        Untrack,
        Update,
    }

    impl WaypointOperation {
        fn read(r: &mut &[u8]) -> Result<Self> {
            match read_var_int(r)? {
                0 => Ok(Self::Track),
                1 => Ok(Self::Untrack),
                2 => Ok(Self::Update),
                value => Err(Error::InvalidAction {
                    what: "waypoint operation",
                    value,
                }),
            }
        }

        fn write(self, out: &mut Vec<u8>) {
            write_var_int(out, self as i32);
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, Hash)]
    pub enum WaypointId {
        Uuid(u128),
        Named(String),
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct WaypointIcon {
        pub style: String,
        pub color: Option<[u8; 3]>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum WaypointData {
        Empty,
        Block { x: i32, y: i32, z: i32 },
        Chunk { x: i32, z: i32 },
        Azimuth(f32),
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct Waypoint {
        pub identifier: WaypointId,
        pub icon: WaypointIcon,
        pub data: WaypointData,
    }

    impl Waypoint {
        fn read(r: &mut &[u8]) -> Result<Self> {
            let identifier = if read_bool(r)? {
                WaypointId::Uuid(read_uuid(r)?)
            } else {
                WaypointId::Named(read_string(r, MAX_STRING_CHARS)?)
            };
            let icon = WaypointIcon {
                style: read_string(r, MAX_STRING_CHARS)?,
                color: if read_bool(r)? {
                    Some([read_u8(r)?, read_u8(r)?, read_u8(r)?])
                } else {
                    None
                },
            };
            let data = match read_var_int(r)? {
                0 => WaypointData::Empty,
                1 => WaypointData::Block {
                    x: read_var_int(r)?,
                    y: read_var_int(r)?,
                    z: read_var_int(r)?,
                },
                2 => WaypointData::Chunk {
                    x: read_var_int(r)?,
                    z: read_var_int(r)?,
                },
                3 => WaypointData::Azimuth(read_f32(r)?),
                value => {
                    return Err(Error::InvalidAction {
                        what: "waypoint data kind",
                        value,
                    });
                }
            };
            Ok(Self {
                identifier,
                icon,
                data,
            })
        }

        fn write(&self, out: &mut Vec<u8>) -> Result<()> {
            match &self.identifier {
                WaypointId::Uuid(uuid) => {
                    write_bool(out, true);
                    write_uuid(out, *uuid);
                }
                WaypointId::Named(name) => {
                    write_bool(out, false);
                    write_string(out, name, MAX_STRING_CHARS)?;
                }
            }
            write_string(out, &self.icon.style, MAX_STRING_CHARS)?;
            write_bool(out, self.icon.color.is_some());
            if let Some(color) = self.icon.color {
                for c in color {
                    write_u8(out, c);
                }
            }
            match &self.data {
                WaypointData::Empty => write_var_int(out, 0),
                WaypointData::Block { x, y, z } => {
                    write_var_int(out, 1);
                    write_var_int(out, *x);
                    write_var_int(out, *y);
                    write_var_int(out, *z);
                }
                WaypointData::Chunk { x, z } => {
                    write_var_int(out, 2);
                    write_var_int(out, *x);
                    write_var_int(out, *z);
                }
                WaypointData::Azimuth(angle) => {
                    write_var_int(out, 3);
                    write_f32(out, *angle);
                }
            }
            Ok(())
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct TrackedWaypoint {
        pub operation: WaypointOperation,
        pub waypoint: Waypoint,
    }

    impl Packet for TrackedWaypoint {
        const ID: i32 = 0x88;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.operation.write(out);
            self.waypoint.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    operation: WaypointOperation::read(s)?,
                    waypoint: Waypoint::read(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct MapIcon {
        pub kind: i32,
        pub x: i8,
        pub z: i8,
        pub direction: u8,
        pub name: Option<Nbt>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct MapPatch {
        pub columns: u8,
        pub rows: u8,
        pub x: u8,
        pub y: u8,
        pub colors: Vec<u8>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct MapItemData {
        pub map_id: i32,
        pub scale: i8,
        pub locked: bool,
        pub icons: Option<Vec<MapIcon>>,
        pub patch: Option<MapPatch>,
    }

    impl Packet for MapItemData {
        const ID: i32 = 0x31;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.map_id);
            write_i8(out, self.scale);
            write_bool(out, self.locked);
            match &self.icons {
                Some(icons) => {
                    write_bool(out, true);
                    write_count(out, icons.len())?;
                    for icon in icons {
                        write_var_int(out, icon.kind);
                        write_i8(out, icon.x);
                        write_i8(out, icon.z);
                        write_u8(out, icon.direction);
                        write_opt_nbt(out, icon.name.as_ref())?;
                    }
                }
                None => write_bool(out, false),
            }
            match &self.patch {
                Some(patch) => {
                    if patch.columns == 0 {
                        return Err(Error::InvalidAction {
                            what: "map patch columns",
                            value: 0,
                        });
                    }
                    write_u8(out, patch.columns);
                    write_u8(out, patch.rows);
                    write_u8(out, patch.x);
                    write_u8(out, patch.y);
                    let expected = usize::from(patch.columns) * usize::from(patch.rows);
                    if patch.colors.len() != expected {
                        return Err(Error::ChunkDataLength {
                            expected,
                            actual: patch.colors.len(),
                        });
                    }
                    write_var_int(out, patch.colors.len() as i32);
                    out.extend_from_slice(&patch.colors);
                }
                None => write_u8(out, 0),
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let map_id = read_var_int(s)?;
                let scale = read_i8(s)?;
                let locked = read_bool(s)?;
                let icons = if read_bool(s)? {
                    // An icon is at least a type, x, z, direction and name flag.
                    let count = read_count(s, 5)?;
                    let mut icons = Vec::with_capacity(count.min(64));
                    for _ in 0..count {
                        icons.push(MapIcon {
                            kind: read_var_int(s)?,
                            x: read_i8(s)?,
                            z: read_i8(s)?,
                            direction: read_u8(s)?,
                            name: read_opt_nbt(s)?,
                        });
                    }
                    Some(icons)
                } else {
                    None
                };
                let columns = read_u8(s)?;
                let patch = if columns == 0 {
                    None
                } else {
                    let rows = read_u8(s)?;
                    let x = read_u8(s)?;
                    let y = read_u8(s)?;
                    let len = bounded_count(s, MAX_MAP_COLORS)?;
                    if len > s.len() {
                        return Err(Error::UnexpectedEof);
                    }
                    let (colors, rest) = s.split_at(len);
                    *s = rest;
                    let colors = colors.to_vec();
                    let expected = usize::from(columns) * usize::from(rows);
                    if colors.len() != expected {
                        return Err(Error::ChunkDataLength {
                            expected,
                            actual: colors.len(),
                        });
                    }
                    Some(MapPatch {
                        columns,
                        rows,
                        x,
                        y,
                        colors,
                    })
                };
                Ok(Self {
                    map_id,
                    scale,
                    locked,
                    icons,
                    patch,
                })
            })
        }
    }

    use super::super::configuration::clientbound as config_cb;
    use super::super::containers::clientbound as containers_cb;
    use super::super::debug::clientbound as debug_cb;
    use super::super::entities::clientbound as entity_cb;
    use super::super::hud::clientbound as hud_cb;
    use super::super::metadata::clientbound as meta_cb;
    use super::super::recipe_book::clientbound as recipe_book_cb;
    use super::super::screens::clientbound as screens_cb;
    use super::super::slot::clientbound as slot_cb;

    #[derive(Debug, Clone, PartialEq)]
    pub enum PlayPacket {
        DebugBlockValue(Box<debug_cb::DebugBlockValue>),
        DebugChunkValue(Box<debug_cb::DebugChunkValue>),
        DebugEntityValue(Box<debug_cb::DebugEntityValue>),
        DebugEvent(Box<debug_cb::DebugEvent>),
        DebugSample(debug_cb::DebugSample),
        GameTestHighlightPos(debug_cb::GameTestHighlightPos),
        TagQuery(Box<debug_cb::TagQuery>),
        TestInstanceBlockStatus(Box<debug_cb::TestInstanceBlockStatus>),
        ProjectilePower(debug_cb::ProjectilePower),
        CustomReportDetails(debug_cb::CustomReportDetails),
        BundleDelimiter,
        AcknowledgeBlockChange(entity_cb::AcknowledgeBlockChange),
        Animate(hud_cb::Animate),
        AttachEntity(entity_cb::AttachEntity),
        BlockDestruction(hud_cb::BlockDestruction),
        BlockEntityData(Box<BlockEntityData>),
        BlockEvent(hud_cb::BlockEvent),
        BlockUpdate(BlockUpdate),
        BossEvent(Box<hud_cb::BossEvent>),
        ChangeDifficulty(hud_cb::ChangeDifficulty),
        ChatSuggestions(hud_cb::ChatSuggestions),
        ChunkBatchStart,
        ChunkBatchFinished(ChunkBatchFinished),
        ChunkBiomes(Box<ChunkBiomes>),
        ChunkData(Box<ChunkData>),
        ClearTitles(hud_cb::ClearTitles),
        CloseContainer(entity_cb::CloseContainer),
        CommandCompletions(hud_cb::CommandCompletions),
        Commands(Box<Commands>),
        ContainerSetContent(Box<slot_cb::ContainerSetContent>),
        ContainerSetData(slot_cb::ContainerSetData),
        ContainerSetSlot(Box<slot_cb::ContainerSetSlot>),
        CookieRequest(CookieRequest),
        Cooldown(slot_cb::Cooldown),
        DamageEvent(Box<hud_cb::DamageEvent>),
        DeclareRecipes(Box<containers_cb::DeclareRecipes>),
        MerchantOffers(Box<slot_cb::MerchantOffers>),
        RecipeBookAdd(Box<recipe_book_cb::RecipeBookAdd>),
        OpenSignEditor(screens_cb::OpenSignEditor),
        OpenBook(screens_cb::OpenBook),
        ShowDialog(Box<screens_cb::ShowDialog>),
        ClearDialog,
        ServerLinks(Box<screens_cb::ServerLinks>),
        SelectAdvancementsTab(screens_cb::SelectAdvancementsTab),
        UpdateAdvancements(Box<screens_cb::UpdateAdvancements>),
        RecipeBookRemove(recipe_book_cb::RecipeBookRemove),
        RecipeBookSettings(recipe_book_cb::RecipeBookSettings),
        PlaceGhostRecipe(Box<recipe_book_cb::PlaceGhostRecipe>),
        DeleteChat(hud_cb::DeleteChat),
        Disconnect(Disconnect),
        DisguisedChat(Box<hud_cb::DisguisedChat>),
        EntityEvent(entity_cb::EntityEvent),
        Explosion(Box<Explosion>),
        GameEvent(GameEvent),
        HurtAnimation(entity_cb::HurtAnimation),
        InitializeBorder(Box<hud_cb::InitializeBorder>),
        KeepAlive(KeepAlive),
        LevelEvent(hud_cb::LevelEvent),
        LevelParticles(Box<LevelParticles>),
        Login(Box<Login>),
        MapItemData(Box<MapItemData>),
        MoveEntityPos(entity_cb::MoveEntityPos),
        MoveEntityPosRot(entity_cb::MoveEntityPosRot),
        MoveEntityRot(entity_cb::MoveEntityRot),
        MoveMinecart(entity_cb::MoveMinecart),
        OpenHorseScreen(entity_cb::OpenHorseScreen),
        OpenScreen(entity_cb::OpenScreen),
        Ping(Ping),
        PongResponse(hud_cb::PongResponse),
        PlayerAbilities(PlayerAbilities),
        PlayerChat(Box<hud_cb::PlayerChat>),
        PlayerCombatEnd(PlayerCombatEnd),
        PlayerCombatEnter,
        PlayerCombatKill(hud_cb::PlayerCombatKill),
        PlayerInfoRemove(entity_cb::PlayerInfoRemove),
        PlayerInfoUpdate(entity_cb::PlayerInfoUpdate),
        PlayerLookAt(PlayerLookAt),
        PlayerRotation(hud_cb::PlayerRotation),
        PluginMessage(PluginMessage),
        RemoveEntities(entity_cb::RemoveEntities),
        RemoveMobEffect(entity_cb::RemoveMobEffect),
        ResetScore(Box<hud_cb::ResetScore>),
        ResourcePackPop(ResourcePackPop),
        ResourcePackPush(Box<ResourcePackPush>),
        Respawn(Box<Respawn>),
        RotateHead(entity_cb::RotateHead),
        SectionBlocksUpdate(SectionBlocksUpdate),
        ServerData(Box<hud_cb::ServerData>),
        SetActionBarText(hud_cb::SetActionBarText),
        SetBorderCenter(hud_cb::SetBorderCenter),
        SetBorderLerpSize(hud_cb::SetBorderLerpSize),
        SetBorderSize(hud_cb::SetBorderSize),
        SetBorderWarningDelay(hud_cb::SetBorderWarningDelay),
        SetBorderWarningDistance(hud_cb::SetBorderWarningDistance),
        SetCamera(hud_cb::SetCamera),
        SetChunkCacheCenter(SetChunkCacheCenter),
        SetChunkCacheRadius(SetChunkCacheRadius),
        SetCursorItem(Box<slot_cb::SetCursorItem>),
        SetDefaultSpawnPosition(Box<SetDefaultSpawnPosition>),
        SetDisplayObjective(hud_cb::SetDisplayObjective),
        SetEntityData(meta_cb::SetEntityData),
        SetEntityMotion(entity_cb::SetEntityMotion),
        SetEquipment(slot_cb::SetEquipment),
        SetExperience(SetExperience),
        SetHealth(SetHealth),
        SetHeldSlot(SetHeldSlot),
        SetObjective(Box<hud_cb::SetObjective>),
        SetPassengers(entity_cb::SetPassengers),
        SetPlayerInventory(Box<slot_cb::SetPlayerInventory>),
        SetPlayerTeam(Box<hud_cb::SetPlayerTeam>),
        SetScore(Box<hud_cb::SetScore>),
        SetSimulationDistance(SetSimulationDistance),
        SetSubtitleText(hud_cb::SetSubtitleText),
        SetTitleText(hud_cb::SetTitleText),
        SetTitlesAnimation(hud_cb::SetTitlesAnimation),
        Sound(Box<hud_cb::Sound>),
        SoundEntity(Box<hud_cb::SoundEntity>),
        SpawnEntity(Box<entity_cb::SpawnEntity>),
        StartConfiguration,
        Statistics(hud_cb::Statistics),
        StopSound(hud_cb::StopSound),
        StoreCookie(StoreCookie),
        SyncEntityPosition(entity_cb::SyncEntityPosition),
        SyncPosition(SyncPosition),
        SystemChat(SystemChat),
        TabList(Box<hud_cb::TabList>),
        TakeItemEntity(hud_cb::TakeItemEntity),
        TeleportEntity(entity_cb::TeleportEntity),
        TickingState(hud_cb::TickingState),
        TickingStep(hud_cb::TickingStep),
        TrackedWaypoint(Box<TrackedWaypoint>),
        Transfer(Transfer),
        UnloadChunk(UnloadChunk),
        UpdateAttributes(entity_cb::UpdateAttributes),
        UpdateLight(Box<UpdateLight>),
        UpdateMobEffect(entity_cb::UpdateMobEffect),
        UpdateTags(UpdateTags),
        UpdateTime(UpdateTime),
        VehicleMove(entity_cb::VehicleMove),
        Other(i32),
    }

    pub fn decode(payload: &[u8]) -> Result<PlayPacket> {
        Ok(match packet_id(payload)? {
            BundleDelimiter::ID => PlayPacket::BundleDelimiter,
            entity_cb::AcknowledgeBlockChange::ID => PlayPacket::AcknowledgeBlockChange(
                entity_cb::AcknowledgeBlockChange::decode(payload)?,
            ),
            hud_cb::Animate::ID => PlayPacket::Animate(hud_cb::Animate::decode(payload)?),
            entity_cb::AttachEntity::ID => {
                PlayPacket::AttachEntity(entity_cb::AttachEntity::decode(payload)?)
            }
            hud_cb::BlockDestruction::ID => {
                PlayPacket::BlockDestruction(hud_cb::BlockDestruction::decode(payload)?)
            }
            BlockEntityData::ID => {
                PlayPacket::BlockEntityData(Box::new(BlockEntityData::decode(payload)?))
            }
            hud_cb::BlockEvent::ID => PlayPacket::BlockEvent(hud_cb::BlockEvent::decode(payload)?),
            BlockUpdate::ID => PlayPacket::BlockUpdate(BlockUpdate::decode(payload)?),
            hud_cb::BossEvent::ID => {
                PlayPacket::BossEvent(Box::new(hud_cb::BossEvent::decode(payload)?))
            }
            hud_cb::ChangeDifficulty::ID => {
                PlayPacket::ChangeDifficulty(hud_cb::ChangeDifficulty::decode(payload)?)
            }
            hud_cb::ChatSuggestions::ID => {
                PlayPacket::ChatSuggestions(hud_cb::ChatSuggestions::decode(payload)?)
            }
            ChunkBatchStart::ID => {
                ChunkBatchStart::decode(payload)?;
                PlayPacket::ChunkBatchStart
            }
            ChunkBatchFinished::ID => {
                PlayPacket::ChunkBatchFinished(ChunkBatchFinished::decode(payload)?)
            }
            ChunkBiomes::ID => PlayPacket::ChunkBiomes(Box::new(ChunkBiomes::decode(payload)?)),
            ChunkData::ID => PlayPacket::ChunkData(Box::new(ChunkData::decode(payload)?)),
            hud_cb::ClearTitles::ID => {
                PlayPacket::ClearTitles(hud_cb::ClearTitles::decode(payload)?)
            }
            entity_cb::CloseContainer::ID => {
                PlayPacket::CloseContainer(entity_cb::CloseContainer::decode(payload)?)
            }
            hud_cb::CommandCompletions::ID => {
                PlayPacket::CommandCompletions(hud_cb::CommandCompletions::decode(payload)?)
            }
            Commands::ID => PlayPacket::Commands(Box::new(Commands::decode(payload)?)),
            slot_cb::ContainerSetContent::ID => PlayPacket::ContainerSetContent(Box::new(
                slot_cb::ContainerSetContent::decode(payload)?,
            )),
            slot_cb::ContainerSetData::ID => {
                PlayPacket::ContainerSetData(slot_cb::ContainerSetData::decode(payload)?)
            }
            slot_cb::ContainerSetSlot::ID => {
                PlayPacket::ContainerSetSlot(Box::new(slot_cb::ContainerSetSlot::decode(payload)?))
            }
            CookieRequest::ID => PlayPacket::CookieRequest(CookieRequest::decode(payload)?),
            slot_cb::Cooldown::ID => PlayPacket::Cooldown(slot_cb::Cooldown::decode(payload)?),
            hud_cb::DamageEvent::ID => {
                PlayPacket::DamageEvent(Box::new(hud_cb::DamageEvent::decode(payload)?))
            }
            // A recipe list we cannot read only costs the stonecutter its
            // choices, never the connection.
            containers_cb::DeclareRecipes::ID => {
                match containers_cb::DeclareRecipes::decode(payload) {
                    Ok(recipes) => PlayPacket::DeclareRecipes(Box::new(recipes)),
                    Err(_) => PlayPacket::Other(containers_cb::DeclareRecipes::ID),
                }
            }
            // An offer list we cannot read only costs the trading screen, never the connection.
            slot_cb::MerchantOffers::ID => match slot_cb::MerchantOffers::decode(payload) {
                Ok(offers) => PlayPacket::MerchantOffers(Box::new(offers)),
                Err(_) => PlayPacket::Other(slot_cb::MerchantOffers::ID),
            },
            // A screen packet we cannot read costs that screen, never the connection.
            screens_cb::OpenSignEditor::ID => match screens_cb::OpenSignEditor::decode(payload) {
                Ok(p) => PlayPacket::OpenSignEditor(p),
                Err(_) => PlayPacket::Other(screens_cb::OpenSignEditor::ID),
            },
            screens_cb::OpenBook::ID => match screens_cb::OpenBook::decode(payload) {
                Ok(p) => PlayPacket::OpenBook(p),
                Err(_) => PlayPacket::Other(screens_cb::OpenBook::ID),
            },
            screens_cb::ShowDialog::ID => match screens_cb::ShowDialog::decode(payload) {
                Ok(p) => PlayPacket::ShowDialog(Box::new(p)),
                Err(_) => PlayPacket::Other(screens_cb::ShowDialog::ID),
            },
            screens_cb::ClearDialog::ID => match screens_cb::ClearDialog::decode(payload) {
                Ok(_) => PlayPacket::ClearDialog,
                Err(_) => PlayPacket::Other(screens_cb::ClearDialog::ID),
            },
            screens_cb::ServerLinks::ID => match screens_cb::ServerLinks::decode(payload) {
                Ok(p) => PlayPacket::ServerLinks(Box::new(p)),
                Err(_) => PlayPacket::Other(screens_cb::ServerLinks::ID),
            },
            screens_cb::SelectAdvancementsTab::ID => {
                match screens_cb::SelectAdvancementsTab::decode(payload) {
                    Ok(p) => PlayPacket::SelectAdvancementsTab(p),
                    Err(_) => PlayPacket::Other(screens_cb::SelectAdvancementsTab::ID),
                }
            }
            screens_cb::UpdateAdvancements::ID => {
                match screens_cb::UpdateAdvancements::decode(payload) {
                    Ok(p) => PlayPacket::UpdateAdvancements(Box::new(p)),
                    Err(_) => PlayPacket::Other(screens_cb::UpdateAdvancements::ID),
                }
            }
            // The book only costs the player its recipe list, never the connection.
            recipe_book_cb::RecipeBookAdd::ID => {
                match recipe_book_cb::RecipeBookAdd::decode(payload) {
                    Ok(add) => PlayPacket::RecipeBookAdd(Box::new(add)),
                    Err(_) => PlayPacket::Other(recipe_book_cb::RecipeBookAdd::ID),
                }
            }
            recipe_book_cb::RecipeBookRemove::ID => {
                PlayPacket::RecipeBookRemove(recipe_book_cb::RecipeBookRemove::decode(payload)?)
            }
            recipe_book_cb::RecipeBookSettings::ID => {
                PlayPacket::RecipeBookSettings(recipe_book_cb::RecipeBookSettings::decode(payload)?)
            }
            recipe_book_cb::PlaceGhostRecipe::ID => {
                match recipe_book_cb::PlaceGhostRecipe::decode(payload) {
                    Ok(ghost) => PlayPacket::PlaceGhostRecipe(Box::new(ghost)),
                    Err(_) => PlayPacket::Other(recipe_book_cb::PlaceGhostRecipe::ID),
                }
            }
            hud_cb::DeleteChat::ID => PlayPacket::DeleteChat(hud_cb::DeleteChat::decode(payload)?),
            Disconnect::ID => PlayPacket::Disconnect(Disconnect::decode(payload)?),
            hud_cb::DisguisedChat::ID => {
                PlayPacket::DisguisedChat(Box::new(hud_cb::DisguisedChat::decode(payload)?))
            }
            entity_cb::EntityEvent::ID => {
                PlayPacket::EntityEvent(entity_cb::EntityEvent::decode(payload)?)
            }
            Explosion::ID => PlayPacket::Explosion(Box::new(Explosion::decode(payload)?)),
            GameEvent::ID => PlayPacket::GameEvent(GameEvent::decode(payload)?),
            entity_cb::HurtAnimation::ID => {
                PlayPacket::HurtAnimation(entity_cb::HurtAnimation::decode(payload)?)
            }
            hud_cb::InitializeBorder::ID => {
                PlayPacket::InitializeBorder(Box::new(hud_cb::InitializeBorder::decode(payload)?))
            }
            KeepAlive::ID => PlayPacket::KeepAlive(KeepAlive::decode(payload)?),
            hud_cb::LevelEvent::ID => PlayPacket::LevelEvent(hud_cb::LevelEvent::decode(payload)?),
            LevelParticles::ID => {
                PlayPacket::LevelParticles(Box::new(LevelParticles::decode(payload)?))
            }
            Login::ID => PlayPacket::Login(Box::new(Login::decode(payload)?)),
            MapItemData::ID => PlayPacket::MapItemData(Box::new(MapItemData::decode(payload)?)),
            entity_cb::MoveEntityPos::ID => {
                PlayPacket::MoveEntityPos(entity_cb::MoveEntityPos::decode(payload)?)
            }
            entity_cb::MoveEntityPosRot::ID => {
                PlayPacket::MoveEntityPosRot(entity_cb::MoveEntityPosRot::decode(payload)?)
            }
            entity_cb::MoveEntityRot::ID => {
                PlayPacket::MoveEntityRot(entity_cb::MoveEntityRot::decode(payload)?)
            }
            entity_cb::MoveMinecart::ID => {
                PlayPacket::MoveMinecart(entity_cb::MoveMinecart::decode(payload)?)
            }
            entity_cb::OpenHorseScreen::ID => {
                PlayPacket::OpenHorseScreen(entity_cb::OpenHorseScreen::decode(payload)?)
            }
            entity_cb::OpenScreen::ID => {
                PlayPacket::OpenScreen(entity_cb::OpenScreen::decode(payload)?)
            }
            Ping::ID => PlayPacket::Ping(Ping::decode(payload)?),
            hud_cb::PongResponse::ID => {
                PlayPacket::PongResponse(hud_cb::PongResponse::decode(payload)?)
            }
            PlayerAbilities::ID => PlayPacket::PlayerAbilities(PlayerAbilities::decode(payload)?),
            hud_cb::PlayerChat::ID => {
                PlayPacket::PlayerChat(Box::new(hud_cb::PlayerChat::decode(payload)?))
            }
            PlayerCombatEnd::ID => PlayPacket::PlayerCombatEnd(PlayerCombatEnd::decode(payload)?),
            PlayerCombatEnter::ID => {
                PlayerCombatEnter::decode(payload)?;
                PlayPacket::PlayerCombatEnter
            }
            hud_cb::PlayerCombatKill::ID => {
                PlayPacket::PlayerCombatKill(hud_cb::PlayerCombatKill::decode(payload)?)
            }
            entity_cb::PlayerInfoRemove::ID => {
                PlayPacket::PlayerInfoRemove(entity_cb::PlayerInfoRemove::decode(payload)?)
            }
            entity_cb::PlayerInfoUpdate::ID => {
                PlayPacket::PlayerInfoUpdate(entity_cb::PlayerInfoUpdate::decode(payload)?)
            }
            PlayerLookAt::ID => PlayPacket::PlayerLookAt(PlayerLookAt::decode(payload)?),
            hud_cb::PlayerRotation::ID => {
                PlayPacket::PlayerRotation(hud_cb::PlayerRotation::decode(payload)?)
            }
            PluginMessage::ID => PlayPacket::PluginMessage(PluginMessage::decode(payload)?),
            entity_cb::RemoveEntities::ID => {
                PlayPacket::RemoveEntities(entity_cb::RemoveEntities::decode(payload)?)
            }
            entity_cb::RemoveMobEffect::ID => {
                PlayPacket::RemoveMobEffect(entity_cb::RemoveMobEffect::decode(payload)?)
            }
            ResourcePackPop::ID => PlayPacket::ResourcePackPop(ResourcePackPop::decode(payload)?),
            ResourcePackPush::ID => {
                PlayPacket::ResourcePackPush(Box::new(ResourcePackPush::decode(payload)?))
            }
            hud_cb::ResetScore::ID => {
                PlayPacket::ResetScore(Box::new(hud_cb::ResetScore::decode(payload)?))
            }
            Respawn::ID => PlayPacket::Respawn(Box::new(Respawn::decode(payload)?)),
            entity_cb::RotateHead::ID => {
                PlayPacket::RotateHead(entity_cb::RotateHead::decode(payload)?)
            }
            SectionBlocksUpdate::ID => {
                PlayPacket::SectionBlocksUpdate(SectionBlocksUpdate::decode(payload)?)
            }
            hud_cb::ServerData::ID => {
                PlayPacket::ServerData(Box::new(hud_cb::ServerData::decode(payload)?))
            }
            hud_cb::SetActionBarText::ID => {
                PlayPacket::SetActionBarText(hud_cb::SetActionBarText::decode(payload)?)
            }
            hud_cb::SetBorderCenter::ID => {
                PlayPacket::SetBorderCenter(hud_cb::SetBorderCenter::decode(payload)?)
            }
            hud_cb::SetBorderLerpSize::ID => {
                PlayPacket::SetBorderLerpSize(hud_cb::SetBorderLerpSize::decode(payload)?)
            }
            hud_cb::SetBorderSize::ID => {
                PlayPacket::SetBorderSize(hud_cb::SetBorderSize::decode(payload)?)
            }
            hud_cb::SetBorderWarningDelay::ID => {
                PlayPacket::SetBorderWarningDelay(hud_cb::SetBorderWarningDelay::decode(payload)?)
            }
            hud_cb::SetBorderWarningDistance::ID => PlayPacket::SetBorderWarningDistance(
                hud_cb::SetBorderWarningDistance::decode(payload)?,
            ),
            hud_cb::SetCamera::ID => PlayPacket::SetCamera(hud_cb::SetCamera::decode(payload)?),
            SetChunkCacheCenter::ID => {
                PlayPacket::SetChunkCacheCenter(SetChunkCacheCenter::decode(payload)?)
            }
            SetChunkCacheRadius::ID => {
                PlayPacket::SetChunkCacheRadius(SetChunkCacheRadius::decode(payload)?)
            }
            slot_cb::SetCursorItem::ID => {
                PlayPacket::SetCursorItem(Box::new(slot_cb::SetCursorItem::decode(payload)?))
            }
            SetDefaultSpawnPosition::ID => PlayPacket::SetDefaultSpawnPosition(Box::new(
                SetDefaultSpawnPosition::decode(payload)?,
            )),
            hud_cb::SetDisplayObjective::ID => {
                PlayPacket::SetDisplayObjective(hud_cb::SetDisplayObjective::decode(payload)?)
            }
            meta_cb::SetEntityData::ID => {
                PlayPacket::SetEntityData(meta_cb::SetEntityData::decode(payload)?)
            }
            entity_cb::SetEntityMotion::ID => {
                PlayPacket::SetEntityMotion(entity_cb::SetEntityMotion::decode(payload)?)
            }
            slot_cb::SetEquipment::ID => {
                PlayPacket::SetEquipment(slot_cb::SetEquipment::decode(payload)?)
            }
            SetExperience::ID => PlayPacket::SetExperience(SetExperience::decode(payload)?),
            SetHealth::ID => PlayPacket::SetHealth(SetHealth::decode(payload)?),
            SetHeldSlot::ID => PlayPacket::SetHeldSlot(SetHeldSlot::decode(payload)?),
            hud_cb::SetObjective::ID => {
                PlayPacket::SetObjective(Box::new(hud_cb::SetObjective::decode(payload)?))
            }
            entity_cb::SetPassengers::ID => {
                PlayPacket::SetPassengers(entity_cb::SetPassengers::decode(payload)?)
            }
            slot_cb::SetPlayerInventory::ID => PlayPacket::SetPlayerInventory(Box::new(
                slot_cb::SetPlayerInventory::decode(payload)?,
            )),
            hud_cb::SetPlayerTeam::ID => {
                PlayPacket::SetPlayerTeam(Box::new(hud_cb::SetPlayerTeam::decode(payload)?))
            }
            hud_cb::SetScore::ID => {
                PlayPacket::SetScore(Box::new(hud_cb::SetScore::decode(payload)?))
            }
            SetSimulationDistance::ID => {
                PlayPacket::SetSimulationDistance(SetSimulationDistance::decode(payload)?)
            }
            hud_cb::SetSubtitleText::ID => {
                PlayPacket::SetSubtitleText(hud_cb::SetSubtitleText::decode(payload)?)
            }
            hud_cb::SetTitleText::ID => {
                PlayPacket::SetTitleText(hud_cb::SetTitleText::decode(payload)?)
            }
            hud_cb::SetTitlesAnimation::ID => {
                PlayPacket::SetTitlesAnimation(hud_cb::SetTitlesAnimation::decode(payload)?)
            }
            hud_cb::Sound::ID => PlayPacket::Sound(Box::new(hud_cb::Sound::decode(payload)?)),
            hud_cb::SoundEntity::ID => {
                PlayPacket::SoundEntity(Box::new(hud_cb::SoundEntity::decode(payload)?))
            }
            entity_cb::SpawnEntity::ID => {
                PlayPacket::SpawnEntity(Box::new(entity_cb::SpawnEntity::decode(payload)?))
            }
            StartConfiguration::ID => {
                StartConfiguration::decode(payload)?;
                PlayPacket::StartConfiguration
            }
            hud_cb::Statistics::ID => PlayPacket::Statistics(hud_cb::Statistics::decode(payload)?),
            hud_cb::StopSound::ID => PlayPacket::StopSound(hud_cb::StopSound::decode(payload)?),
            StoreCookie::ID => PlayPacket::StoreCookie(StoreCookie::decode(payload)?),
            entity_cb::SyncEntityPosition::ID => {
                PlayPacket::SyncEntityPosition(entity_cb::SyncEntityPosition::decode(payload)?)
            }
            SyncPosition::ID => PlayPacket::SyncPosition(SyncPosition::decode(payload)?),
            SystemChat::ID => PlayPacket::SystemChat(SystemChat::decode(payload)?),
            hud_cb::TabList::ID => PlayPacket::TabList(Box::new(hud_cb::TabList::decode(payload)?)),
            hud_cb::TakeItemEntity::ID => {
                PlayPacket::TakeItemEntity(hud_cb::TakeItemEntity::decode(payload)?)
            }
            entity_cb::TeleportEntity::ID => {
                PlayPacket::TeleportEntity(entity_cb::TeleportEntity::decode(payload)?)
            }
            hud_cb::TickingState::ID => {
                PlayPacket::TickingState(hud_cb::TickingState::decode(payload)?)
            }
            hud_cb::TickingStep::ID => {
                PlayPacket::TickingStep(hud_cb::TickingStep::decode(payload)?)
            }
            TrackedWaypoint::ID => {
                PlayPacket::TrackedWaypoint(Box::new(TrackedWaypoint::decode(payload)?))
            }
            Transfer::ID => PlayPacket::Transfer(Transfer::decode(payload)?),
            UnloadChunk::ID => PlayPacket::UnloadChunk(UnloadChunk::decode(payload)?),
            entity_cb::UpdateAttributes::ID => {
                PlayPacket::UpdateAttributes(entity_cb::UpdateAttributes::decode(payload)?)
            }
            UpdateLight::ID => PlayPacket::UpdateLight(Box::new(UpdateLight::decode(payload)?)),
            entity_cb::UpdateMobEffect::ID => {
                PlayPacket::UpdateMobEffect(entity_cb::UpdateMobEffect::decode(payload)?)
            }
            UpdateTags::ID => PlayPacket::UpdateTags(UpdateTags::decode(payload)?),
            UpdateTime::ID => PlayPacket::UpdateTime(UpdateTime::decode(payload)?),
            entity_cb::VehicleMove::ID => {
                PlayPacket::VehicleMove(entity_cb::VehicleMove::decode(payload)?)
            }
            debug_cb::DebugBlockValue::ID => match debug_cb::DebugBlockValue::decode(payload) {
                Ok(p) => PlayPacket::DebugBlockValue(Box::new(p)),
                Err(_) => PlayPacket::Other(debug_cb::DebugBlockValue::ID),
            },
            debug_cb::DebugChunkValue::ID => match debug_cb::DebugChunkValue::decode(payload) {
                Ok(p) => PlayPacket::DebugChunkValue(Box::new(p)),
                Err(_) => PlayPacket::Other(debug_cb::DebugChunkValue::ID),
            },
            debug_cb::DebugEntityValue::ID => match debug_cb::DebugEntityValue::decode(payload) {
                Ok(p) => PlayPacket::DebugEntityValue(Box::new(p)),
                Err(_) => PlayPacket::Other(debug_cb::DebugEntityValue::ID),
            },
            debug_cb::DebugEvent::ID => match debug_cb::DebugEvent::decode(payload) {
                Ok(p) => PlayPacket::DebugEvent(Box::new(p)),
                Err(_) => PlayPacket::Other(debug_cb::DebugEvent::ID),
            },
            debug_cb::DebugSample::ID => match debug_cb::DebugSample::decode(payload) {
                Ok(p) => PlayPacket::DebugSample(p),
                Err(_) => PlayPacket::Other(debug_cb::DebugSample::ID),
            },
            debug_cb::GameTestHighlightPos::ID => {
                match debug_cb::GameTestHighlightPos::decode(payload) {
                    Ok(p) => PlayPacket::GameTestHighlightPos(p),
                    Err(_) => PlayPacket::Other(debug_cb::GameTestHighlightPos::ID),
                }
            }
            debug_cb::TagQuery::ID => match debug_cb::TagQuery::decode(payload) {
                Ok(p) => PlayPacket::TagQuery(Box::new(p)),
                Err(_) => PlayPacket::Other(debug_cb::TagQuery::ID),
            },
            debug_cb::TestInstanceBlockStatus::ID => {
                match debug_cb::TestInstanceBlockStatus::decode(payload) {
                    Ok(p) => PlayPacket::TestInstanceBlockStatus(Box::new(p)),
                    Err(_) => PlayPacket::Other(debug_cb::TestInstanceBlockStatus::ID),
                }
            }
            debug_cb::ProjectilePower::ID => match debug_cb::ProjectilePower::decode(payload) {
                Ok(p) => PlayPacket::ProjectilePower(p),
                Err(_) => PlayPacket::Other(debug_cb::ProjectilePower::ID),
            },
            debug_cb::CustomReportDetails::ID => {
                match debug_cb::CustomReportDetails::decode(payload) {
                    Ok(p) => PlayPacket::CustomReportDetails(p),
                    Err(_) => PlayPacket::Other(debug_cb::CustomReportDetails::ID),
                }
            }
            id => PlayPacket::Other(id),
        })
    }
}

pub mod serverbound {
    use super::*;

    macro_rules! empty_packet {
        ($name:ident, $id:expr) => {
            #[derive(Debug, Clone, Copy, PartialEq, Eq)]
            pub struct $name;

            impl Packet for $name {
                const ID: i32 = $id;

                fn encode_body(&self, _out: &mut Vec<u8>) -> Result<()> {
                    Ok(())
                }

                fn decode_body<R: Read>(_r: &mut R) -> Result<Self> {
                    Ok(Self)
                }
            }
        };
    }

    empty_packet!(ClientTickEnd, 0x0c);
    empty_packet!(AcknowledgeConfiguration, 0x0f);
    empty_packet!(PlayerLoaded, 0x2b);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ConfirmTeleport {
        pub teleport_id: i32,
    }

    impl Packet for ConfirmTeleport {
        const ID: i32 = 0x00;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.teleport_id);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            Ok(Self {
                teleport_id: read_var_int(r)?,
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct ChunkBatchReceived {
        pub chunks_per_tick: f32,
    }

    impl Packet for ChunkBatchReceived {
        const ID: i32 = 0x0a;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_f32(out, self.chunks_per_tick);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            Ok(Self {
                chunks_per_tick: read_f32(r)?,
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct KeepAlive {
        pub id: i64,
    }

    impl Packet for KeepAlive {
        const ID: i32 = 0x1b;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i64(out, self.id);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            Ok(Self { id: read_i64(r)? })
        }
    }

    pub const MOVEMENT_ON_GROUND: u8 = 1 << 0;
    pub const MOVEMENT_HORIZONTAL_COLLISION: u8 = 1 << 1;

    pub const INPUT_FORWARD: u8 = 1 << 0;
    pub const INPUT_BACKWARD: u8 = 1 << 1;
    pub const INPUT_LEFT: u8 = 1 << 2;
    pub const INPUT_RIGHT: u8 = 1 << 3;
    pub const INPUT_JUMP: u8 = 1 << 4;
    pub const INPUT_SHIFT: u8 = 1 << 5;
    pub const INPUT_SPRINT: u8 = 1 << 6;

    pub const CLIENT_COMMAND_RESPAWN: i32 = 0;
    /// Client Status / Client Command action 1: ask for the statistics (Minecraft Wiki, Java
    /// Edition protocol).
    pub const CLIENT_COMMAND_REQUEST_STATS: i32 = 1;
    pub const CLIENT_COMMAND_STATS: i32 = 1;

    /// Asks the server for a game mode: 0 survival, 1 creative, 2 adventure, 3 spectator.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ChangeGameMode {
        pub mode: i32,
    }

    impl Packet for ChangeGameMode {
        const ID: i32 = 0x04;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.mode);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    mode: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ChatCommand {
        pub command: String,
    }

    impl Packet for ChatCommand {
        const ID: i32 = 0x06;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_string(out, &self.command, MAX_CHAT_COMMAND_CHARS)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    command: read_string(s, MAX_CHAT_COMMAND_CHARS)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ClientCommand {
        pub action: i32,
    }

    impl Packet for ClientCommand {
        const ID: i32 = 0x0b;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.action);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    action: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct MovePlayerPos {
        pub x: f64,
        pub y: f64,
        pub z: f64,
        pub flags: u8,
    }

    impl Packet for MovePlayerPos {
        const ID: i32 = 0x1d;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_f64(out, self.x);
            write_f64(out, self.y);
            write_f64(out, self.z);
            write_u8(out, self.flags);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    x: read_f64(s)?,
                    y: read_f64(s)?,
                    z: read_f64(s)?,
                    flags: read_u8(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct MovePlayerPosRot {
        pub x: f64,
        pub y: f64,
        pub z: f64,
        pub yaw: f32,
        pub pitch: f32,
        pub flags: u8,
    }

    impl Packet for MovePlayerPosRot {
        const ID: i32 = 0x1e;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_f64(out, self.x);
            write_f64(out, self.y);
            write_f64(out, self.z);
            write_f32(out, self.yaw);
            write_f32(out, self.pitch);
            write_u8(out, self.flags);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    x: read_f64(s)?,
                    y: read_f64(s)?,
                    z: read_f64(s)?,
                    yaw: read_f32(s)?,
                    pitch: read_f32(s)?,
                    flags: read_u8(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct MovePlayerRot {
        pub yaw: f32,
        pub pitch: f32,
        pub flags: u8,
    }

    impl Packet for MovePlayerRot {
        const ID: i32 = 0x1f;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_f32(out, self.yaw);
            write_f32(out, self.pitch);
            write_u8(out, self.flags);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    yaw: read_f32(s)?,
                    pitch: read_f32(s)?,
                    flags: read_u8(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct MovePlayerStatusOnly {
        pub flags: u8,
    }

    impl Packet for MovePlayerStatusOnly {
        const ID: i32 = 0x20;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_u8(out, self.flags);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| Ok(Self { flags: read_u8(s)? }))
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PlayerAbilities {
        pub flags: i8,
    }

    impl Packet for PlayerAbilities {
        const ID: i32 = 0x27;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i8(out, self.flags);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| Ok(Self { flags: read_i8(s)? }))
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PlayerInput {
        pub inputs: u8,
    }

    impl Packet for PlayerInput {
        const ID: i32 = 0x2a;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_u8(out, self.inputs);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    inputs: read_u8(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Pong {
        pub id: i32,
    }

    impl Packet for Pong {
        const ID: i32 = 0x2c;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i32(out, self.id);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            Ok(Self { id: read_i32(r)? })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SetHeldSlot {
        pub slot: i16,
    }

    impl Packet for SetHeldSlot {
        const ID: i32 = 0x34;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i16(out, self.slot);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| Ok(Self { slot: read_i16(s)? }))
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SwingArm {
        pub hand: i32,
    }

    impl Packet for SwingArm {
        const ID: i32 = 0x3c;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.hand);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    hand: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ContainerButtonClick {
        pub container_id: i32,
        pub button: i8,
    }

    impl Packet for ContainerButtonClick {
        const ID: i32 = 0x10;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.container_id);
            write_i8(out, self.button);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    container_id: read_var_int(s)?,
                    button: read_i8(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ContainerSlotStateChanged {
        pub slot_id: i32,
        pub container_id: i32,
        pub state: bool,
    }

    impl Packet for ContainerSlotStateChanged {
        const ID: i32 = 0x13;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.slot_id);
            write_var_int(out, self.container_id);
            write_bool(out, self.state);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    slot_id: read_var_int(s)?,
                    container_id: read_var_int(s)?,
                    state: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CookieResponse(pub login::CookieResponse);

    impl Packet for CookieResponse {
        const ID: i32 = 0x14;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.0.write_fields(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            login::CookieResponse::read_fields(r).map(Self)
        }
    }

    /// Custom Payload: a message on a plugin channel.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct PluginMessage {
        pub channel: String,
        pub data: Vec<u8>,
    }

    impl Packet for PluginMessage {
        const ID: i32 = 0x15;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_string(out, &self.channel, MAX_STRING_CHARS)?;
            out.extend_from_slice(&self.data);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    channel: read_string(s, MAX_STRING_CHARS)?,
                    data: read_remaining(s, MAX_PLUGIN_MESSAGE_BYTES)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct EditBook {
        pub hand: i32,
        pub pages: Vec<String>,
        pub title: Option<String>,
    }

    impl Packet for EditBook {
        const ID: i32 = 0x17;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.hand);
            write_var_int(out, check_len(self.pages.len(), MAX_BOOK_PAGES)?);
            for page in &self.pages {
                write_string(out, page, MAX_BOOK_PAGE_CHARS)?;
            }
            write_bool(out, self.title.is_some());
            if let Some(title) = &self.title {
                write_string(out, title, MAX_BOOK_TITLE_CHARS)?;
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let hand = read_var_int(s)?;
                let count = bounded_count(s, MAX_BOOK_PAGES)?;
                let mut pages = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    pages.push(read_string(s, MAX_BOOK_PAGE_CHARS)?);
                }
                let title = if read_bool(s)? {
                    Some(read_string(s, MAX_BOOK_TITLE_CHARS)?)
                } else {
                    None
                };
                Ok(Self { hand, pages, title })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct MoveVehicle {
        pub position: [f64; 3],
        pub yaw: f32,
        pub pitch: f32,
        pub on_ground: bool,
    }

    impl Packet for MoveVehicle {
        const ID: i32 = 0x21;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            for v in self.position {
                write_f64(out, v);
            }
            write_f32(out, self.yaw);
            write_f32(out, self.pitch);
            write_bool(out, self.on_ground);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    position: [read_f64(s)?, read_f64(s)?, read_f64(s)?],
                    yaw: read_f32(s)?,
                    pitch: read_f32(s)?,
                    on_ground: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SteerBoat {
        pub left_paddle: bool,
        pub right_paddle: bool,
    }

    impl Packet for SteerBoat {
        const ID: i32 = 0x22;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_bool(out, self.left_paddle);
            write_bool(out, self.right_paddle);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    left_paddle: read_bool(s)?,
                    right_paddle: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PickItemFromBlock {
        pub position: BlockPos,
        pub include_data: bool,
    }

    impl Packet for PickItemFromBlock {
        const ID: i32 = 0x23;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i64(out, self.position.to_packed());
            write_bool(out, self.include_data);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    position: BlockPos::from_packed(read_i64(s)?),
                    include_data: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PickItemFromEntity {
        pub entity_id: i32,
        pub include_data: bool,
    }

    impl Packet for PickItemFromEntity {
        const ID: i32 = 0x24;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.entity_id);
            write_bool(out, self.include_data);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    entity_id: read_var_int(s)?,
                    include_data: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PlaceRecipe {
        pub container_id: i32,
        pub recipe: i32,
        pub make_all: bool,
    }

    impl Packet for PlaceRecipe {
        const ID: i32 = 0x26;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.container_id);
            write_var_int(out, self.recipe);
            write_bool(out, self.make_all);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    container_id: read_var_int(s)?,
                    recipe: read_var_int(s)?,
                    make_all: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct NameItem {
        pub name: String,
    }

    impl Packet for NameItem {
        const ID: i32 = 0x2f;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_string(out, &self.name, MAX_STRING_CHARS)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    name: read_string(s, MAX_STRING_CHARS)?,
                })
            })
        }
    }

    pub const RESOURCE_PACK_SUCCESSFULLY_LOADED: i32 = 0;
    pub const RESOURCE_PACK_DECLINED: i32 = 1;
    pub const RESOURCE_PACK_FAILED_DOWNLOAD: i32 = 2;
    pub const RESOURCE_PACK_ACCEPTED: i32 = 3;
    pub const RESOURCE_PACK_DOWNLOADED: i32 = 4;
    pub const RESOURCE_PACK_INVALID_URL: i32 = 5;
    pub const RESOURCE_PACK_FAILED_RELOAD: i32 = 6;
    pub const RESOURCE_PACK_DISCARDED: i32 = 7;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ResourcePackResponse {
        pub uuid: u128,
        pub result: i32,
    }

    impl Packet for ResourcePackResponse {
        const ID: i32 = 0x30;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_uuid(out, self.uuid);
            write_var_int(out, self.result);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    uuid: read_uuid(s)?,
                    result: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SelectTrade {
        pub slot: i32,
    }

    impl Packet for SelectTrade {
        const ID: i32 = 0x32;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.slot);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    slot: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct SignUpdate {
        pub position: BlockPos,
        pub front: bool,
        pub lines: [String; 4],
    }

    impl Packet for SignUpdate {
        const ID: i32 = 0x3b;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i64(out, self.position.to_packed());
            write_bool(out, self.front);
            for line in &self.lines {
                write_string(out, line, MAX_SIGN_LINE_CHARS)?;
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    position: BlockPos::from_packed(read_i64(s)?),
                    front: read_bool(s)?,
                    lines: [
                        read_string(s, MAX_SIGN_LINE_CHARS)?,
                        read_string(s, MAX_SIGN_LINE_CHARS)?,
                        read_string(s, MAX_SIGN_LINE_CHARS)?,
                        read_string(s, MAX_SIGN_LINE_CHARS)?,
                    ],
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TeleportToEntity {
        pub target: u128,
    }

    impl Packet for TeleportToEntity {
        const ID: i32 = 0x3d;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_uuid(out, self.target);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    target: read_uuid(s)?,
                })
            })
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::login::{CookieRequest, CookieResponse, MAX_COOKIE_BYTES};
    use super::super::metadata::ParticleData;
    use super::clientbound::{self as cb, PlayPacket};
    use super::serverbound as sb;
    use super::*;

    fn spawn() -> SpawnInfo {
        SpawnInfo {
            dimension_type: 0,
            dimension: "minecraft:overworld".into(),
            hashed_seed: -42,
            game_mode: 1,
            previous_game_mode: 255,
            debug: false,
            flat: true,
            death: Some(GlobalPos {
                dimension: "minecraft:the_nether".into(),
                position: 0x1234_5678,
            }),
            portal_cooldown: 0,
            sea_level: 63,
        }
    }

    pub(crate) fn login() -> cb::Login {
        cb::Login {
            entity_id: 7,
            hardcore: false,
            world_names: vec!["minecraft:overworld".into(), "minecraft:the_end".into()],
            max_players: 20,
            view_distance: 4,
            simulation_distance: 4,
            reduced_debug_info: false,
            respawn_screen: true,
            limited_crafting: false,
            spawn: spawn(),
            enforces_secure_chat: false,
        }
    }

    #[test]
    fn play_entry_packets_round_trip() {
        let login = login();
        assert_eq!(
            cb::decode(&login.encode().unwrap()).unwrap(),
            PlayPacket::Login(Box::new(login))
        );
        let sync = cb::SyncPosition {
            teleport_id: 3,
            position: [0.5, -60.0, 0.5],
            motion: [0.0; 3],
            yaw: 90.0,
            pitch: -10.0,
            relative: 0b1_0000_0000,
        };
        assert_eq!(
            cb::decode(&sync.encode().unwrap()).unwrap(),
            PlayPacket::SyncPosition(sync)
        );
        let chat = cb::SystemChat {
            content: Nbt::String("hello".into()),
            action_bar: true,
        };
        assert_eq!(
            cb::decode(&chat.encode().unwrap()).unwrap(),
            PlayPacket::SystemChat(chat)
        );
        let batch = cb::ChunkBatchFinished { size: 81 };
        assert_eq!(
            cb::decode(&batch.encode().unwrap()).unwrap(),
            PlayPacket::ChunkBatchFinished(batch)
        );
        assert_eq!(
            cb::decode(&cb::StartConfiguration.encode().unwrap()).unwrap(),
            PlayPacket::StartConfiguration
        );
        let reply = sb::ConfirmTeleport { teleport_id: 3 };
        assert_eq!(
            sb::ConfirmTeleport::decode(&reply.encode().unwrap()).unwrap(),
            reply
        );
        assert_eq!(sb::PlayerLoaded.encode().unwrap(), vec![0x2b]);
        assert_eq!(sb::AcknowledgeConfiguration.encode().unwrap(), vec![0x0f]);
    }

    #[test]
    fn no_clientbound_play_id_is_skipped_and_hostile_bodies_never_panic() {
        // Every id 0x00..=0x8a has a decoder; none comes back as `Other` for a body that
        // is valid, and hostile bytes only ever give an error or `Other`.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for id in 0..=0x8ai32 {
            for len in [0usize, 1, 2, 7, 33, 200] {
                for _ in 0..40 {
                    let mut bytes = Vec::new();
                    write_var_int(&mut bytes, id);
                    for _ in 0..len {
                        bytes.push(next() as u8);
                    }
                    let _ = cb::decode(&bytes);
                }
            }
        }
        // The client acts on none of these ten, so no body of theirs may end the connection.
        let ignored = [0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x27, 0x79, 0x7c, 0x85, 0x86];
        for id in ignored {
            for len in 0..64 {
                for _ in 0..200 {
                    let mut bytes = Vec::new();
                    write_var_int(&mut bytes, id);
                    for _ in 0..len {
                        bytes.push(next() as u8);
                    }
                    assert!(cb::decode(&bytes).is_ok(), "id {id:#x}: {bytes:x?}");
                }
                let mut huge = Vec::new();
                write_var_int(&mut huge, id);
                huge.resize(huge.len() + len, 0xff);
                assert!(cb::decode(&huge).is_ok(), "id {id:#x}: {huge:x?}");
            }
        }
    }

    #[test]
    fn unknown_play_packets_are_skipped_and_bad_ones_fail() {
        assert_eq!(
            cb::decode(&[0x1a, 1, 2, 3]).unwrap(),
            PlayPacket::Other(0x1a)
        );
        assert_eq!(
            cb::decode(&[0x90, 1, 2, 3]).unwrap(),
            PlayPacket::Other(0x90)
        );
        let mut long = cb::KeepAlive { id: 5 }.encode().unwrap();
        long.push(0);
        assert!(cb::decode(&long).is_err());
        let mut names = vec![0x30, 0, 0, 0, 1, 0];
        write_var_int(&mut names, i32::MAX);
        assert!(matches!(
            cb::decode(&names),
            Err(Error::TooManyEntries { .. })
        ));
    }

    #[test]
    fn block_pos_and_section_pos_round_trip_with_extremes() {
        let block_cases = [
            (0, 0, 0),
            (1, 64, -1),
            (-1, -64, 1),
            (-33_554_432, -2048, -33_554_432),
            (33_554_431, 2047, 33_554_431),
            (18_357_644, -61, -20_882_616),
        ];
        for (x, y, z) in block_cases {
            let pos = BlockPos { x, y, z };
            assert_eq!(BlockPos::from_packed(pos.to_packed()), pos);
        }
        let section_cases = [
            (0, 0, 0),
            (-1, -4, 15),
            (-2_097_152, -524_288, -2_097_152),
            (2_097_151, 524_287, 2_097_151),
            (-1234, 19, 5678),
        ];
        for (x, y, z) in section_cases {
            let pos = SectionPos { x, y, z };
            assert_eq!(SectionPos::from_packed(pos.to_packed()), pos);
        }
    }

    #[test]
    fn world_and_player_state_packets_round_trip() {
        use super::super::chunk::LIGHT_ARRAY_BYTES;

        let block_entity = cb::BlockEntityData {
            location: BlockPos {
                x: -17,
                y: -60,
                z: 42,
            },
            kind: 3,
            data: Some(Nbt::Compound(vec![(
                "id".into(),
                Nbt::String("minecraft:chest".into()),
            )])),
        };
        assert_eq!(
            cb::decode(&block_entity.encode().unwrap()).unwrap(),
            PlayPacket::BlockEntityData(Box::new(block_entity))
        );
        let empty_be = cb::BlockEntityData {
            location: BlockPos { x: 0, y: 64, z: 0 },
            kind: 1,
            data: None,
        };
        assert_eq!(
            cb::decode(&empty_be.encode().unwrap()).unwrap(),
            PlayPacket::BlockEntityData(Box::new(empty_be))
        );

        let block_update = cb::BlockUpdate {
            location: BlockPos {
                x: -5,
                y: -64,
                z: 99,
            },
            block_state: 412,
        };
        assert_eq!(
            cb::decode(&block_update.encode().unwrap()).unwrap(),
            PlayPacket::BlockUpdate(block_update)
        );

        let section_update = cb::SectionBlocksUpdate {
            section: SectionPos { x: -2, y: -4, z: 5 },
            records: vec![
                SectionBlockChange {
                    x: 3,
                    y: 7,
                    z: 11,
                    state: 12_345,
                },
                SectionBlockChange {
                    x: 15,
                    y: 0,
                    z: 2,
                    state: 0,
                },
            ],
        };
        let encoded_section = section_update.encode().unwrap();
        let decoded_section = cb::decode(&encoded_section).unwrap();
        assert_eq!(
            decoded_section,
            PlayPacket::SectionBlocksUpdate(section_update.clone())
        );
        if let PlayPacket::SectionBlocksUpdate(s) = decoded_section {
            assert_eq!(
                s.records[0],
                SectionBlockChange {
                    x: 3,
                    y: 7,
                    z: 11,
                    state: 12_345,
                }
            );
        }

        let light = cb::UpdateLight {
            chunk_x: -3,
            chunk_z: 14,
            light: LightData {
                sky_mask: vec![0b101],
                block_mask: vec![0b10],
                empty_sky_mask: vec![0b10],
                empty_block_mask: vec![0b1],
                sky: vec![vec![0xab; LIGHT_ARRAY_BYTES]; 2],
                block: vec![vec![0x55; LIGHT_ARRAY_BYTES]; 1],
            },
        };
        assert_eq!(
            cb::decode(&light.encode().unwrap()).unwrap(),
            PlayPacket::UpdateLight(Box::new(light))
        );

        let game_event = cb::GameEvent {
            reason: 3,
            value: 1.0,
        };
        assert_eq!(
            cb::decode(&game_event.encode().unwrap()).unwrap(),
            PlayPacket::GameEvent(game_event)
        );

        let abilities = cb::PlayerAbilities {
            flags: 0x0d,
            flying_speed: 0.05,
            walking_speed: 0.1,
        };
        assert_eq!(
            cb::decode(&abilities.encode().unwrap()).unwrap(),
            PlayPacket::PlayerAbilities(abilities)
        );

        let respawn = cb::Respawn {
            spawn: spawn(),
            copy_metadata: 0x03,
        };
        assert_eq!(
            cb::decode(&respawn.encode().unwrap()).unwrap(),
            PlayPacket::Respawn(Box::new(respawn))
        );

        let center = cb::SetChunkCacheCenter {
            chunk_x: -10,
            chunk_z: 22,
        };
        assert_eq!(
            cb::decode(&center.encode().unwrap()).unwrap(),
            PlayPacket::SetChunkCacheCenter(center)
        );
        let radius = cb::SetChunkCacheRadius { view_distance: 12 };
        assert_eq!(
            cb::decode(&radius.encode().unwrap()).unwrap(),
            PlayPacket::SetChunkCacheRadius(radius)
        );
        let spawn_pos = cb::SetDefaultSpawnPosition {
            global_pos: GlobalPos {
                dimension: "minecraft:overworld".into(),
                position: BlockPos {
                    x: 8,
                    y: 64,
                    z: -12,
                }
                .to_packed(),
            },
            yaw: 180.0,
            pitch: 0.0,
        };
        assert_eq!(
            spawn_pos.global_pos.block_pos(),
            BlockPos {
                x: 8,
                y: 64,
                z: -12
            }
        );
        assert_eq!(
            cb::decode(&spawn_pos.encode().unwrap()).unwrap(),
            PlayPacket::SetDefaultSpawnPosition(Box::new(spawn_pos))
        );
        let xp = cb::SetExperience {
            progress: 0.5,
            level: 17,
            total: 320,
        };
        assert_eq!(
            cb::decode(&xp.encode().unwrap()).unwrap(),
            PlayPacket::SetExperience(xp)
        );
        let health = cb::SetHealth {
            health: 19.5,
            food: 18,
            saturation: 4.5,
        };
        assert_eq!(
            cb::decode(&health.encode().unwrap()).unwrap(),
            PlayPacket::SetHealth(health)
        );
        let held = cb::SetHeldSlot { slot: 4 };
        assert_eq!(
            cb::decode(&held.encode().unwrap()).unwrap(),
            PlayPacket::SetHeldSlot(held)
        );
        let sim_dist = cb::SetSimulationDistance { distance: 10 };
        assert_eq!(
            cb::decode(&sim_dist.encode().unwrap()).unwrap(),
            PlayPacket::SetSimulationDistance(sim_dist)
        );
        let time = cb::UpdateTime {
            world_age: 123_456,
            time_of_day: -6000,
            tick_day_time: false,
        };
        assert_eq!(
            cb::decode(&time.encode().unwrap()).unwrap(),
            PlayPacket::UpdateTime(time)
        );

        let cmd = sb::ChatCommand {
            command: "gamemode creative".into(),
        };
        assert_eq!(
            sb::ChatCommand::decode(&cmd.encode().unwrap()).unwrap(),
            cmd
        );
        let mode = sb::ChangeGameMode { mode: 3 };
        assert_eq!(mode.encode().unwrap(), [0x04, 0x03]);
        assert_eq!(
            sb::ChangeGameMode::decode(&mode.encode().unwrap()).unwrap(),
            mode
        );
        let cc = sb::ClientCommand {
            action: sb::CLIENT_COMMAND_RESPAWN,
        };
        assert_eq!(
            sb::ClientCommand::decode(&cc.encode().unwrap()).unwrap(),
            cc
        );
        let m_pos = sb::MovePlayerPos {
            x: 1.5,
            y: -60.0,
            z: -2.25,
            flags: sb::MOVEMENT_ON_GROUND,
        };
        assert_eq!(
            sb::MovePlayerPos::decode(&m_pos.encode().unwrap()).unwrap(),
            m_pos
        );
        let m_pos_rot = sb::MovePlayerPosRot {
            x: 1.5,
            y: -60.0,
            z: -2.25,
            yaw: 45.0,
            pitch: -15.0,
            flags: sb::MOVEMENT_ON_GROUND | sb::MOVEMENT_HORIZONTAL_COLLISION,
        };
        assert_eq!(
            sb::MovePlayerPosRot::decode(&m_pos_rot.encode().unwrap()).unwrap(),
            m_pos_rot
        );
        let m_rot = sb::MovePlayerRot {
            yaw: -90.0,
            pitch: 12.5,
            flags: 0,
        };
        assert_eq!(
            sb::MovePlayerRot::decode(&m_rot.encode().unwrap()).unwrap(),
            m_rot
        );
        let m_status = sb::MovePlayerStatusOnly {
            flags: sb::MOVEMENT_ON_GROUND,
        };
        assert_eq!(
            sb::MovePlayerStatusOnly::decode(&m_status.encode().unwrap()).unwrap(),
            m_status
        );
        let sb_abil = sb::PlayerAbilities { flags: 0x02 };
        assert_eq!(
            sb::PlayerAbilities::decode(&sb_abil.encode().unwrap()).unwrap(),
            sb_abil
        );
        let input = sb::PlayerInput {
            inputs: sb::INPUT_FORWARD | sb::INPUT_SPRINT,
        };
        assert_eq!(
            sb::PlayerInput::decode(&input.encode().unwrap()).unwrap(),
            input
        );
        let sb_held = sb::SetHeldSlot { slot: 8 };
        assert_eq!(
            sb::SetHeldSlot::decode(&sb_held.encode().unwrap()).unwrap(),
            sb_held
        );
        let swing = sb::SwingArm { hand: 1 };
        assert_eq!(
            sb::SwingArm::decode(&swing.encode().unwrap()).unwrap(),
            swing
        );
    }

    #[test]
    fn section_blocks_update_takes_repeats_and_rejects_lying_counts() {
        let section = SectionPos { x: 0, y: 0, z: 0 };
        let repeated = cb::SectionBlocksUpdate {
            section,
            records: (0..5000u32)
                .map(|i| SectionBlockChange {
                    x: 1,
                    y: 2,
                    z: 3,
                    state: i,
                })
                .collect(),
        };
        assert_eq!(
            cb::decode(&repeated.encode().unwrap()).unwrap(),
            PlayPacket::SectionBlocksUpdate(repeated)
        );

        let mut raw = vec![cb::SectionBlocksUpdate::ID as u8];
        write_i64(&mut raw, section.to_packed());
        write_var_int(&mut raw, i32::MAX);
        assert!(matches!(
            cb::decode(&raw),
            Err(Error::TooManyEntries { .. })
        ));
    }

    #[test]
    fn command_tree_round_trips_and_rejects_bad_nodes() {
        let root = CommandNode {
            kind: COMMAND_NODE_ROOT,
            executable: false,
            restricted: false,
            children: vec![1, 2],
            redirect: None,
            name: None,
            parser: None,
            properties: CommandProperties::None,
            suggestion: None,
        };
        let literal = CommandNode {
            kind: COMMAND_NODE_LITERAL,
            executable: true,
            restricted: false,
            children: vec![2],
            redirect: None,
            name: Some("spawn".into()),
            parser: None,
            properties: CommandProperties::None,
            suggestion: None,
        };
        let argument = CommandNode {
            kind: COMMAND_NODE_ARGUMENT,
            executable: true,
            restricted: true,
            children: Vec::new(),
            redirect: Some(0),
            name: Some("range".into()),
            parser: Some(4),
            properties: CommandProperties::Long {
                min: Some(0),
                max: Some(100),
            },
            suggestion: Some("minecraft:ask_server".into()),
        };
        let commands = cb::Commands {
            nodes: vec![root.clone(), literal.clone(), argument.clone()],
            root: 0,
        };
        let decoded = cb::decode(&commands.encode().unwrap()).unwrap();
        assert_eq!(decoded, PlayPacket::Commands(Box::new(commands.clone())));
        if let PlayPacket::Commands(packet) = decoded {
            assert_eq!(packet.nodes[2].properties, argument.properties);
            assert_eq!(packet.nodes[2].suggestion, argument.suggestion);
        }

        let parent = CommandNode {
            children: vec![1],
            ..root.clone()
        };
        for parser in [1, 2, 3, 4] {
            let node = CommandNode {
                kind: COMMAND_NODE_ARGUMENT,
                executable: false,
                restricted: false,
                children: Vec::new(),
                redirect: None,
                name: Some("v".into()),
                parser: Some(parser),
                properties: match parser {
                    1 => CommandProperties::Float {
                        min: Some(-1.5),
                        max: Some(3.25),
                    },
                    2 => CommandProperties::Double {
                        min: None,
                        max: Some(9.5),
                    },
                    3 => CommandProperties::Int {
                        min: Some(-4),
                        max: None,
                    },
                    _ => CommandProperties::Long {
                        min: Some(-8),
                        max: Some(8),
                    },
                },
                suggestion: None,
            };
            let packet = cb::Commands {
                nodes: vec![parent.clone(), node],
                root: 0,
            };
            assert_eq!(
                cb::decode(&packet.encode().unwrap()).unwrap(),
                PlayPacket::Commands(Box::new(packet))
            );
        }
        for (parser, props) in [
            (5, CommandProperties::StringMode(2)),
            (6, CommandProperties::Entity(3)),
            (31, CommandProperties::ScoreHolder(1)),
            (43, CommandProperties::Time(50)),
            (44, CommandProperties::Registry("minecraft:item".into())),
            (48, CommandProperties::Registry("minecraft:item".into())),
            (0, CommandProperties::None),
            (56, CommandProperties::None),
        ] {
            let node = CommandNode {
                kind: COMMAND_NODE_ARGUMENT,
                executable: false,
                restricted: false,
                children: Vec::new(),
                redirect: None,
                name: Some("v".into()),
                parser: Some(parser),
                properties: props,
                suggestion: None,
            };
            let packet = cb::Commands {
                nodes: vec![parent.clone(), node],
                root: 0,
            };
            assert_eq!(
                cb::decode(&packet.encode().unwrap()).unwrap(),
                PlayPacket::Commands(Box::new(packet))
            );
        }

        let mut too_many = vec![cb::Commands::ID as u8];
        write_var_int(&mut too_many, i32::MAX);
        assert!(matches!(
            cb::decode(&too_many),
            Err(Error::TooManyEntries { .. })
        ));
        let mut bad_kind = vec![cb::Commands::ID as u8];
        write_var_int(&mut bad_kind, 1);
        bad_kind.push(3);
        write_var_int(&mut bad_kind, 0);
        write_var_int(&mut bad_kind, 0);
        assert!(matches!(
            cb::decode(&bad_kind),
            Err(Error::InvalidAction { .. })
        ));
        let mut bad_child = vec![cb::Commands::ID as u8];
        write_var_int(&mut bad_child, 1);
        bad_child.push(COMMAND_NODE_ROOT);
        write_var_int(&mut bad_child, 1);
        write_var_int(&mut bad_child, 7);
        write_var_int(&mut bad_child, 0);
        assert!(matches!(
            cb::decode(&bad_child),
            Err(Error::InvalidAction { .. })
        ));
        let mut bad_root = vec![cb::Commands::ID as u8];
        write_var_int(&mut bad_root, 1);
        bad_root.push(COMMAND_NODE_ROOT);
        write_var_int(&mut bad_root, 0);
        write_var_int(&mut bad_root, 5);
        assert!(matches!(
            cb::decode(&bad_root),
            Err(Error::InvalidAction { .. })
        ));
        let mut too_many_children = vec![cb::Commands::ID as u8];
        write_var_int(&mut too_many_children, 1);
        too_many_children.push(COMMAND_NODE_ROOT);
        write_var_int(&mut too_many_children, i32::MAX);
        assert!(matches!(
            cb::decode(&too_many_children),
            Err(Error::TooManyEntries { .. })
        ));
        let mut bad_props = vec![cb::Commands::ID as u8];
        write_var_int(&mut bad_props, 1);
        bad_props.push(COMMAND_NODE_ARGUMENT | 4);
        write_var_int(&mut bad_props, 0);
        write_string(&mut bad_props, "v", MAX_STRING_CHARS).unwrap();
        write_var_int(&mut bad_props, 4);
        bad_props.push(0);
        bad_props.push(1);
        assert!(cb::decode(&bad_props).is_err());
        let bad_encode = cb::Commands {
            nodes: vec![CommandNode {
                kind: COMMAND_NODE_ARGUMENT,
                executable: false,
                restricted: false,
                children: Vec::new(),
                redirect: None,
                name: Some("v".into()),
                parser: Some(3),
                properties: CommandProperties::Float {
                    min: None,
                    max: None,
                },
                suggestion: None,
            }],
            root: 0,
        };
        assert!(matches!(
            bad_encode.encode(),
            Err(Error::InvalidAction { .. })
        ));
    }

    #[test]
    fn cookies_resource_packs_transfer_and_plugin_message_round_trip() {
        let request = cb::CookieRequest(CookieRequest {
            key: "mako:test".into(),
        });
        assert_eq!(
            cb::decode(&request.encode().unwrap()).unwrap(),
            PlayPacket::CookieRequest(request)
        );

        let cookie = cb::StoreCookie(super::super::configuration::clientbound::StoreCookie {
            key: "mako:token".into(),
            value: vec![1, 2, 3],
        });
        assert_eq!(
            cb::decode(&cookie.encode().unwrap()).unwrap(),
            PlayPacket::StoreCookie(cookie)
        );
        let mut big_cookie = vec![cb::StoreCookie::ID as u8];
        write_string(&mut big_cookie, "k", MAX_STRING_CHARS).unwrap();
        write_var_int(&mut big_cookie, (MAX_COOKIE_BYTES + 1) as i32);
        assert!(matches!(
            cb::decode(&big_cookie),
            Err(Error::ArrayTooLong { .. })
        ));

        let mut push_body = Vec::new();
        write_uuid(&mut push_body, 0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10);
        write_string(
            &mut push_body,
            "https://example.test/p.zip",
            MAX_STRING_CHARS,
        )
        .unwrap();
        write_string(
            &mut push_body,
            "0123456789abcdef0123456789abcdef01234567",
            64,
        )
        .unwrap();
        write_bool(&mut push_body, true);
        write_bool(&mut push_body, true);
        write_network_nbt(&mut push_body, &Nbt::String("required".into())).unwrap();
        let mut push = vec![cb::ResourcePackPush::ID as u8];
        push.extend_from_slice(&push_body);
        let decoded_push = cb::decode(&push).unwrap();
        if let PlayPacket::ResourcePackPush(p) = decoded_push {
            assert_eq!(p.0.uuid, 0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10);
            assert_eq!(p.0.url, "https://example.test/p.zip");
            assert!(p.0.forced);
            assert_eq!(p.0.prompt, Some(Nbt::String("required".into())));
        } else {
            panic!("expected resource pack push");
        }
        let mut pop_body = Vec::new();
        write_bool(&mut pop_body, true);
        write_uuid(&mut pop_body, 0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10);
        let mut pop = vec![cb::ResourcePackPop::ID as u8];
        pop.extend_from_slice(&pop_body);
        if let PlayPacket::ResourcePackPop(p) = cb::decode(&pop).unwrap() {
            assert_eq!(p.0.uuid, Some(0x0102_0304_0506_0708_090a_0b0c_0d0e_0f10));
        } else {
            panic!("expected resource pack pop");
        }
        let mut pop_all_body = Vec::new();
        write_bool(&mut pop_all_body, false);
        let mut pop_all = vec![cb::ResourcePackPop::ID as u8];
        pop_all.extend_from_slice(&pop_all_body);
        if let PlayPacket::ResourcePackPop(p) = cb::decode(&pop_all).unwrap() {
            assert_eq!(p.0.uuid, None);
        } else {
            panic!("expected resource pack pop");
        }

        let mut transfer_body = Vec::new();
        write_string(&mut transfer_body, "example.test", MAX_STRING_CHARS).unwrap();
        write_var_int(&mut transfer_body, 25565);
        let mut transfer = vec![cb::Transfer::ID as u8];
        transfer.extend_from_slice(&transfer_body);
        if let PlayPacket::Transfer(t) = cb::decode(&transfer).unwrap() {
            assert_eq!(t.0.host, "example.test");
            assert_eq!(t.0.port, 25565);
        } else {
            panic!("expected transfer");
        }

        let plugin = cb::PluginMessage {
            channel: "minecraft:brand".into(),
            data: vec![5, 0x6d, 0x61, 0x6b, 0x6f],
        };
        assert_eq!(
            cb::decode(&plugin.encode().unwrap()).unwrap(),
            PlayPacket::PluginMessage(plugin)
        );
        let mut huge_plugin = vec![cb::PluginMessage::ID as u8];
        write_string(&mut huge_plugin, "minecraft:brand", MAX_STRING_CHARS).unwrap();
        huge_plugin.extend_from_slice(&vec![0; MAX_PLUGIN_MESSAGE_BYTES + 1]);
        assert!(matches!(
            cb::decode(&huge_plugin),
            Err(Error::ArrayTooLong { .. })
        ));

        let outgoing = sb::PluginMessage {
            channel: "mako:control".into(),
            data: b"{\"v\":1}".to_vec(),
        };
        let bytes = outgoing.encode().unwrap();
        assert_eq!(bytes[0], 0x15);
        assert_eq!(sb::PluginMessage::decode(&bytes).unwrap(), outgoing);

        let response = sb::CookieResponse(CookieResponse {
            key: "mako:test".into(),
            value: Some(vec![9, 9]),
        });
        assert_eq!(
            sb::CookieResponse::decode(&response.encode().unwrap()).unwrap(),
            response
        );
        let empty_response = sb::CookieResponse(CookieResponse {
            key: "mako:test".into(),
            value: None,
        });
        assert_eq!(
            sb::CookieResponse::decode(&empty_response.encode().unwrap()).unwrap(),
            empty_response
        );
        let mut big_value = vec![sb::CookieResponse::ID as u8];
        write_string(&mut big_value, "k", MAX_STRING_CHARS).unwrap();
        write_bool(&mut big_value, true);
        write_var_int(&mut big_value, (MAX_COOKIE_BYTES + 1) as i32);
        assert!(sb::CookieResponse::decode(&big_value).is_err());

        assert_eq!(
            [
                sb::RESOURCE_PACK_SUCCESSFULLY_LOADED,
                sb::RESOURCE_PACK_DECLINED,
                sb::RESOURCE_PACK_FAILED_DOWNLOAD,
                sb::RESOURCE_PACK_ACCEPTED,
                sb::RESOURCE_PACK_DOWNLOADED,
                sb::RESOURCE_PACK_INVALID_URL,
                sb::RESOURCE_PACK_FAILED_RELOAD,
                sb::RESOURCE_PACK_DISCARDED,
            ],
            [0, 1, 2, 3, 4, 5, 6, 7]
        );
        for result in [
            sb::RESOURCE_PACK_ACCEPTED,
            sb::RESOURCE_PACK_DOWNLOADED,
            sb::RESOURCE_PACK_DISCARDED,
            sb::RESOURCE_PACK_INVALID_URL,
            sb::RESOURCE_PACK_FAILED_RELOAD,
            sb::RESOURCE_PACK_SUCCESSFULLY_LOADED,
            sb::RESOURCE_PACK_DECLINED,
        ] {
            let rp = sb::ResourcePackResponse {
                uuid: 0xdead_beef,
                result,
            };
            assert_eq!(
                sb::ResourcePackResponse::decode(&rp.encode().unwrap()).unwrap(),
                rp
            );
        }
    }

    #[test]
    fn particles_explosion_combat_look_and_map_packets_round_trip() {
        let dust = Particle {
            id: 14,
            data: ParticleData::Dust {
                color: 0xff_00_ff,
                scale: 0.75,
            },
        };
        let particles = cb::LevelParticles {
            long_distance: true,
            always_show: false,
            position: [1.5, 64.0, -2.5],
            offset: [0.1, 0.2, 0.3],
            speed: 0.5,
            count: 42,
            particle: dust.clone(),
        };
        assert_eq!(
            cb::decode(&particles.encode().unwrap()).unwrap(),
            PlayPacket::LevelParticles(Box::new(particles))
        );
        for count in [i32::MAX, 1 << 20, -1, i32::MIN] {
            let packet = cb::LevelParticles {
                long_distance: false,
                always_show: false,
                position: [0.0; 3],
                offset: [0.0; 3],
                speed: 0.0,
                count,
                particle: Particle {
                    id: 0,
                    data: ParticleData::None,
                },
            };
            assert_eq!(
                cb::decode(&packet.encode().unwrap()).unwrap(),
                PlayPacket::LevelParticles(Box::new(packet)),
                "a particle count of {count} must not disconnect"
            );
        }

        let explosion = cb::Explosion {
            center: [10.0, 62.5, -4.0],
            radius: 3.0,
            block_count: 128,
            player_knockback: Some([0.25, 0.5, -0.125]),
            particle: Particle {
                id: 23,
                data: ParticleData::None,
            },
            sound: SoundHolder::Registry(17),
            block_particles: vec![
                cb::ExplosionParticle {
                    particle: dust,
                    scaling: 1.5,
                    speed: 0.25,
                    weight: 4,
                },
                cb::ExplosionParticle {
                    particle: Particle {
                        id: 0,
                        data: ParticleData::None,
                    },
                    scaling: 0.5,
                    speed: 1.0,
                    weight: 1,
                },
            ],
        };
        assert_eq!(
            cb::decode(&explosion.encode().unwrap()).unwrap(),
            PlayPacket::Explosion(Box::new(explosion.clone()))
        );
        let mut too_many_ep = vec![cb::Explosion::ID as u8];
        for _ in 0..3 {
            write_f64(&mut too_many_ep, 0.0);
        }
        write_f32(&mut too_many_ep, 1.0);
        write_i32(&mut too_many_ep, 0);
        write_bool(&mut too_many_ep, false);
        write_var_int(&mut too_many_ep, 0);
        write_var_int(&mut too_many_ep, 1);
        write_var_int(&mut too_many_ep, i32::MAX);
        assert!(matches!(
            cb::decode(&too_many_ep),
            Err(Error::TooManyEntries { .. })
        ));
        let big_explosion = cb::Explosion {
            block_particles: (0..2000)
                .map(|weight| cb::ExplosionParticle {
                    particle: Particle {
                        id: 0,
                        data: ParticleData::None,
                    },
                    scaling: 1.0,
                    speed: 1.0,
                    weight,
                })
                .collect(),
            ..explosion
        };
        assert_eq!(
            cb::decode(&big_explosion.encode().unwrap()).unwrap(),
            PlayPacket::Explosion(Box::new(big_explosion))
        );

        assert_eq!(
            cb::decode(&cb::PlayerCombatEnter.encode().unwrap()).unwrap(),
            PlayPacket::PlayerCombatEnter
        );
        let combat_end = cb::PlayerCombatEnd { duration: 77 };
        assert_eq!(
            cb::decode(&combat_end.encode().unwrap()).unwrap(),
            PlayPacket::PlayerCombatEnd(combat_end)
        );

        let look_pos = cb::PlayerLookAt {
            anchor: cb::LookAtAnchor::Eyes,
            position: [5.0, 70.0, -9.25],
            entity: None,
        };
        assert_eq!(
            cb::decode(&look_pos.encode().unwrap()).unwrap(),
            PlayPacket::PlayerLookAt(look_pos)
        );
        let look_entity = cb::PlayerLookAt {
            anchor: cb::LookAtAnchor::Feet,
            position: [0.0; 3],
            entity: Some(cb::LookAtEntity {
                entity_id: 9001,
                anchor: cb::LookAtAnchor::Eyes,
            }),
        };
        assert_eq!(
            cb::decode(&look_entity.encode().unwrap()).unwrap(),
            PlayPacket::PlayerLookAt(look_entity)
        );
        let mut bad_anchor = vec![cb::PlayerLookAt::ID as u8];
        write_var_int(&mut bad_anchor, 4);
        assert!(matches!(
            cb::decode(&bad_anchor),
            Err(Error::InvalidAction { .. })
        ));

        for (op, data) in [
            (
                cb::WaypointOperation::Track,
                cb::WaypointData::Block { x: 1, y: 2, z: 3 },
            ),
            (
                cb::WaypointOperation::Untrack,
                cb::WaypointData::Chunk { x: -4, z: 7 },
            ),
            (
                cb::WaypointOperation::Update,
                cb::WaypointData::Azimuth(0.5),
            ),
            (cb::WaypointOperation::Track, cb::WaypointData::Empty),
        ] {
            let waypoint = cb::TrackedWaypoint {
                operation: op,
                waypoint: cb::Waypoint {
                    identifier: cb::WaypointId::Named("spawn".into()),
                    icon: cb::WaypointIcon {
                        style: "minecraft:default".into(),
                        color: Some([0xff, 0x80, 0x00]),
                    },
                    data,
                },
            };
            assert_eq!(
                cb::decode(&waypoint.encode().unwrap()).unwrap(),
                PlayPacket::TrackedWaypoint(Box::new(waypoint))
            );
        }
        let uuid_waypoint = cb::TrackedWaypoint {
            operation: cb::WaypointOperation::Update,
            waypoint: cb::Waypoint {
                identifier: cb::WaypointId::Uuid(0x1122_3344_5566_7788_99aa_bbcc_ddee_ff00),
                icon: cb::WaypointIcon {
                    style: "minecraft:default".into(),
                    color: None,
                },
                data: cb::WaypointData::Empty,
            },
        };
        assert_eq!(
            cb::decode(&uuid_waypoint.encode().unwrap()).unwrap(),
            PlayPacket::TrackedWaypoint(Box::new(uuid_waypoint))
        );
        let mut bad_op = Vec::new();
        write_var_int(&mut bad_op, cb::TrackedWaypoint::ID);
        write_var_int(&mut bad_op, 3);
        assert!(matches!(
            cb::decode(&bad_op),
            Err(Error::InvalidAction { .. })
        ));
        let mut bad_waypoint_kind = Vec::new();
        write_var_int(&mut bad_waypoint_kind, cb::TrackedWaypoint::ID);
        write_var_int(&mut bad_waypoint_kind, 0);
        write_bool(&mut bad_waypoint_kind, false);
        write_string(&mut bad_waypoint_kind, "w", MAX_STRING_CHARS).unwrap();
        write_string(
            &mut bad_waypoint_kind,
            "minecraft:default",
            MAX_STRING_CHARS,
        )
        .unwrap();
        write_bool(&mut bad_waypoint_kind, false);
        write_var_int(&mut bad_waypoint_kind, 9);
        assert!(matches!(
            cb::decode(&bad_waypoint_kind),
            Err(Error::InvalidAction { .. })
        ));

        let map = cb::MapItemData {
            map_id: 41,
            scale: 2,
            locked: true,
            icons: Some(vec![
                cb::MapIcon {
                    kind: 1,
                    x: -10,
                    z: 12,
                    direction: 3,
                    name: None,
                },
                cb::MapIcon {
                    kind: 27,
                    x: 100,
                    z: -100,
                    direction: 15,
                    name: Some(Nbt::String("marker".into())),
                },
            ]),
            patch: Some(cb::MapPatch {
                columns: 4,
                rows: 2,
                x: 3,
                y: 9,
                colors: vec![0x21; 8],
            }),
        };
        assert_eq!(
            cb::decode(&map.encode().unwrap()).unwrap(),
            PlayPacket::MapItemData(Box::new(map))
        );
        let empty_map = cb::MapItemData {
            map_id: -3,
            scale: 0,
            locked: false,
            icons: None,
            patch: None,
        };
        assert_eq!(
            cb::decode(&empty_map.encode().unwrap()).unwrap(),
            PlayPacket::MapItemData(Box::new(empty_map))
        );
        let mut too_many_icons = vec![cb::MapItemData::ID as u8];
        write_var_int(&mut too_many_icons, 0);
        write_i8(&mut too_many_icons, 0);
        write_bool(&mut too_many_icons, false);
        write_bool(&mut too_many_icons, true);
        write_var_int(&mut too_many_icons, i32::MAX);
        assert!(matches!(
            cb::decode(&too_many_icons),
            Err(Error::TooManyEntries { .. })
        ));
        let mut huge_patch = vec![cb::MapItemData::ID as u8];
        write_var_int(&mut huge_patch, 0);
        write_i8(&mut huge_patch, 0);
        write_bool(&mut huge_patch, false);
        write_bool(&mut huge_patch, false);
        write_u8(&mut huge_patch, 1);
        write_u8(&mut huge_patch, 1);
        write_u8(&mut huge_patch, 0);
        write_u8(&mut huge_patch, 0);
        write_var_int(&mut huge_patch, (MAX_MAP_COLORS + 1) as i32);
        assert!(matches!(
            cb::decode(&huge_patch),
            Err(Error::TooManyEntries { .. })
        ));
        let mut mismatched_patch = vec![cb::MapItemData::ID as u8];
        write_var_int(&mut mismatched_patch, 0);
        write_i8(&mut mismatched_patch, 0);
        write_bool(&mut mismatched_patch, false);
        write_bool(&mut mismatched_patch, false);
        write_u8(&mut mismatched_patch, 4);
        write_u8(&mut mismatched_patch, 4);
        write_u8(&mut mismatched_patch, 0);
        write_u8(&mut mismatched_patch, 0);
        write_var_int(&mut mismatched_patch, 5);
        mismatched_patch.extend_from_slice(&[0; 5]);
        assert!(matches!(
            cb::decode(&mismatched_patch),
            Err(Error::ChunkDataLength { .. })
        ));
    }

    #[test]
    fn serverbound_container_item_and_misc_packets_round_trip() {
        let vehicle = sb::MoveVehicle {
            position: [1.0, 2.5, -3.0],
            yaw: 45.0,
            pitch: -10.0,
            on_ground: true,
        };
        assert_eq!(
            sb::MoveVehicle::decode(&vehicle.encode().unwrap()).unwrap(),
            vehicle
        );
        let button = sb::ContainerButtonClick {
            container_id: 2,
            button: 7,
        };
        assert_eq!(
            sb::ContainerButtonClick::decode(&button.encode().unwrap()).unwrap(),
            button
        );
        let slot_state = sb::ContainerSlotStateChanged {
            slot_id: 5,
            container_id: 2,
            state: true,
        };
        assert_eq!(
            sb::ContainerSlotStateChanged::decode(&slot_state.encode().unwrap()).unwrap(),
            slot_state
        );
        let pick_block = sb::PickItemFromBlock {
            position: BlockPos {
                x: -12,
                y: 64,
                z: 300,
            },
            include_data: true,
        };
        assert_eq!(
            sb::PickItemFromBlock::decode(&pick_block.encode().unwrap()).unwrap(),
            pick_block
        );
        let pick_entity = sb::PickItemFromEntity {
            entity_id: 456,
            include_data: false,
        };
        assert_eq!(
            sb::PickItemFromEntity::decode(&pick_entity.encode().unwrap()).unwrap(),
            pick_entity
        );
        let recipe = sb::PlaceRecipe {
            container_id: 1,
            recipe: 9,
            make_all: true,
        };
        assert_eq!(
            sb::PlaceRecipe::decode(&recipe.encode().unwrap()).unwrap(),
            recipe
        );
        let trade = sb::SelectTrade { slot: 3 };
        assert_eq!(
            sb::SelectTrade::decode(&trade.encode().unwrap()).unwrap(),
            trade
        );
        let book = sb::EditBook {
            hand: 0,
            pages: vec!["first page".into(), "second page".into()],
            title: Some("My Book".into()),
        };
        assert_eq!(sb::EditBook::decode(&book.encode().unwrap()).unwrap(), book);
        let unsigned = sb::EditBook {
            hand: 1,
            pages: vec!["only".into()],
            title: None,
        };
        assert_eq!(
            sb::EditBook::decode(&unsigned.encode().unwrap()).unwrap(),
            unsigned
        );
        let too_many_pages = sb::EditBook {
            hand: 0,
            pages: vec!["p".into(); MAX_BOOK_PAGES + 1],
            title: None,
        };
        assert!(matches!(
            too_many_pages.encode(),
            Err(Error::TooManyEntries { .. })
        ));
        let mut too_long_title = vec![sb::EditBook::ID as u8];
        write_var_int(&mut too_long_title, 0);
        write_var_int(&mut too_long_title, 0);
        write_bool(&mut too_long_title, true);
        write_var_int(&mut too_long_title, (MAX_BOOK_TITLE_CHARS + 1) as i32);
        too_long_title.extend_from_slice(&[b'a'; MAX_BOOK_TITLE_CHARS + 1]);
        assert!(matches!(
            sb::EditBook::decode(&too_long_title),
            Err(Error::StringTooLong { .. })
        ));
        let sign = sb::SignUpdate {
            position: BlockPos {
                x: 10,
                y: -30,
                z: -5,
            },
            front: true,
            lines: [
                "line one".into(),
                "line two".into(),
                "line three".into(),
                "line four".into(),
            ],
        };
        assert_eq!(
            sb::SignUpdate::decode(&sign.encode().unwrap()).unwrap(),
            sign
        );
        let name = sb::NameItem {
            name: "Super Sword".into(),
        };
        assert_eq!(sb::NameItem::decode(&name.encode().unwrap()).unwrap(), name);
        let tp = sb::TeleportToEntity {
            target: 0xaabb_ccdd_eeff_0011_2233_4455_6677_8899,
        };
        assert_eq!(
            sb::TeleportToEntity::decode(&tp.encode().unwrap()).unwrap(),
            tp
        );
    }

    #[test]
    fn steer_boat_round_trip() {
        let packet = sb::SteerBoat {
            left_paddle: true,
            right_paddle: false,
        };
        let encoded = packet.encode().unwrap();
        assert_eq!(encoded, vec![0x22, 0x01, 0x00]);
        assert_eq!(sb::SteerBoat::decode(&encoded).unwrap(), packet);

        assert!(sb::SteerBoat::decode(&[0x22, 0x01]).is_err());
    }

    #[test]
    fn update_tags_decodes_byte_exact() {
        let mut bytes = vec![0x84, 0x01, 0x01, 0x0f];
        bytes.extend(b"minecraft:block");
        bytes.push(0x01);
        bytes.push(0x1a);
        bytes.extend(b"minecraft:mineable/pickaxe");
        bytes.extend([0x02, 0x01, 0x02]);
        let decoded = cb::decode(&bytes).unwrap();
        assert!(matches!(
            decoded,
            PlayPacket::UpdateTags(ref t)
                if t.0.registries.len() == 1
                    && t.0.registries[0].registry == "minecraft:block"
                    && t.0.registries[0].tags.len() == 1
                    && t.0.registries[0].tags[0].name == "minecraft:mineable/pickaxe"
                    && t.0.registries[0].tags[0].entries == vec![1, 2]
        ));
        if let PlayPacket::UpdateTags(t) = decoded {
            assert_eq!(t.encode().unwrap(), bytes);
        }

        let mut over = vec![0x84, 0x01];
        write_var_int(
            &mut over,
            (super::super::configuration::MAX_REGISTRIES + 1) as i32,
        );
        assert!(cb::decode(&over).is_err());

        assert!(cb::decode(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn command_tree_with_thousands_of_root_commands_decodes() {
        let literals = 3000;
        let mut nodes = vec![CommandNode {
            kind: COMMAND_NODE_ROOT,
            executable: false,
            restricted: false,
            children: (1..=literals).collect(),
            redirect: None,
            name: None,
            parser: None,
            properties: CommandProperties::None,
            suggestion: None,
        }];
        for i in 0..literals {
            nodes.push(CommandNode {
                kind: COMMAND_NODE_LITERAL,
                executable: true,
                restricted: false,
                children: Vec::new(),
                redirect: None,
                name: Some(format!("plugin{i}")),
                parser: None,
                properties: CommandProperties::None,
                suggestion: None,
            });
        }
        let packet = cb::Commands { nodes, root: 0 };
        let PlayPacket::Commands(decoded) = cb::decode(&packet.encode().unwrap()).unwrap() else {
            panic!("not a command tree");
        };
        assert_eq!(decoded.nodes[0].children.len(), 3000);
        assert_eq!(*decoded, packet);
    }

    #[test]
    fn command_tree_with_a_lying_length_fails_cleanly() {
        let mut raw = vec![cb::Commands::ID as u8];
        write_var_int(&mut raw, i32::MAX);
        raw.extend_from_slice(&[0; 8]);
        assert!(matches!(
            cb::decode(&raw),
            Err(Error::TooManyEntries { max: 4, .. })
        ));

        let mut raw = vec![cb::Commands::ID as u8];
        write_var_int(&mut raw, 1);
        write_u8(&mut raw, COMMAND_NODE_ROOT);
        write_var_int(&mut raw, i32::MAX);
        write_var_int(&mut raw, 0);
        assert!(matches!(
            cb::decode(&raw),
            Err(Error::TooManyEntries { .. })
        ));
    }

    #[test]
    fn many_world_names_and_map_icons_decode() {
        let mut join = login();
        join.world_names = (0..3000).map(|i| format!("plugin:world_{i}")).collect();
        assert_eq!(
            cb::decode(&join.encode().unwrap()).unwrap(),
            PlayPacket::Login(Box::new(join))
        );

        let map = cb::MapItemData {
            map_id: 1,
            scale: 0,
            locked: false,
            icons: Some(
                (0..1000)
                    .map(|i| cb::MapIcon {
                        kind: 0,
                        x: i as i8,
                        z: 0,
                        direction: 0,
                        name: None,
                    })
                    .collect(),
            ),
            patch: None,
        };
        assert_eq!(
            cb::decode(&map.encode().unwrap()).unwrap(),
            PlayPacket::MapItemData(Box::new(map))
        );

        let mut lying = vec![cb::Login::ID as u8];
        write_i32(&mut lying, 1);
        write_bool(&mut lying, false);
        write_var_int(&mut lying, i32::MAX);
        assert!(matches!(
            cb::decode(&lying),
            Err(Error::TooManyEntries { .. })
        ));
    }
}
