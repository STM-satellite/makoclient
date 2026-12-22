use std::io::Read;

use super::configuration::whole_body;
use super::hud::{
    SoundHolder, bounded_count, check_len, read_opt_nbt, write_opt_nbt, write_plus_one,
};
use super::login::{ProfileProperty, read_properties_bounded, write_properties_bounded};
use super::nbt::{
    Nbt, read_network_nbt, read_optional_network_nbt, write_network_nbt, write_optional_network_nbt,
};
use super::play::GlobalPos;
use crate::codec::{
    MAX_STRING_CHARS, read_bool, read_f32, read_f64, read_i16, read_i32, read_string, read_u8,
    read_uuid, read_var_int, write_bool, write_f32, write_f64, write_i16, write_i32, write_string,
    write_u8, write_uuid, write_var_int,
};
use crate::error::{Error, Result};
use crate::packet::Packet;

pub const MAX_SLOT_DEPTH: usize = 8;
pub const MAX_EFFECT_DEPTH: usize = 8;
pub const MAX_COMPONENTS: usize = 256;
pub const MAX_CONTAINER_SLOTS: usize = 256;
pub const MAX_TRADES: usize = 256;
pub const MAX_EQUIPMENT_SLOTS: usize = 16;
pub const MAX_PROFILE_PROPERTIES: usize = 64;

pub(super) fn read_opt<T>(
    r: &mut &[u8],
    f: impl FnOnce(&mut &[u8]) -> Result<T>,
) -> Result<Option<T>> {
    if read_bool(r)? {
        f(r).map(Some)
    } else {
        Ok(None)
    }
}

pub(super) fn write_opt<T>(
    out: &mut Vec<u8>,
    value: Option<&T>,
    f: impl FnOnce(&T, &mut Vec<u8>) -> Result<()>,
) -> Result<()> {
    write_bool(out, value.is_some());
    if let Some(v) = value {
        f(v, out)?;
    }
    Ok(())
}

pub(super) fn read_vec<T>(
    r: &mut &[u8],
    max: usize,
    mut f: impl FnMut(&mut &[u8]) -> Result<T>,
) -> Result<Vec<T>> {
    let count = bounded_count(r, max)?;
    let mut items = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        items.push(f(r)?);
    }
    Ok(items)
}

/// Reads a list the protocol leaves unbounded: its length is limited only by
/// the bytes left in the packet.
pub(super) fn read_list<T>(
    r: &mut &[u8],
    mut f: impl FnMut(&mut &[u8]) -> Result<T>,
) -> Result<Vec<T>> {
    // Every element takes at least one byte.
    let count = super::read_count(r, 1)?;
    let mut items = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        items.push(f(r)?);
    }
    Ok(items)
}

pub(super) fn write_list<T>(
    out: &mut Vec<u8>,
    items: &[T],
    f: impl FnMut(&T, &mut Vec<u8>) -> Result<()>,
) -> Result<()> {
    write_vec(out, items, i32::MAX as usize, f)
}

pub(super) fn write_vec<T>(
    out: &mut Vec<u8>,
    items: &[T],
    max: usize,
    mut f: impl FnMut(&T, &mut Vec<u8>) -> Result<()>,
) -> Result<()> {
    write_var_int(out, check_len(items.len(), max)?);
    for item in items {
        f(item, out)?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HolderSet {
    Tag(String),
    Ids(Vec<i32>),
}

impl HolderSet {
    pub fn read(r: &mut &[u8]) -> Result<Self> {
        let count = read_var_int(r)?;
        if count < 0 {
            return Err(Error::NegativeLength(i64::from(count)));
        }
        if count == 0 {
            return Ok(Self::Tag(read_string(r, MAX_STRING_CHARS)?));
        }
        // The length is sent plus one. Each id takes at least one byte, so
        // the rest of the packet bounds it.
        let len = (count - 1) as usize;
        if len > r.len() {
            return Err(Error::TooManyEntries { len, max: r.len() });
        }
        let mut ids = Vec::with_capacity(len.min(64));
        for _ in 0..len {
            ids.push(read_var_int(r)?);
        }
        Ok(Self::Ids(ids))
    }

    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        match self {
            Self::Tag(name) => {
                write_var_int(out, 0);
                write_string(out, name, MAX_STRING_CHARS)
            }
            Self::Ids(ids) => {
                let len = check_len(ids.len(), i32::MAX as usize - 1)?;
                write_var_int(out, len + 1);
                for &id in ids {
                    write_var_int(out, id);
                }
                Ok(())
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryHolder<T> {
    Registry(i32),
    Direct(Box<T>),
}

impl<T> RegistryHolder<T> {
    pub fn read_with(r: &mut &[u8], f: impl FnOnce(&mut &[u8]) -> Result<T>) -> Result<Self> {
        let raw = read_var_int(r)?;
        if raw < 0 {
            return Err(Error::NegativeLength(i64::from(raw)));
        }
        if raw == 0 {
            Ok(Self::Direct(Box::new(f(r)?)))
        } else {
            Ok(Self::Registry(raw - 1))
        }
    }

    pub fn write_with(
        &self,
        out: &mut Vec<u8>,
        f: impl FnOnce(&T, &mut Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        match self {
            Self::Registry(id) => write_plus_one(out, *id),
            Self::Direct(value) => {
                write_var_int(out, 0);
                f(value, out)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EitherHolder<T> {
    Holder(T),
    Key(String),
}

impl<T> EitherHolder<T> {
    pub fn read_with(r: &mut &[u8], f: impl FnOnce(&mut &[u8]) -> Result<T>) -> Result<Self> {
        if read_bool(r)? {
            f(r).map(Self::Holder)
        } else {
            read_string(r, MAX_STRING_CHARS).map(Self::Key)
        }
    }

    pub fn write_with(
        &self,
        out: &mut Vec<u8>,
        f: impl FnOnce(&T, &mut Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        match self {
            Self::Holder(v) => {
                write_bool(out, true);
                f(v, out)
            }
            Self::Key(k) => {
                write_bool(out, false);
                write_string(out, k, MAX_STRING_CHARS)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaintingVariantData {
    pub width: i32,
    pub height: i32,
    pub asset_id: String,
    pub title: Option<Nbt>,
    pub author: Option<Nbt>,
}

impl PaintingVariantData {
    pub fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            width: read_i32(r)?,
            height: read_i32(r)?,
            asset_id: read_string(r, MAX_STRING_CHARS)?,
            title: read_opt_nbt(r)?,
            author: read_opt_nbt(r)?,
        })
    }

    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_i32(out, self.width);
        write_i32(out, self.height);
        write_string(out, &self.asset_id, MAX_STRING_CHARS)?;
        write_opt_nbt(out, self.title.as_ref())?;
        write_opt_nbt(out, self.author.as_ref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PlayerSkinPatch {
    pub body: Option<String>,
    pub cape: Option<String>,
    pub elytra: Option<String>,
    pub model: Option<i32>,
}

impl PlayerSkinPatch {
    pub fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            body: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
            cape: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
            elytra: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
            model: read_opt(r, |s| read_var_int(s))?,
        })
    }

    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_opt(out, self.body.as_ref(), |v, o| {
            write_string(o, v, MAX_STRING_CHARS)
        })?;
        write_opt(out, self.cape.as_ref(), |v, o| {
            write_string(o, v, MAX_STRING_CHARS)
        })?;
        write_opt(out, self.elytra.as_ref(), |v, o| {
            write_string(o, v, MAX_STRING_CHARS)
        })?;
        write_opt(out, self.model.as_ref(), |&v, o| {
            write_var_int(o, v);
            Ok(())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileKind {
    Partial {
        name: Option<String>,
        uuid: Option<u128>,
        properties: Vec<ProfileProperty>,
    },
    Complete {
        uuid: u128,
        name: String,
        properties: Vec<ProfileProperty>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvableProfile {
    pub profile: ProfileKind,
    pub skin_patch: PlayerSkinPatch,
}

impl ResolvableProfile {
    pub fn read(r: &mut &[u8]) -> Result<Self> {
        let profile = match read_var_int(r)? {
            0 => ProfileKind::Partial {
                name: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
                uuid: read_opt(r, |s| read_uuid(s))?,
                properties: read_properties_bounded(r, MAX_PROFILE_PROPERTIES)?,
            },
            1 => ProfileKind::Complete {
                uuid: read_uuid(r)?,
                name: read_string(r, MAX_STRING_CHARS)?,
                properties: read_properties_bounded(r, MAX_PROFILE_PROPERTIES)?,
            },
            value => {
                return Err(Error::InvalidAction {
                    what: "profile kind",
                    value,
                });
            }
        };
        let skin_patch = PlayerSkinPatch::read(r)?;
        Ok(Self {
            profile,
            skin_patch,
        })
    }

    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        match &self.profile {
            ProfileKind::Partial {
                name,
                uuid,
                properties,
            } => {
                write_var_int(out, 0);
                write_opt(out, name.as_ref(), |v, o| {
                    write_string(o, v, MAX_STRING_CHARS)
                })?;
                write_opt(out, uuid.as_ref(), |&v, o| {
                    write_uuid(o, v);
                    Ok(())
                })?;
                write_properties_bounded(out, properties, MAX_PROFILE_PROPERTIES)?;
            }
            ProfileKind::Complete {
                uuid,
                name,
                properties,
            } => {
                write_var_int(out, 1);
                write_uuid(out, *uuid);
                write_string(out, name, MAX_STRING_CHARS)?;
                write_properties_bounded(out, properties, MAX_PROFILE_PROPERTIES)?;
            }
        }
        self.skin_patch.write(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectDetails {
    pub amplifier: i32,
    pub duration: i32,
    pub ambient: bool,
    pub show_particles: bool,
    pub show_icon: bool,
    pub hidden_effect: Option<Box<EffectDetails>>,
}

impl EffectDetails {
    fn read_depth(r: &mut &[u8], depth: usize) -> Result<Self> {
        if depth >= MAX_EFFECT_DEPTH {
            return Err(Error::SlotTooDeep);
        }
        Ok(Self {
            amplifier: read_var_int(r)?,
            duration: read_var_int(r)?,
            ambient: read_bool(r)?,
            show_particles: read_bool(r)?,
            show_icon: read_bool(r)?,
            hidden_effect: read_opt(r, |s| Self::read_depth(s, depth + 1).map(Box::new))?,
        })
    }

    fn write_depth(&self, out: &mut Vec<u8>, depth: usize) -> Result<()> {
        if depth >= MAX_EFFECT_DEPTH {
            return Err(Error::SlotTooDeep);
        }
        write_var_int(out, self.amplifier);
        write_var_int(out, self.duration);
        write_bool(out, self.ambient);
        write_bool(out, self.show_particles);
        write_bool(out, self.show_icon);
        write_opt(out, self.hidden_effect.as_deref(), |v, o| {
            v.write_depth(o, depth + 1)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PotionEffect {
    pub id: i32,
    pub details: EffectDetails,
}

impl PotionEffect {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            id: read_var_int(r)?,
            details: EffectDetails::read_depth(r, 0)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_var_int(out, self.id);
        self.details.write_depth(out, 0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConsumeEffect {
    ApplyEffects {
        effects: Vec<PotionEffect>,
        probability: f32,
    },
    RemoveEffects(HolderSet),
    ClearAllEffects,
    TeleportRandomly(f32),
    PlaySound(SoundHolder),
}

impl ConsumeEffect {
    fn read(r: &mut &[u8]) -> Result<Self> {
        match read_var_int(r)? {
            0 => Ok(Self::ApplyEffects {
                effects: read_list(r, PotionEffect::read)?,
                probability: read_f32(r)?,
            }),
            1 => Ok(Self::RemoveEffects(HolderSet::read(r)?)),
            2 => Ok(Self::ClearAllEffects),
            3 => Ok(Self::TeleportRandomly(read_f32(r)?)),
            4 => Ok(Self::PlaySound(SoundHolder::read(r)?)),
            value => Err(Error::InvalidAction {
                what: "consume effect",
                value,
            }),
        }
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        match self {
            Self::ApplyEffects {
                effects,
                probability,
            } => {
                write_var_int(out, 0);
                write_list(out, effects, PotionEffect::write)?;
                write_f32(out, *probability);
                Ok(())
            }
            Self::RemoveEffects(set) => {
                write_var_int(out, 1);
                set.write(out)
            }
            Self::ClearAllEffects => {
                write_var_int(out, 2);
                Ok(())
            }
            Self::TeleportRandomly(diameter) => {
                write_var_int(out, 3);
                write_f32(out, *diameter);
                Ok(())
            }
            Self::PlaySound(sound) => {
                write_var_int(out, 4);
                sound.write(out)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FireworkExplosion {
    pub shape: i32,
    pub colors: Vec<i32>,
    pub fade_colors: Vec<i32>,
    pub has_trail: bool,
    pub has_twinkle: bool,
}

impl FireworkExplosion {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            shape: read_var_int(r)?,
            colors: read_list(r, |s| read_i32(s))?,
            fade_colors: read_list(r, |s| read_i32(s))?,
            has_trail: read_bool(r)?,
            has_twinkle: read_bool(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_var_int(out, self.shape);
        write_list(out, &self.colors, |&c, o| {
            write_i32(o, c);
            Ok(())
        })?;
        write_list(out, &self.fade_colors, |&c, o| {
            write_i32(o, c);
            Ok(())
        })?;
        write_bool(out, self.has_trail);
        write_bool(out, self.has_twinkle);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerPatternData {
    pub asset_id: String,
    pub translation_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BannerPatternLayer {
    pub pattern: RegistryHolder<BannerPatternData>,
    pub color: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrimMaterialData {
    pub asset_base: String,
    pub override_armor_assets: Vec<(String, String)>,
    pub description: Nbt,
}

impl TrimMaterialData {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            asset_base: read_string(r, MAX_STRING_CHARS)?,
            override_armor_assets: read_list(r, |s| {
                Ok((
                    read_string(s, MAX_STRING_CHARS)?,
                    read_string(s, MAX_STRING_CHARS)?,
                ))
            })?,
            description: read_network_nbt(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_string(out, &self.asset_base, MAX_STRING_CHARS)?;
        write_list(out, &self.override_armor_assets, |(k, v), o| {
            write_string(o, k, MAX_STRING_CHARS)?;
            write_string(o, v, MAX_STRING_CHARS)
        })?;
        write_network_nbt(out, &self.description)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrimPatternData {
    pub asset_id: String,
    pub description: Nbt,
    pub decal: bool,
}

impl TrimPatternData {
    pub(crate) fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            asset_id: read_string(r, MAX_STRING_CHARS)?,
            description: read_network_nbt(r)?,
            decal: read_bool(r)?,
        })
    }

    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_string(out, &self.asset_id, MAX_STRING_CHARS)?;
        write_network_nbt(out, &self.description)?;
        write_bool(out, self.decal);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct InstrumentData {
    pub sound: SoundHolder,
    pub use_duration: f32,
    pub range: f32,
    pub description: Nbt,
}

impl InstrumentData {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            sound: SoundHolder::read(r)?,
            use_duration: read_f32(r)?,
            range: read_f32(r)?,
            description: read_network_nbt(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        self.sound.write(out)?;
        write_f32(out, self.use_duration);
        write_f32(out, self.range);
        write_network_nbt(out, &self.description)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct JukeboxSongData {
    pub sound: SoundHolder,
    pub description: Nbt,
    pub length_seconds: f32,
    pub comparator_output: i32,
}

impl JukeboxSongData {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            sound: SoundHolder::read(r)?,
            description: read_network_nbt(r)?,
            length_seconds: read_f32(r)?,
            comparator_output: read_var_int(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        self.sound.write(out)?;
        write_network_nbt(out, &self.description)?;
        write_f32(out, self.length_seconds);
        write_var_int(out, self.comparator_output);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KineticCondition {
    pub max_duration_ticks: i32,
    pub min_speed: f32,
    pub min_relative_speed: f32,
}

impl KineticCondition {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            max_duration_ticks: read_var_int(r)?,
            min_speed: read_f32(r)?,
            min_relative_speed: read_f32(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_var_int(out, self.max_duration_ticks);
        write_f32(out, self.min_speed);
        write_f32(out, self.min_relative_speed);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropertyValue {
    Exact(String),
    Range { min: String, max: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyMatcher {
    pub name: String,
    pub value: PropertyValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartialMatcher {
    pub id: i32,
    pub value: Nbt,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DataComponentMatchers {
    pub exact: Vec<DataComponent>,
    pub partial: Vec<PartialMatcher>,
}

impl DataComponentMatchers {
    fn read_depth(r: &mut &[u8], depth: usize) -> Result<Self> {
        let exact = read_vec(r, MAX_COMPONENTS, |s| DataComponent::read_depth(s, depth))?;
        let partial = read_vec(r, MAX_COMPONENTS, |s| {
            Ok(PartialMatcher {
                id: read_var_int(s)?,
                value: read_network_nbt(s)?,
            })
        })?;
        Ok(Self { exact, partial })
    }

    fn write_depth(&self, out: &mut Vec<u8>, depth: usize) -> Result<()> {
        write_vec(out, &self.exact, MAX_COMPONENTS, |c, o| {
            c.write_depth(o, depth)
        })?;
        write_vec(out, &self.partial, MAX_COMPONENTS, |p, o| {
            write_var_int(o, p.id);
            write_network_nbt(o, &p.value)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlockPredicate {
    pub blocks: Option<HolderSet>,
    pub properties: Option<Vec<PropertyMatcher>>,
    pub nbt: Option<Nbt>,
    pub components: DataComponentMatchers,
}

impl BlockPredicate {
    fn read_depth(r: &mut &[u8], depth: usize) -> Result<Self> {
        let blocks = read_opt(r, HolderSet::read)?;
        let properties = read_opt(r, |s| {
            read_list(s, |s| {
                let name = read_string(s, MAX_STRING_CHARS)?;
                let value = if read_bool(s)? {
                    PropertyValue::Exact(read_string(s, MAX_STRING_CHARS)?)
                } else {
                    PropertyValue::Range {
                        min: read_string(s, MAX_STRING_CHARS)?,
                        max: read_string(s, MAX_STRING_CHARS)?,
                    }
                };
                Ok(PropertyMatcher { name, value })
            })
        })?;
        let nbt = read_optional_network_nbt(r)?;
        let components = DataComponentMatchers::read_depth(r, depth)?;
        Ok(Self {
            blocks,
            properties,
            nbt,
            components,
        })
    }

    fn write_depth(&self, out: &mut Vec<u8>, depth: usize) -> Result<()> {
        write_opt(out, self.blocks.as_ref(), HolderSet::write)?;
        write_opt(out, self.properties.as_ref(), |props, o| {
            write_list(o, props, |p, o| {
                write_string(o, &p.name, MAX_STRING_CHARS)?;
                match &p.value {
                    PropertyValue::Exact(v) => {
                        write_bool(o, true);
                        write_string(o, v, MAX_STRING_CHARS)
                    }
                    PropertyValue::Range { min, max } => {
                        write_bool(o, false);
                        write_string(o, min, MAX_STRING_CHARS)?;
                        write_string(o, max, MAX_STRING_CHARS)
                    }
                }
            })
        })?;
        write_optional_network_nbt(out, self.nbt.as_ref())?;
        self.components.write_depth(out, depth)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UseEffects {
    pub can_sprint: bool,
    pub interact_vibrations: bool,
    pub speed_multiplier: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ModifierDisplay {
    Default,
    Hidden,
    Override(Nbt),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttributeModifierEntry {
    pub attribute_id: i32,
    pub id: String,
    pub value: f64,
    pub operation: i32,
    pub slot: i32,
    pub display: ModifierDisplay,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CustomModelData {
    pub floats: Vec<f32>,
    pub flags: Vec<bool>,
    pub strings: Vec<String>,
    pub colors: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooltipDisplay {
    pub hide_tooltip: bool,
    pub hidden_components: Vec<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Food {
    pub nutrition: i32,
    pub saturation: f32,
    pub can_always_eat: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Consumable {
    pub consume_seconds: f32,
    pub animation: i32,
    pub sound: SoundHolder,
    pub makes_particles: bool,
    pub effects: Vec<ConsumeEffect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UseCooldown {
    pub seconds: f32,
    pub cooldown_group: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolRule {
    pub blocks: HolderSet,
    pub speed: Option<f32>,
    pub correct_drop_for_blocks: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub rules: Vec<ToolRule>,
    pub default_mining_speed: f32,
    pub damage_per_block: i32,
    pub can_destroy_blocks_in_creative: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weapon {
    pub item_damage_per_attack: i32,
    pub disable_blocking_for_seconds: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttackRange {
    pub min_range: f32,
    pub max_range: f32,
    pub min_creative_range: f32,
    pub max_creative_range: f32,
    pub hitbox_margin: f32,
    pub mob_factor: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Equippable {
    pub slot: i32,
    pub sound: SoundHolder,
    pub model: Option<String>,
    pub camera_overlay: Option<String>,
    pub allowed_entities: Option<HolderSet>,
    pub dispensable: bool,
    pub swappable: bool,
    pub damageable: bool,
    pub equip_on_interact: bool,
    pub shearable: bool,
    pub shearing_sound: SoundHolder,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DamageReduction {
    pub horizontal_blocking_angle: f32,
    pub kind: Option<HolderSet>,
    pub base: f32,
    pub factor: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemDamageFunction {
    pub threshold: f32,
    pub base: f32,
    pub factor: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BlocksAttacks {
    pub block_delay_seconds: f32,
    pub disable_cooldown_scale: f32,
    pub damage_reductions: Vec<DamageReduction>,
    pub item_damage: ItemDamageFunction,
    pub bypassed_by: Option<String>,
    pub block_sound: Option<SoundHolder>,
    pub disable_sound: Option<SoundHolder>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PiercingWeapon {
    pub deals_knockback: bool,
    pub dismounts: bool,
    pub sound: Option<SoundHolder>,
    pub hit_sound: Option<SoundHolder>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KineticWeapon {
    pub contact_cooldown_ticks: i32,
    pub delay_ticks: i32,
    pub dismount_conditions: Option<KineticCondition>,
    pub knockback_conditions: Option<KineticCondition>,
    pub damage_conditions: Option<KineticCondition>,
    pub forward_movement: f32,
    pub damage_multiplier: f32,
    pub sound: Option<SoundHolder>,
    pub hit_sound: Option<SoundHolder>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SwingAnimation {
    pub kind: i32,
    pub duration: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PotionContents {
    pub potion_id: Option<i32>,
    pub custom_color: Option<i32>,
    pub custom_effects: Vec<PotionEffect>,
    pub custom_name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuspiciousStewEffect {
    pub effect_id: i32,
    pub duration: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterableString {
    pub raw: String,
    pub filtered: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FilterableNbt {
    pub raw: Nbt,
    pub filtered: Option<Nbt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WrittenBookContent {
    pub title: FilterableString,
    pub author: String,
    pub generation: i32,
    pub pages: Vec<FilterableNbt>,
    pub resolved: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArmorTrim {
    pub material: RegistryHolder<TrimMaterialData>,
    pub pattern: RegistryHolder<TrimPatternData>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypedEntityData {
    pub kind: i32,
    pub data: Nbt,
}

impl TypedEntityData {
    fn read(r: &mut &[u8]) -> Result<Self> {
        Ok(Self {
            kind: read_var_int(r)?,
            data: read_network_nbt(r)?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        write_var_int(out, self.kind);
        write_network_nbt(out, &self.data)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LodestoneTracker {
    pub target: Option<GlobalPos>,
    pub tracked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fireworks {
    pub flight_duration: i32,
    pub explosions: Vec<FireworkExplosion>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BeehiveOccupant {
    pub entity_data: TypedEntityData,
    pub ticks_in_hive: i32,
    pub min_ticks_in_hive: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DataComponent {
    CustomData(Nbt),
    MaxStackSize(i32),
    MaxDamage(i32),
    Damage(i32),
    Unbreakable,
    UseEffects(UseEffects),
    CustomName(Nbt),
    MinimumAttackCharge(f32),
    DamageType(EitherHolder<i32>),
    ItemName(Nbt),
    ItemModel(String),
    Lore(Vec<Nbt>),
    Rarity(i32),
    Enchantments(Vec<(i32, i32)>),
    CanPlaceOn(Vec<BlockPredicate>),
    CanBreak(Vec<BlockPredicate>),
    AttributeModifiers(Vec<AttributeModifierEntry>),
    CustomModelData(Box<CustomModelData>),
    TooltipDisplay(TooltipDisplay),
    RepairCost(i32),
    CreativeSlotLock,
    EnchantmentGlintOverride(bool),
    IntangibleProjectile(Nbt),
    Food(Food),
    Consumable(Box<Consumable>),
    UseRemainder(Box<Slot>),
    UseCooldown(UseCooldown),
    DamageResistant(String),
    Tool(Box<Tool>),
    Weapon(Weapon),
    AttackRange(Box<AttackRange>),
    Enchantable(i32),
    Equippable(Box<Equippable>),
    Repairable(HolderSet),
    Glider,
    TooltipStyle(String),
    DeathProtection(Vec<ConsumeEffect>),
    BlocksAttacks(Box<BlocksAttacks>),
    PiercingWeapon(Box<PiercingWeapon>),
    KineticWeapon(Box<KineticWeapon>),
    SwingAnimation(SwingAnimation),
    StoredEnchantments(Vec<(i32, i32)>),
    DyedColor(i32),
    MapColor(i32),
    MapId(i32),
    MapDecorations(Nbt),
    MapPostProcessing(i32),
    ChargedProjectiles(Vec<Slot>),
    BundleContents(Vec<Slot>),
    PotionContents(Box<PotionContents>),
    PotionDurationScale(f32),
    SuspiciousStewEffects(Vec<SuspiciousStewEffect>),
    WritableBookContent(Vec<FilterableString>),
    WrittenBookContent(Box<WrittenBookContent>),
    Trim(Box<ArmorTrim>),
    DebugStickState(Nbt),
    EntityData(Box<TypedEntityData>),
    BucketEntityData(Nbt),
    BlockEntityData(Box<TypedEntityData>),
    Instrument(Box<EitherHolder<RegistryHolder<InstrumentData>>>),
    ProvidesTrimMaterial(Box<EitherHolder<RegistryHolder<TrimMaterialData>>>),
    OminousBottleAmplifier(i32),
    JukeboxPlayable(Box<EitherHolder<RegistryHolder<JukeboxSongData>>>),
    ProvidesBannerPatterns(String),
    Recipes(Nbt),
    LodestoneTracker(Box<LodestoneTracker>),
    FireworkExplosion(Box<FireworkExplosion>),
    Fireworks(Box<Fireworks>),
    Profile(Box<ResolvableProfile>),
    NoteBlockSound(String),
    BannerPatterns(Vec<BannerPatternLayer>),
    BaseColor(i32),
    PotDecorations(Vec<i32>),
    Container(Vec<Slot>),
    BlockState(Vec<(String, String)>),
    Bees(Vec<BeehiveOccupant>),
    Lock(Nbt),
    ContainerLoot(Nbt),
    BreakSound(Box<SoundHolder>),
    VillagerVariant(i32),
    WolfVariant(i32),
    WolfSoundVariant(i32),
    WolfCollar(i32),
    FoxVariant(i32),
    SalmonSize(i32),
    ParrotVariant(i32),
    TropicalFishPattern(i32),
    TropicalFishBaseColor(i32),
    TropicalFishPatternColor(i32),
    MooshroomVariant(i32),
    RabbitVariant(i32),
    PigVariant(i32),
    CowVariant(i32),
    ChickenVariant(EitherHolder<i32>),
    ZombieNautilusVariant(EitherHolder<i32>),
    FrogVariant(i32),
    HorseVariant(i32),
    PaintingVariant(Box<RegistryHolder<PaintingVariantData>>),
    LlamaVariant(i32),
    AxolotlVariant(i32),
    CatVariant(i32),
    CatCollar(i32),
    SheepColor(i32),
    ShulkerColor(i32),
}

impl DataComponent {
    pub const fn id(&self) -> i32 {
        match self {
            Self::CustomData(_) => 0,
            Self::MaxStackSize(_) => 1,
            Self::MaxDamage(_) => 2,
            Self::Damage(_) => 3,
            Self::Unbreakable => 4,
            Self::UseEffects(_) => 5,
            Self::CustomName(_) => 6,
            Self::MinimumAttackCharge(_) => 7,
            Self::DamageType(_) => 8,
            Self::ItemName(_) => 9,
            Self::ItemModel(_) => 10,
            Self::Lore(_) => 11,
            Self::Rarity(_) => 12,
            Self::Enchantments(_) => 13,
            Self::CanPlaceOn(_) => 14,
            Self::CanBreak(_) => 15,
            Self::AttributeModifiers(_) => 16,
            Self::CustomModelData(_) => 17,
            Self::TooltipDisplay(_) => 18,
            Self::RepairCost(_) => 19,
            Self::CreativeSlotLock => 20,
            Self::EnchantmentGlintOverride(_) => 21,
            Self::IntangibleProjectile(_) => 22,
            Self::Food(_) => 23,
            Self::Consumable(_) => 24,
            Self::UseRemainder(_) => 25,
            Self::UseCooldown(_) => 26,
            Self::DamageResistant(_) => 27,
            Self::Tool(_) => 28,
            Self::Weapon(_) => 29,
            Self::AttackRange(_) => 30,
            Self::Enchantable(_) => 31,
            Self::Equippable(_) => 32,
            Self::Repairable(_) => 33,
            Self::Glider => 34,
            Self::TooltipStyle(_) => 35,
            Self::DeathProtection(_) => 36,
            Self::BlocksAttacks(_) => 37,
            Self::PiercingWeapon(_) => 38,
            Self::KineticWeapon(_) => 39,
            Self::SwingAnimation(_) => 40,
            Self::StoredEnchantments(_) => 41,
            Self::DyedColor(_) => 42,
            Self::MapColor(_) => 43,
            Self::MapId(_) => 44,
            Self::MapDecorations(_) => 45,
            Self::MapPostProcessing(_) => 46,
            Self::ChargedProjectiles(_) => 47,
            Self::BundleContents(_) => 48,
            Self::PotionContents(_) => 49,
            Self::PotionDurationScale(_) => 50,
            Self::SuspiciousStewEffects(_) => 51,
            Self::WritableBookContent(_) => 52,
            Self::WrittenBookContent(_) => 53,
            Self::Trim(_) => 54,
            Self::DebugStickState(_) => 55,
            Self::EntityData(_) => 56,
            Self::BucketEntityData(_) => 57,
            Self::BlockEntityData(_) => 58,
            Self::Instrument(_) => 59,
            Self::ProvidesTrimMaterial(_) => 60,
            Self::OminousBottleAmplifier(_) => 61,
            Self::JukeboxPlayable(_) => 62,
            Self::ProvidesBannerPatterns(_) => 63,
            Self::Recipes(_) => 64,
            Self::LodestoneTracker(_) => 65,
            Self::FireworkExplosion(_) => 66,
            Self::Fireworks(_) => 67,
            Self::Profile(_) => 68,
            Self::NoteBlockSound(_) => 69,
            Self::BannerPatterns(_) => 70,
            Self::BaseColor(_) => 71,
            Self::PotDecorations(_) => 72,
            Self::Container(_) => 73,
            Self::BlockState(_) => 74,
            Self::Bees(_) => 75,
            Self::Lock(_) => 76,
            Self::ContainerLoot(_) => 77,
            Self::BreakSound(_) => 78,
            Self::VillagerVariant(_) => 79,
            Self::WolfVariant(_) => 80,
            Self::WolfSoundVariant(_) => 81,
            Self::WolfCollar(_) => 82,
            Self::FoxVariant(_) => 83,
            Self::SalmonSize(_) => 84,
            Self::ParrotVariant(_) => 85,
            Self::TropicalFishPattern(_) => 86,
            Self::TropicalFishBaseColor(_) => 87,
            Self::TropicalFishPatternColor(_) => 88,
            Self::MooshroomVariant(_) => 89,
            Self::RabbitVariant(_) => 90,
            Self::PigVariant(_) => 91,
            Self::CowVariant(_) => 92,
            Self::ChickenVariant(_) => 93,
            Self::ZombieNautilusVariant(_) => 94,
            Self::FrogVariant(_) => 95,
            Self::HorseVariant(_) => 96,
            Self::PaintingVariant(_) => 97,
            Self::LlamaVariant(_) => 98,
            Self::AxolotlVariant(_) => 99,
            Self::CatVariant(_) => 100,
            Self::CatCollar(_) => 101,
            Self::SheepColor(_) => 102,
            Self::ShulkerColor(_) => 103,
        }
    }

    fn read_depth(r: &mut &[u8], depth: usize) -> Result<Self> {
        let id = read_var_int(r)?;
        match id {
            0 => Ok(Self::CustomData(read_network_nbt(r)?)),
            1 => Ok(Self::MaxStackSize(read_var_int(r)?)),
            2 => Ok(Self::MaxDamage(read_var_int(r)?)),
            3 => Ok(Self::Damage(read_var_int(r)?)),
            4 => Ok(Self::Unbreakable),
            5 => Ok(Self::UseEffects(UseEffects {
                can_sprint: read_bool(r)?,
                interact_vibrations: read_bool(r)?,
                speed_multiplier: read_f32(r)?,
            })),
            6 => Ok(Self::CustomName(read_network_nbt(r)?)),
            7 => Ok(Self::MinimumAttackCharge(read_f32(r)?)),
            8 => Ok(Self::DamageType(EitherHolder::read_with(r, |s| {
                read_var_int(s)
            })?)),
            9 => Ok(Self::ItemName(read_network_nbt(r)?)),
            10 => Ok(Self::ItemModel(read_string(r, MAX_STRING_CHARS)?)),
            11 => Ok(Self::Lore(read_list(r, read_network_nbt)?)),
            12 => Ok(Self::Rarity(read_var_int(r)?)),
            13 => Ok(Self::Enchantments(read_enchantments(r)?)),
            14 => Ok(Self::CanPlaceOn(read_list(r, |s| {
                BlockPredicate::read_depth(s, depth)
            })?)),
            15 => Ok(Self::CanBreak(read_list(r, |s| {
                BlockPredicate::read_depth(s, depth)
            })?)),
            16 => Ok(Self::AttributeModifiers(read_list(
                r,
                read_attribute_modifier,
            )?)),
            17 => Ok(Self::CustomModelData(Box::new(CustomModelData {
                floats: read_list(r, |s| read_f32(s))?,
                flags: read_list(r, |s| read_bool(s))?,
                strings: read_list(r, |s| read_string(s, MAX_STRING_CHARS))?,
                colors: read_list(r, |s| read_i32(s))?,
            }))),
            18 => Ok(Self::TooltipDisplay(TooltipDisplay {
                hide_tooltip: read_bool(r)?,
                hidden_components: read_vec(r, MAX_COMPONENTS, |s| read_var_int(s))?,
            })),
            19 => Ok(Self::RepairCost(read_var_int(r)?)),
            20 => Ok(Self::CreativeSlotLock),
            21 => Ok(Self::EnchantmentGlintOverride(read_bool(r)?)),
            22 => Ok(Self::IntangibleProjectile(read_network_nbt(r)?)),
            23 => Ok(Self::Food(Food {
                nutrition: read_var_int(r)?,
                saturation: read_f32(r)?,
                can_always_eat: read_bool(r)?,
            })),
            24 => Ok(Self::Consumable(Box::new(Consumable {
                consume_seconds: read_f32(r)?,
                animation: read_var_int(r)?,
                sound: SoundHolder::read(r)?,
                makes_particles: read_bool(r)?,
                effects: read_list(r, ConsumeEffect::read)?,
            }))),
            25 => Ok(Self::UseRemainder(Box::new(Slot::read_depth(r, depth)?))),
            26 => Ok(Self::UseCooldown(UseCooldown {
                seconds: read_f32(r)?,
                cooldown_group: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
            })),
            27 => Ok(Self::DamageResistant(read_string(r, MAX_STRING_CHARS)?)),
            28 => Ok(Self::Tool(Box::new(read_tool(r)?))),
            29 => Ok(Self::Weapon(Weapon {
                item_damage_per_attack: read_var_int(r)?,
                disable_blocking_for_seconds: read_f32(r)?,
            })),
            30 => Ok(Self::AttackRange(Box::new(AttackRange {
                min_range: read_f32(r)?,
                max_range: read_f32(r)?,
                min_creative_range: read_f32(r)?,
                max_creative_range: read_f32(r)?,
                hitbox_margin: read_f32(r)?,
                mob_factor: read_f32(r)?,
            }))),
            31 => Ok(Self::Enchantable(read_var_int(r)?)),
            32 => Ok(Self::Equippable(Box::new(read_equippable(r)?))),
            33 => Ok(Self::Repairable(HolderSet::read(r)?)),
            34 => Ok(Self::Glider),
            35 => Ok(Self::TooltipStyle(read_string(r, MAX_STRING_CHARS)?)),
            36 => Ok(Self::DeathProtection(read_list(r, ConsumeEffect::read)?)),
            37 => Ok(Self::BlocksAttacks(Box::new(read_blocks_attacks(r)?))),
            38 => Ok(Self::PiercingWeapon(Box::new(PiercingWeapon {
                deals_knockback: read_bool(r)?,
                dismounts: read_bool(r)?,
                sound: read_opt(r, SoundHolder::read)?,
                hit_sound: read_opt(r, SoundHolder::read)?,
            }))),
            39 => Ok(Self::KineticWeapon(Box::new(KineticWeapon {
                contact_cooldown_ticks: read_var_int(r)?,
                delay_ticks: read_var_int(r)?,
                dismount_conditions: read_opt(r, KineticCondition::read)?,
                knockback_conditions: read_opt(r, KineticCondition::read)?,
                damage_conditions: read_opt(r, KineticCondition::read)?,
                forward_movement: read_f32(r)?,
                damage_multiplier: read_f32(r)?,
                sound: read_opt(r, SoundHolder::read)?,
                hit_sound: read_opt(r, SoundHolder::read)?,
            }))),
            40 => Ok(Self::SwingAnimation(SwingAnimation {
                kind: read_var_int(r)?,
                duration: read_var_int(r)?,
            })),
            41 => Ok(Self::StoredEnchantments(read_enchantments(r)?)),
            42 => Ok(Self::DyedColor(read_i32(r)?)),
            43 => Ok(Self::MapColor(read_i32(r)?)),
            44 => Ok(Self::MapId(read_var_int(r)?)),
            45 => Ok(Self::MapDecorations(read_network_nbt(r)?)),
            46 => Ok(Self::MapPostProcessing(read_var_int(r)?)),
            47 => Ok(Self::ChargedProjectiles(read_list(r, |s| {
                Slot::read_depth(s, depth)
            })?)),
            48 => Ok(Self::BundleContents(read_list(r, |s| {
                Slot::read_depth(s, depth)
            })?)),
            49 => Ok(Self::PotionContents(Box::new(PotionContents {
                potion_id: read_opt(r, |s| read_var_int(s))?,
                custom_color: read_opt(r, |s| read_i32(s))?,
                custom_effects: read_list(r, PotionEffect::read)?,
                custom_name: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
            }))),
            50 => Ok(Self::PotionDurationScale(read_f32(r)?)),
            51 => Ok(Self::SuspiciousStewEffects(read_list(r, |s| {
                Ok(SuspiciousStewEffect {
                    effect_id: read_var_int(s)?,
                    duration: read_var_int(s)?,
                })
            })?)),
            52 => Ok(Self::WritableBookContent(read_list(r, |s| {
                Ok(FilterableString {
                    raw: read_string(s, MAX_STRING_CHARS)?,
                    filtered: read_opt(s, |s| read_string(s, MAX_STRING_CHARS))?,
                })
            })?)),
            53 => Ok(Self::WrittenBookContent(Box::new(WrittenBookContent {
                title: FilterableString {
                    raw: read_string(r, MAX_STRING_CHARS)?,
                    filtered: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
                },
                author: read_string(r, MAX_STRING_CHARS)?,
                generation: read_var_int(r)?,
                pages: read_list(r, |s| {
                    Ok(FilterableNbt {
                        raw: read_network_nbt(s)?,
                        filtered: read_optional_network_nbt(s)?,
                    })
                })?,
                resolved: read_bool(r)?,
            }))),
            54 => Ok(Self::Trim(Box::new(ArmorTrim {
                material: RegistryHolder::read_with(r, TrimMaterialData::read)?,
                pattern: RegistryHolder::read_with(r, TrimPatternData::read)?,
            }))),
            55 => Ok(Self::DebugStickState(read_network_nbt(r)?)),
            56 => Ok(Self::EntityData(Box::new(TypedEntityData::read(r)?))),
            57 => Ok(Self::BucketEntityData(read_network_nbt(r)?)),
            58 => Ok(Self::BlockEntityData(Box::new(TypedEntityData::read(r)?))),
            59 => Ok(Self::Instrument(Box::new(EitherHolder::read_with(
                r,
                |s| RegistryHolder::read_with(s, InstrumentData::read),
            )?))),
            60 => Ok(Self::ProvidesTrimMaterial(Box::new(
                EitherHolder::read_with(r, |s| {
                    RegistryHolder::read_with(s, TrimMaterialData::read)
                })?,
            ))),
            61 => Ok(Self::OminousBottleAmplifier(read_var_int(r)?)),
            62 => Ok(Self::JukeboxPlayable(Box::new(EitherHolder::read_with(
                r,
                |s| RegistryHolder::read_with(s, JukeboxSongData::read),
            )?))),
            63 => Ok(Self::ProvidesBannerPatterns(read_string(
                r,
                MAX_STRING_CHARS,
            )?)),
            64 => Ok(Self::Recipes(read_network_nbt(r)?)),
            65 => Ok(Self::LodestoneTracker(Box::new(LodestoneTracker {
                target: read_opt(r, GlobalPos::read)?,
                tracked: read_bool(r)?,
            }))),
            66 => Ok(Self::FireworkExplosion(Box::new(FireworkExplosion::read(
                r,
            )?))),
            67 => Ok(Self::Fireworks(Box::new(Fireworks {
                flight_duration: read_var_int(r)?,
                explosions: read_list(r, FireworkExplosion::read)?,
            }))),
            68 => Ok(Self::Profile(Box::new(ResolvableProfile::read(r)?))),
            69 => Ok(Self::NoteBlockSound(read_string(r, MAX_STRING_CHARS)?)),
            70 => Ok(Self::BannerPatterns(read_list(r, |s| {
                Ok(BannerPatternLayer {
                    pattern: RegistryHolder::read_with(s, |s| {
                        Ok(BannerPatternData {
                            asset_id: read_string(s, MAX_STRING_CHARS)?,
                            translation_key: read_string(s, MAX_STRING_CHARS)?,
                        })
                    })?,
                    color: read_var_int(s)?,
                })
            })?)),
            71 => Ok(Self::BaseColor(read_var_int(r)?)),
            72 => Ok(Self::PotDecorations(read_list(r, |s| read_var_int(s))?)),
            73 => Ok(Self::Container(read_vec(r, MAX_CONTAINER_SLOTS, |s| {
                Slot::read_depth(s, depth)
            })?)),
            74 => Ok(Self::BlockState(read_list(r, |s| {
                Ok((
                    read_string(s, MAX_STRING_CHARS)?,
                    read_string(s, MAX_STRING_CHARS)?,
                ))
            })?)),
            75 => Ok(Self::Bees(read_list(r, |s| {
                Ok(BeehiveOccupant {
                    entity_data: TypedEntityData::read(s)?,
                    ticks_in_hive: read_var_int(s)?,
                    min_ticks_in_hive: read_var_int(s)?,
                })
            })?)),
            76 => Ok(Self::Lock(read_network_nbt(r)?)),
            77 => Ok(Self::ContainerLoot(read_network_nbt(r)?)),
            78 => Ok(Self::BreakSound(Box::new(SoundHolder::read(r)?))),
            79 => Ok(Self::VillagerVariant(read_var_int(r)?)),
            80 => Ok(Self::WolfVariant(read_var_int(r)?)),
            81 => Ok(Self::WolfSoundVariant(read_var_int(r)?)),
            82 => Ok(Self::WolfCollar(read_var_int(r)?)),
            83 => Ok(Self::FoxVariant(read_var_int(r)?)),
            84 => Ok(Self::SalmonSize(read_var_int(r)?)),
            85 => Ok(Self::ParrotVariant(read_var_int(r)?)),
            86 => Ok(Self::TropicalFishPattern(read_var_int(r)?)),
            87 => Ok(Self::TropicalFishBaseColor(read_var_int(r)?)),
            88 => Ok(Self::TropicalFishPatternColor(read_var_int(r)?)),
            89 => Ok(Self::MooshroomVariant(read_var_int(r)?)),
            90 => Ok(Self::RabbitVariant(read_var_int(r)?)),
            91 => Ok(Self::PigVariant(read_var_int(r)?)),
            92 => Ok(Self::CowVariant(read_var_int(r)?)),
            93 => Ok(Self::ChickenVariant(EitherHolder::read_with(r, |s| {
                read_var_int(s)
            })?)),
            94 => Ok(Self::ZombieNautilusVariant(EitherHolder::read_with(
                r,
                |s| read_var_int(s),
            )?)),
            95 => Ok(Self::FrogVariant(read_var_int(r)?)),
            96 => Ok(Self::HorseVariant(read_var_int(r)?)),
            97 => Ok(Self::PaintingVariant(Box::new(RegistryHolder::read_with(
                r,
                PaintingVariantData::read,
            )?))),
            98 => Ok(Self::LlamaVariant(read_var_int(r)?)),
            99 => Ok(Self::AxolotlVariant(read_var_int(r)?)),
            100 => Ok(Self::CatVariant(read_var_int(r)?)),
            101 => Ok(Self::CatCollar(read_var_int(r)?)),
            102 => Ok(Self::SheepColor(read_var_int(r)?)),
            103 => Ok(Self::ShulkerColor(read_var_int(r)?)),
            value => Err(Error::InvalidAction {
                what: "slot component",
                value,
            }),
        }
    }

    fn write_depth(&self, out: &mut Vec<u8>, depth: usize) -> Result<()> {
        write_var_int(out, self.id());
        match self {
            Self::CustomData(nbt)
            | Self::CustomName(nbt)
            | Self::ItemName(nbt)
            | Self::IntangibleProjectile(nbt)
            | Self::MapDecorations(nbt)
            | Self::DebugStickState(nbt)
            | Self::BucketEntityData(nbt)
            | Self::Recipes(nbt)
            | Self::Lock(nbt)
            | Self::ContainerLoot(nbt) => write_network_nbt(out, nbt),
            Self::MaxStackSize(v)
            | Self::MaxDamage(v)
            | Self::Damage(v)
            | Self::Rarity(v)
            | Self::RepairCost(v)
            | Self::Enchantable(v)
            | Self::MapId(v)
            | Self::MapPostProcessing(v)
            | Self::OminousBottleAmplifier(v)
            | Self::BaseColor(v)
            | Self::VillagerVariant(v)
            | Self::WolfVariant(v)
            | Self::WolfSoundVariant(v)
            | Self::WolfCollar(v)
            | Self::FoxVariant(v)
            | Self::SalmonSize(v)
            | Self::ParrotVariant(v)
            | Self::TropicalFishPattern(v)
            | Self::TropicalFishBaseColor(v)
            | Self::TropicalFishPatternColor(v)
            | Self::MooshroomVariant(v)
            | Self::RabbitVariant(v)
            | Self::PigVariant(v)
            | Self::CowVariant(v)
            | Self::FrogVariant(v)
            | Self::HorseVariant(v)
            | Self::LlamaVariant(v)
            | Self::AxolotlVariant(v)
            | Self::CatVariant(v)
            | Self::CatCollar(v)
            | Self::SheepColor(v)
            | Self::ShulkerColor(v) => {
                write_var_int(out, *v);
                Ok(())
            }
            Self::Unbreakable | Self::CreativeSlotLock | Self::Glider => Ok(()),
            Self::UseEffects(v) => {
                write_bool(out, v.can_sprint);
                write_bool(out, v.interact_vibrations);
                write_f32(out, v.speed_multiplier);
                Ok(())
            }
            Self::MinimumAttackCharge(v) | Self::PotionDurationScale(v) => {
                write_f32(out, *v);
                Ok(())
            }
            Self::DamageType(h) | Self::ChickenVariant(h) | Self::ZombieNautilusVariant(h) => h
                .write_with(out, |&v, o| {
                    write_var_int(o, v);
                    Ok(())
                }),
            Self::ItemModel(s)
            | Self::DamageResistant(s)
            | Self::TooltipStyle(s)
            | Self::ProvidesBannerPatterns(s)
            | Self::NoteBlockSound(s) => write_string(out, s, MAX_STRING_CHARS),
            Self::Lore(lines) => write_list(out, lines, |n, o| write_network_nbt(o, n)),
            Self::Enchantments(list) | Self::StoredEnchantments(list) => {
                write_enchantments(out, list)
            }
            Self::CanPlaceOn(preds) | Self::CanBreak(preds) => {
                write_list(out, preds, |p, o| p.write_depth(o, depth))
            }
            Self::AttributeModifiers(mods) => write_list(out, mods, write_attribute_modifier),
            Self::CustomModelData(m) => {
                write_list(out, &m.floats, |&v, o| {
                    write_f32(o, v);
                    Ok(())
                })?;
                write_list(out, &m.flags, |&v, o| {
                    write_bool(o, v);
                    Ok(())
                })?;
                write_list(out, &m.strings, |v, o| write_string(o, v, MAX_STRING_CHARS))?;
                write_list(out, &m.colors, |&v, o| {
                    write_i32(o, v);
                    Ok(())
                })
            }
            Self::TooltipDisplay(t) => {
                write_bool(out, t.hide_tooltip);
                write_vec(out, &t.hidden_components, MAX_COMPONENTS, |&v, o| {
                    write_var_int(o, v);
                    Ok(())
                })
            }
            Self::EnchantmentGlintOverride(b) => {
                write_bool(out, *b);
                Ok(())
            }
            Self::Food(f) => {
                write_var_int(out, f.nutrition);
                write_f32(out, f.saturation);
                write_bool(out, f.can_always_eat);
                Ok(())
            }
            Self::Consumable(c) => {
                write_f32(out, c.consume_seconds);
                write_var_int(out, c.animation);
                c.sound.write(out)?;
                write_bool(out, c.makes_particles);
                write_list(out, &c.effects, ConsumeEffect::write)
            }
            Self::UseRemainder(slot) => slot.write_depth(out, depth),
            Self::UseCooldown(c) => {
                write_f32(out, c.seconds);
                write_opt(out, c.cooldown_group.as_ref(), |s, o| {
                    write_string(o, s, MAX_STRING_CHARS)
                })
            }
            Self::Tool(t) => write_tool(t, out),
            Self::Weapon(w) => {
                write_var_int(out, w.item_damage_per_attack);
                write_f32(out, w.disable_blocking_for_seconds);
                Ok(())
            }
            Self::AttackRange(a) => {
                write_f32(out, a.min_range);
                write_f32(out, a.max_range);
                write_f32(out, a.min_creative_range);
                write_f32(out, a.max_creative_range);
                write_f32(out, a.hitbox_margin);
                write_f32(out, a.mob_factor);
                Ok(())
            }
            Self::Equippable(e) => write_equippable(e, out),
            Self::Repairable(set) => set.write(out),
            Self::DeathProtection(effects) => write_list(out, effects, ConsumeEffect::write),
            Self::BlocksAttacks(b) => write_blocks_attacks(b, out),
            Self::PiercingWeapon(w) => {
                write_bool(out, w.deals_knockback);
                write_bool(out, w.dismounts);
                write_opt(out, w.sound.as_ref(), SoundHolder::write)?;
                write_opt(out, w.hit_sound.as_ref(), SoundHolder::write)
            }
            Self::KineticWeapon(k) => {
                write_var_int(out, k.contact_cooldown_ticks);
                write_var_int(out, k.delay_ticks);
                write_opt(out, k.dismount_conditions.as_ref(), KineticCondition::write)?;
                write_opt(
                    out,
                    k.knockback_conditions.as_ref(),
                    KineticCondition::write,
                )?;
                write_opt(out, k.damage_conditions.as_ref(), KineticCondition::write)?;
                write_f32(out, k.forward_movement);
                write_f32(out, k.damage_multiplier);
                write_opt(out, k.sound.as_ref(), SoundHolder::write)?;
                write_opt(out, k.hit_sound.as_ref(), SoundHolder::write)
            }
            Self::SwingAnimation(s) => {
                write_var_int(out, s.kind);
                write_var_int(out, s.duration);
                Ok(())
            }
            Self::DyedColor(v) | Self::MapColor(v) => {
                write_i32(out, *v);
                Ok(())
            }
            Self::ChargedProjectiles(slots)
            | Self::BundleContents(slots)
            | Self::Container(slots) => {
                let max = if matches!(self, Self::Container(_)) {
                    MAX_CONTAINER_SLOTS
                } else {
                    i32::MAX as usize
                };
                write_vec(out, slots, max, |s, o| s.write_depth(o, depth))
            }
            Self::PotionContents(p) => {
                write_opt(out, p.potion_id.as_ref(), |&v, o| {
                    write_var_int(o, v);
                    Ok(())
                })?;
                write_opt(out, p.custom_color.as_ref(), |&v, o| {
                    write_i32(o, v);
                    Ok(())
                })?;
                write_list(out, &p.custom_effects, PotionEffect::write)?;
                write_opt(out, p.custom_name.as_ref(), |v, o| {
                    write_string(o, v, MAX_STRING_CHARS)
                })
            }
            Self::SuspiciousStewEffects(list) => write_list(out, list, |e, o| {
                write_var_int(o, e.effect_id);
                write_var_int(o, e.duration);
                Ok(())
            }),
            Self::WritableBookContent(pages) => write_list(out, pages, |p, o| {
                write_string(o, &p.raw, MAX_STRING_CHARS)?;
                write_opt(o, p.filtered.as_ref(), |f, o| {
                    write_string(o, f, MAX_STRING_CHARS)
                })
            }),
            Self::WrittenBookContent(book) => {
                write_string(out, &book.title.raw, MAX_STRING_CHARS)?;
                write_opt(out, book.title.filtered.as_ref(), |f, o| {
                    write_string(o, f, MAX_STRING_CHARS)
                })?;
                write_string(out, &book.author, MAX_STRING_CHARS)?;
                write_var_int(out, book.generation);
                write_list(out, &book.pages, |p, o| {
                    write_network_nbt(o, &p.raw)?;
                    write_optional_network_nbt(o, p.filtered.as_ref())
                })?;
                write_bool(out, book.resolved);
                Ok(())
            }
            Self::Trim(t) => {
                t.material.write_with(out, TrimMaterialData::write)?;
                t.pattern.write_with(out, TrimPatternData::write)
            }
            Self::EntityData(e) | Self::BlockEntityData(e) => e.write(out),
            Self::Instrument(h) => {
                h.write_with(out, |inner, o| inner.write_with(o, InstrumentData::write))
            }
            Self::ProvidesTrimMaterial(h) => {
                h.write_with(out, |inner, o| inner.write_with(o, TrimMaterialData::write))
            }
            Self::JukeboxPlayable(h) => {
                h.write_with(out, |inner, o| inner.write_with(o, JukeboxSongData::write))
            }
            Self::LodestoneTracker(t) => {
                write_opt(out, t.target.as_ref(), GlobalPos::write)?;
                write_bool(out, t.tracked);
                Ok(())
            }
            Self::FireworkExplosion(e) => e.write(out),
            Self::Fireworks(f) => {
                write_var_int(out, f.flight_duration);
                write_list(out, &f.explosions, FireworkExplosion::write)
            }
            Self::Profile(p) => p.write(out),
            Self::BannerPatterns(layers) => write_list(out, layers, |l, o| {
                l.pattern.write_with(o, |d, o| {
                    write_string(o, &d.asset_id, MAX_STRING_CHARS)?;
                    write_string(o, &d.translation_key, MAX_STRING_CHARS)
                })?;
                write_var_int(o, l.color);
                Ok(())
            }),
            Self::PotDecorations(ids) => write_list(out, ids, |&v, o| {
                write_var_int(o, v);
                Ok(())
            }),
            Self::BlockState(props) => write_list(out, props, |(k, v), o| {
                write_string(o, k, MAX_STRING_CHARS)?;
                write_string(o, v, MAX_STRING_CHARS)
            }),
            Self::Bees(bees) => write_list(out, bees, |b, o| {
                b.entity_data.write(o)?;
                write_var_int(o, b.ticks_in_hive);
                write_var_int(o, b.min_ticks_in_hive);
                Ok(())
            }),
            Self::BreakSound(s) => s.write(out),
            Self::PaintingVariant(v) => v.write_with(out, PaintingVariantData::write),
        }
    }
}

fn read_enchantments(r: &mut &[u8]) -> Result<Vec<(i32, i32)>> {
    read_list(r, |s| Ok((read_var_int(s)?, read_var_int(s)?)))
}

fn write_enchantments(out: &mut Vec<u8>, items: &[(i32, i32)]) -> Result<()> {
    write_list(out, items, |&(id, level), o| {
        write_var_int(o, id);
        write_var_int(o, level);
        Ok(())
    })
}

fn read_attribute_modifier(r: &mut &[u8]) -> Result<AttributeModifierEntry> {
    let attribute_id = read_var_int(r)?;
    let id = read_string(r, MAX_STRING_CHARS)?;
    let value = read_f64(r)?;
    let operation = read_var_int(r)?;
    let slot = read_var_int(r)?;
    let display = match read_var_int(r)? {
        0 => ModifierDisplay::Default,
        1 => ModifierDisplay::Hidden,
        2 => ModifierDisplay::Override(read_network_nbt(r)?),
        value => {
            return Err(Error::InvalidAction {
                what: "attribute modifier display",
                value,
            });
        }
    };
    Ok(AttributeModifierEntry {
        attribute_id,
        id,
        value,
        operation,
        slot,
        display,
    })
}

fn write_attribute_modifier(m: &AttributeModifierEntry, out: &mut Vec<u8>) -> Result<()> {
    write_var_int(out, m.attribute_id);
    write_string(out, &m.id, MAX_STRING_CHARS)?;
    write_f64(out, m.value);
    write_var_int(out, m.operation);
    write_var_int(out, m.slot);
    match &m.display {
        ModifierDisplay::Default => {
            write_var_int(out, 0);
            Ok(())
        }
        ModifierDisplay::Hidden => {
            write_var_int(out, 1);
            Ok(())
        }
        ModifierDisplay::Override(text) => {
            write_var_int(out, 2);
            write_network_nbt(out, text)
        }
    }
}

fn read_tool(r: &mut &[u8]) -> Result<Tool> {
    let rules = read_list(r, |s| {
        Ok(ToolRule {
            blocks: HolderSet::read(s)?,
            speed: read_opt(s, |s| read_f32(s))?,
            correct_drop_for_blocks: read_opt(s, |s| read_bool(s))?,
        })
    })?;
    Ok(Tool {
        rules,
        default_mining_speed: read_f32(r)?,
        damage_per_block: read_var_int(r)?,
        can_destroy_blocks_in_creative: read_bool(r)?,
    })
}

fn write_tool(t: &Tool, out: &mut Vec<u8>) -> Result<()> {
    write_list(out, &t.rules, |r, o| {
        r.blocks.write(o)?;
        write_opt(o, r.speed.as_ref(), |&v, o| {
            write_f32(o, v);
            Ok(())
        })?;
        write_opt(o, r.correct_drop_for_blocks.as_ref(), |&v, o| {
            write_bool(o, v);
            Ok(())
        })
    })?;
    write_f32(out, t.default_mining_speed);
    write_var_int(out, t.damage_per_block);
    write_bool(out, t.can_destroy_blocks_in_creative);
    Ok(())
}

fn read_equippable(r: &mut &[u8]) -> Result<Equippable> {
    Ok(Equippable {
        slot: read_var_int(r)?,
        sound: SoundHolder::read(r)?,
        model: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
        camera_overlay: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
        allowed_entities: read_opt(r, HolderSet::read)?,
        dispensable: read_bool(r)?,
        swappable: read_bool(r)?,
        damageable: read_bool(r)?,
        equip_on_interact: read_bool(r)?,
        shearable: read_bool(r)?,
        shearing_sound: SoundHolder::read(r)?,
    })
}

fn write_equippable(e: &Equippable, out: &mut Vec<u8>) -> Result<()> {
    write_var_int(out, e.slot);
    e.sound.write(out)?;
    write_opt(out, e.model.as_ref(), |v, o| {
        write_string(o, v, MAX_STRING_CHARS)
    })?;
    write_opt(out, e.camera_overlay.as_ref(), |v, o| {
        write_string(o, v, MAX_STRING_CHARS)
    })?;
    write_opt(out, e.allowed_entities.as_ref(), HolderSet::write)?;
    write_bool(out, e.dispensable);
    write_bool(out, e.swappable);
    write_bool(out, e.damageable);
    write_bool(out, e.equip_on_interact);
    write_bool(out, e.shearable);
    e.shearing_sound.write(out)
}

fn read_blocks_attacks(r: &mut &[u8]) -> Result<BlocksAttacks> {
    Ok(BlocksAttacks {
        block_delay_seconds: read_f32(r)?,
        disable_cooldown_scale: read_f32(r)?,
        damage_reductions: read_list(r, |s| {
            Ok(DamageReduction {
                horizontal_blocking_angle: read_f32(s)?,
                kind: read_opt(s, HolderSet::read)?,
                base: read_f32(s)?,
                factor: read_f32(s)?,
            })
        })?,
        item_damage: ItemDamageFunction {
            threshold: read_f32(r)?,
            base: read_f32(r)?,
            factor: read_f32(r)?,
        },
        bypassed_by: read_opt(r, |s| read_string(s, MAX_STRING_CHARS))?,
        block_sound: read_opt(r, SoundHolder::read)?,
        disable_sound: read_opt(r, SoundHolder::read)?,
    })
}

fn write_blocks_attacks(b: &BlocksAttacks, out: &mut Vec<u8>) -> Result<()> {
    write_f32(out, b.block_delay_seconds);
    write_f32(out, b.disable_cooldown_scale);
    write_list(out, &b.damage_reductions, |d, o| {
        write_f32(o, d.horizontal_blocking_angle);
        write_opt(o, d.kind.as_ref(), HolderSet::write)?;
        write_f32(o, d.base);
        write_f32(o, d.factor);
        Ok(())
    })?;
    write_f32(out, b.item_damage.threshold);
    write_f32(out, b.item_damage.base);
    write_f32(out, b.item_damage.factor);
    write_opt(out, b.bypassed_by.as_ref(), |v, o| {
        write_string(o, v, MAX_STRING_CHARS)
    })?;
    write_opt(out, b.block_sound.as_ref(), SoundHolder::write)?;
    write_opt(out, b.disable_sound.as_ref(), SoundHolder::write)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Slot {
    pub count: i32,
    pub item_id: i32,
    pub added: Vec<DataComponent>,
    pub removed: Vec<i32>,
}

impl Slot {
    pub const fn empty() -> Self {
        Self {
            count: 0,
            item_id: 0,
            added: Vec::new(),
            removed: Vec::new(),
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.count <= 0
    }

    pub fn read(r: &mut &[u8]) -> Result<Self> {
        Self::read_depth(r, 0)
    }

    pub fn write(&self, out: &mut Vec<u8>) -> Result<()> {
        self.write_depth(out, 0)
    }

    pub(super) fn read_depth(r: &mut &[u8], depth: usize) -> Result<Self> {
        let count = read_var_int(r)?;
        if count < 0 {
            return Err(Error::NegativeLength(i64::from(count)));
        }
        if count == 0 {
            return Ok(Self::empty());
        }
        if depth >= MAX_SLOT_DEPTH {
            return Err(Error::SlotTooDeep);
        }
        let item_id = read_var_int(r)?;
        let added_count = bounded_count(r, MAX_COMPONENTS)?;
        let removed_count = bounded_count(r, MAX_COMPONENTS)?;
        let mut added = Vec::with_capacity(added_count.min(32));
        for _ in 0..added_count {
            added.push(DataComponent::read_depth(r, depth + 1)?);
        }
        let mut removed = Vec::with_capacity(removed_count.min(32));
        for _ in 0..removed_count {
            removed.push(read_var_int(r)?);
        }
        Ok(Self {
            count,
            item_id,
            added,
            removed,
        })
    }

    pub(super) fn write_depth(&self, out: &mut Vec<u8>, depth: usize) -> Result<()> {
        if self.count < 0 {
            return Err(Error::NegativeLength(i64::from(self.count)));
        }
        if self.count == 0 {
            write_var_int(out, 0);
            return Ok(());
        }
        if depth >= MAX_SLOT_DEPTH {
            return Err(Error::SlotTooDeep);
        }
        check_len(self.added.len(), MAX_COMPONENTS)?;
        check_len(self.removed.len(), MAX_COMPONENTS)?;
        write_var_int(out, self.count);
        write_var_int(out, self.item_id);
        write_var_int(out, self.added.len() as i32);
        write_var_int(out, self.removed.len() as i32);
        for component in &self.added {
            component.write_depth(out, depth + 1)?;
        }
        for &id in &self.removed {
            write_var_int(out, id);
        }
        Ok(())
    }

    /// The form a client sends in Set Creative Mode Slot: every component's
    /// data has its length in front (real client, run 50931456060).
    pub fn read_untrusted(r: &mut &[u8]) -> Result<Self> {
        let count = read_var_int(r)?;
        if count < 0 {
            return Err(Error::NegativeLength(i64::from(count)));
        }
        if count == 0 {
            return Ok(Self::empty());
        }
        let item_id = read_var_int(r)?;
        let added_count = bounded_count(r, MAX_COMPONENTS)?;
        let removed_count = bounded_count(r, MAX_COMPONENTS)?;
        let mut added = Vec::with_capacity(added_count.min(32));
        for _ in 0..added_count {
            let id = read_var_int(r)?;
            let len = bounded_count(r, r.len())?;
            let (data, rest) = r.split_at(len);
            let mut whole = Vec::with_capacity(len + 5);
            write_var_int(&mut whole, id);
            whole.extend_from_slice(data);
            let mut whole = whole.as_slice();
            added.push(DataComponent::read_depth(&mut whole, 1)?);
            if !whole.is_empty() {
                return Err(Error::TrailingBytes(whole.len()));
            }
            *r = rest;
        }
        let mut removed = Vec::with_capacity(removed_count.min(32));
        for _ in 0..removed_count {
            removed.push(read_var_int(r)?);
        }
        Ok(Self {
            count,
            item_id,
            added,
            removed,
        })
    }

    pub fn write_untrusted(&self, out: &mut Vec<u8>) -> Result<()> {
        if self.count <= 0 {
            return self.write(out);
        }
        check_len(self.added.len(), MAX_COMPONENTS)?;
        check_len(self.removed.len(), MAX_COMPONENTS)?;
        write_var_int(out, self.count);
        write_var_int(out, self.item_id);
        write_var_int(out, self.added.len() as i32);
        write_var_int(out, self.removed.len() as i32);
        let mut whole = Vec::new();
        for component in &self.added {
            whole.clear();
            component.write_depth(&mut whole, 1)?;
            let mut data = whole.as_slice();
            write_var_int(out, read_var_int(&mut data)?);
            write_var_int(out, check_len(data.len(), i32::MAX as usize)?);
            out.extend_from_slice(data);
        }
        for &id in &self.removed {
            write_var_int(out, id);
        }
        Ok(())
    }

    pub fn custom_name(&self) -> Option<&Nbt> {
        self.added.iter().find_map(|c| match c {
            DataComponent::CustomName(name) => Some(name),
            _ => None,
        })
    }

    pub fn damage(&self) -> Option<i32> {
        self.added.iter().find_map(|c| match c {
            DataComponent::Damage(d) => Some(*d),
            _ => None,
        })
    }

    pub fn max_damage(&self) -> Option<i32> {
        self.added.iter().find_map(|c| match c {
            DataComponent::MaxDamage(d) => Some(*d),
            _ => None,
        })
    }

    pub fn enchantments(&self) -> Option<&[(i32, i32)]> {
        self.added.iter().find_map(|c| match c {
            DataComponent::Enchantments(list) => Some(list.as_slice()),
            _ => None,
        })
    }
}

pub mod clientbound {
    use super::*;

    #[derive(Debug, Clone, PartialEq)]
    pub struct ContainerSetContent {
        pub container_id: i32,
        pub state_id: i32,
        pub items: Vec<Slot>,
        pub carried_item: Slot,
    }

    impl Packet for ContainerSetContent {
        const ID: i32 = 0x12;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.container_id);
            write_var_int(out, self.state_id);
            write_vec(out, &self.items, MAX_CONTAINER_SLOTS, Slot::write)?;
            self.carried_item.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    container_id: read_var_int(s)?,
                    state_id: read_var_int(s)?,
                    items: read_vec(s, MAX_CONTAINER_SLOTS, Slot::read)?,
                    carried_item: Slot::read(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ContainerSetData {
        pub container_id: i32,
        pub property: i16,
        pub value: i16,
    }

    impl Packet for ContainerSetData {
        const ID: i32 = 0x13;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.container_id);
            write_i16(out, self.property);
            write_i16(out, self.value);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    container_id: read_var_int(s)?,
                    property: read_i16(s)?,
                    value: read_i16(s)?,
                })
            })
        }
    }

    /// What a trade asks for: an item, how many, and the component values it must carry.
    #[derive(Debug, Clone, PartialEq)]
    pub struct ItemCost {
        pub item_id: i32,
        pub count: i32,
        pub components: Vec<DataComponent>,
    }

    impl ItemCost {
        fn read(r: &mut &[u8]) -> Result<Self> {
            Ok(Self {
                item_id: read_var_int(r)?,
                count: read_var_int(r)?,
                components: read_vec(r, MAX_COMPONENTS, |s| DataComponent::read_depth(s, 1))?,
            })
        }

        fn write(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.item_id);
            write_var_int(out, self.count);
            write_vec(out, &self.components, MAX_COMPONENTS, |c, o| {
                c.write_depth(o, 1)
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct TradeOffer {
        pub cost_a: ItemCost,
        pub result: Slot,
        pub cost_b: Option<ItemCost>,
        pub out_of_stock: bool,
        pub uses: i32,
        pub max_uses: i32,
        pub xp: i32,
        pub special_price: i32,
        pub price_multiplier: f32,
        pub demand: i32,
    }

    impl TradeOffer {
        fn read(r: &mut &[u8]) -> Result<Self> {
            Ok(Self {
                cost_a: ItemCost::read(r)?,
                result: Slot::read(r)?,
                cost_b: if read_bool(r)? {
                    Some(ItemCost::read(r)?)
                } else {
                    None
                },
                out_of_stock: read_bool(r)?,
                uses: read_i32(r)?,
                max_uses: read_i32(r)?,
                xp: read_i32(r)?,
                special_price: read_i32(r)?,
                price_multiplier: read_f32(r)?,
                demand: read_i32(r)?,
            })
        }

        fn write(&self, out: &mut Vec<u8>) -> Result<()> {
            self.cost_a.write(out)?;
            self.result.write(out)?;
            write_bool(out, self.cost_b.is_some());
            if let Some(cost) = &self.cost_b {
                cost.write(out)?;
            }
            write_bool(out, self.out_of_stock);
            write_i32(out, self.uses);
            write_i32(out, self.max_uses);
            write_i32(out, self.xp);
            write_i32(out, self.special_price);
            write_f32(out, self.price_multiplier);
            write_i32(out, self.demand);
            Ok(())
        }
    }

    /// Merchant Offers: the trades a villager or wandering trader offers.
    #[derive(Debug, Clone, PartialEq)]
    pub struct MerchantOffers {
        pub container_id: i32,
        pub offers: Vec<TradeOffer>,
        pub villager_level: i32,
        pub villager_xp: i32,
        pub show_progress: bool,
        pub can_restock: bool,
    }

    impl Packet for MerchantOffers {
        const ID: i32 = 0x32;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.container_id);
            write_vec(out, &self.offers, MAX_TRADES, TradeOffer::write)?;
            write_var_int(out, self.villager_level);
            write_var_int(out, self.villager_xp);
            write_bool(out, self.show_progress);
            write_bool(out, self.can_restock);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    container_id: read_var_int(s)?,
                    offers: read_vec(s, MAX_TRADES, TradeOffer::read)?,
                    villager_level: read_var_int(s)?,
                    villager_xp: read_var_int(s)?,
                    show_progress: read_bool(s)?,
                    can_restock: read_bool(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct ContainerSetSlot {
        pub container_id: i32,
        pub state_id: i32,
        pub slot: i16,
        pub item: Slot,
    }

    impl Packet for ContainerSetSlot {
        const ID: i32 = 0x14;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.container_id);
            write_var_int(out, self.state_id);
            write_i16(out, self.slot);
            self.item.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    container_id: read_var_int(s)?,
                    state_id: read_var_int(s)?,
                    slot: read_i16(s)?,
                    item: Slot::read(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Cooldown {
        pub cooldown_group: String,
        pub cooldown_ticks: i32,
    }

    impl Packet for Cooldown {
        const ID: i32 = 0x16;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_string(out, &self.cooldown_group, MAX_STRING_CHARS)?;
            write_var_int(out, self.cooldown_ticks);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    cooldown_group: read_string(s, MAX_STRING_CHARS)?,
                    cooldown_ticks: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct SetCursorItem {
        pub item: Slot,
    }

    impl Packet for SetCursorItem {
        const ID: i32 = 0x5e;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            self.item.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    item: Slot::read(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct SetEquipment {
        pub entity_id: i32,
        pub slots: Vec<(u8, Slot)>,
    }

    impl Packet for SetEquipment {
        const ID: i32 = 0x64;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            if self.slots.is_empty() {
                return Err(Error::InvalidAction {
                    what: "equipment count",
                    value: 0,
                });
            }
            check_len(self.slots.len(), MAX_EQUIPMENT_SLOTS)?;
            write_var_int(out, self.entity_id);
            for (i, (slot_id, item)) in self.slots.iter().enumerate() {
                if *slot_id & 0x80 != 0 {
                    return Err(Error::InvalidAction {
                        what: "equipment slot",
                        value: i32::from(*slot_id),
                    });
                }
                let byte = if i + 1 < self.slots.len() {
                    *slot_id | 0x80
                } else {
                    *slot_id
                };
                write_u8(out, byte);
                item.write(out)?;
            }
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                let entity_id = read_var_int(s)?;
                let mut slots = Vec::new();
                loop {
                    if slots.len() >= MAX_EQUIPMENT_SLOTS {
                        return Err(Error::TooManyEntries {
                            len: slots.len() + 1,
                            max: MAX_EQUIPMENT_SLOTS,
                        });
                    }
                    let raw = read_u8(s)?;
                    let item = Slot::read(s)?;
                    slots.push((raw & 0x7f, item));
                    if raw & 0x80 == 0 {
                        break;
                    }
                }
                Ok(Self { entity_id, slots })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct SetPlayerInventory {
        pub slot: i32,
        pub item: Slot,
    }

    impl Packet for SetPlayerInventory {
        const ID: i32 = 0x6a;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.slot);
            self.item.write(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    slot: read_var_int(s)?,
                    item: Slot::read(s)?,
                })
            })
        }
    }
}

pub mod serverbound {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct SelectBundleItem {
        pub slot_id: i32,
        pub selected_item_index: i32,
    }

    impl Packet for SelectBundleItem {
        const ID: i32 = 0x02;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_var_int(out, self.slot_id);
            write_var_int(out, self.selected_item_index);
            Ok(())
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    slot_id: read_var_int(s)?,
                    selected_item_index: read_var_int(s)?,
                })
            })
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct SetCreativeModeSlot {
        pub slot: i16,
        pub item: Slot,
    }

    impl Packet for SetCreativeModeSlot {
        const ID: i32 = 0x37;

        fn encode_body(&self, out: &mut Vec<u8>) -> Result<()> {
            write_i16(out, self.slot);
            self.item.write_untrusted(out)
        }

        fn decode_body<R: Read>(r: &mut R) -> Result<Self> {
            whole_body(r, |s| {
                Ok(Self {
                    slot: read_i16(s)?,
                    item: Slot::read_untrusted(s)?,
                })
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::hud::{CustomSound, SoundHolder};
    use super::super::play::BlockPos;
    use super::clientbound as cb;
    use super::serverbound as sb;
    use super::*;

    fn round_trip<P: Packet + PartialEq + std::fmt::Debug>(packet: P) {
        let encoded = packet.encode().unwrap();
        assert_eq!(P::decode(&encoded).unwrap(), packet);
    }

    fn text(s: &str) -> Nbt {
        Nbt::String(s.into())
    }

    fn sample_slot() -> Slot {
        Slot {
            count: 1,
            item_id: 742,
            added: vec![DataComponent::Damage(12)],
            removed: vec![19],
        }
    }

    #[test]
    fn long_item_lists_and_holder_sets_decode() {
        let slot = Slot {
            count: 1,
            item_id: 1,
            added: vec![DataComponent::Lore(
                (0..2000).map(|i| text(&format!("line {i}"))).collect(),
            )],
            removed: Vec::new(),
        };
        let mut bytes = Vec::new();
        slot.write(&mut bytes).unwrap();
        assert_eq!(Slot::read(&mut bytes.as_slice()).unwrap(), slot);

        let set = HolderSet::Ids((0..5000).collect());
        let mut bytes = Vec::new();
        set.write(&mut bytes).unwrap();
        assert_eq!(HolderSet::read(&mut bytes.as_slice()).unwrap(), set);
    }

    #[test]
    fn lying_item_list_lengths_fail_cleanly() {
        let mut lore = Vec::new();
        for v in [1, 1, 1, 0, 11, i32::MAX] {
            write_var_int(&mut lore, v);
        }
        lore.extend_from_slice(&[0; 4]);
        assert!(matches!(
            Slot::read(&mut lore.as_slice()),
            Err(Error::TooManyEntries { max: 4, .. })
        ));

        let mut set = Vec::new();
        write_var_int(&mut set, i32::MAX);
        set.extend_from_slice(&[0; 4]);
        assert!(matches!(
            HolderSet::read(&mut set.as_slice()),
            Err(Error::TooManyEntries { max: 4, .. })
        ));
    }

    #[test]
    fn all_104_slot_components_round_trip() {
        let sound = SoundHolder::Direct(CustomSound {
            name: "minecraft:item.custom".into(),
            fixed_range: Some(8.0),
        });
        let effect = PotionEffect {
            id: 1,
            details: EffectDetails {
                amplifier: 1,
                duration: 200,
                ambient: false,
                show_particles: true,
                show_icon: true,
                hidden_effect: Some(Box::new(EffectDetails {
                    amplifier: 0,
                    duration: 400,
                    ambient: true,
                    show_particles: false,
                    show_icon: false,
                    hidden_effect: None,
                })),
            },
        };
        let block_pred = BlockPredicate {
            blocks: Some(HolderSet::Tag("minecraft:logs".into())),
            properties: Some(vec![
                PropertyMatcher {
                    name: "axis".into(),
                    value: PropertyValue::Exact("y".into()),
                },
                PropertyMatcher {
                    name: "stage".into(),
                    value: PropertyValue::Range {
                        min: "0".into(),
                        max: "5".into(),
                    },
                },
            ]),
            nbt: Some(Nbt::Compound(vec![("Custom".into(), Nbt::Byte(1))])),
            components: DataComponentMatchers {
                exact: vec![DataComponent::Unbreakable],
                partial: vec![PartialMatcher {
                    id: 2,
                    value: Nbt::Compound(Vec::new()),
                }],
            },
        };
        let profile = ResolvableProfile {
            profile: ProfileKind::Partial {
                name: Some("Alex".into()),
                uuid: Some(0x1122),
                properties: vec![ProfileProperty {
                    name: "textures".into(),
                    value: "abc".into(),
                    signature: Some("sig".into()),
                }],
            },
            skin_patch: PlayerSkinPatch {
                body: Some("minecraft:entity/player/wide/alex".into()),
                cape: None,
                elytra: None,
                model: Some(1),
            },
        };
        let explosion = FireworkExplosion {
            shape: 2,
            colors: vec![0x00ff_0000, 0x0000_ff00],
            fade_colors: vec![0x00ff_ffff],
            has_trail: true,
            has_twinkle: false,
        };
        let all: Vec<DataComponent> = vec![
            DataComponent::CustomData(text("cd")),
            DataComponent::MaxStackSize(16),
            DataComponent::MaxDamage(250),
            DataComponent::Damage(10),
            DataComponent::Unbreakable,
            DataComponent::UseEffects(UseEffects {
                can_sprint: true,
                interact_vibrations: false,
                speed_multiplier: 0.35,
            }),
            DataComponent::CustomName(text("Blade")),
            DataComponent::MinimumAttackCharge(0.5),
            DataComponent::DamageType(EitherHolder::Key("minecraft:player_attack".into())),
            DataComponent::ItemName(text("Iron")),
            DataComponent::ItemModel("minecraft:diamond_sword".into()),
            DataComponent::Lore(vec![text("Line 1"), text("Line 2")]),
            DataComponent::Rarity(2),
            DataComponent::Enchantments(vec![(16, 5), (20, 2)]),
            DataComponent::CanPlaceOn(vec![block_pred.clone()]),
            DataComponent::CanBreak(vec![block_pred]),
            DataComponent::AttributeModifiers(vec![AttributeModifierEntry {
                attribute_id: 2,
                id: "minecraft:base_attack_damage".into(),
                value: 7.0,
                operation: 0,
                slot: 1,
                display: ModifierDisplay::Override(text("+7")),
            }]),
            DataComponent::CustomModelData(Box::new(CustomModelData {
                floats: vec![1.5],
                flags: vec![true, false],
                strings: vec!["variant".into()],
                colors: vec![0x0012_3456],
            })),
            DataComponent::TooltipDisplay(TooltipDisplay {
                hide_tooltip: false,
                hidden_components: vec![13, 16],
            }),
            DataComponent::RepairCost(3),
            DataComponent::CreativeSlotLock,
            DataComponent::EnchantmentGlintOverride(true),
            DataComponent::IntangibleProjectile(Nbt::Compound(Vec::new())),
            DataComponent::Food(Food {
                nutrition: 8,
                saturation: 12.8,
                can_always_eat: true,
            }),
            DataComponent::Consumable(Box::new(Consumable {
                consume_seconds: 1.6,
                animation: 1,
                sound: sound.clone(),
                makes_particles: true,
                effects: vec![ConsumeEffect::ApplyEffects {
                    effects: vec![effect.clone()],
                    probability: 1.0,
                }],
            })),
            DataComponent::UseRemainder(Box::new(sample_slot())),
            DataComponent::UseCooldown(UseCooldown {
                seconds: 2.5,
                cooldown_group: Some("minecraft:ender_pearl".into()),
            }),
            DataComponent::DamageResistant("minecraft:is_fire".into()),
            DataComponent::Tool(Box::new(Tool {
                rules: vec![ToolRule {
                    blocks: HolderSet::Ids(vec![1, 2, 3]),
                    speed: Some(8.0),
                    correct_drop_for_blocks: Some(true),
                }],
                default_mining_speed: 1.0,
                damage_per_block: 1,
                can_destroy_blocks_in_creative: false,
            })),
            DataComponent::Weapon(Weapon {
                item_damage_per_attack: 1,
                disable_blocking_for_seconds: 5.0,
            }),
            DataComponent::AttackRange(Box::new(AttackRange {
                min_range: 0.0,
                max_range: 3.0,
                min_creative_range: 0.0,
                max_creative_range: 5.0,
                hitbox_margin: 0.3,
                mob_factor: 1.0,
            })),
            DataComponent::Enchantable(15),
            DataComponent::Equippable(Box::new(Equippable {
                slot: 4,
                sound: SoundHolder::Registry(5),
                model: Some("minecraft:diamond".into()),
                camera_overlay: None,
                allowed_entities: Some(HolderSet::Ids(vec![100])),
                dispensable: true,
                swappable: true,
                damageable: true,
                equip_on_interact: false,
                shearable: false,
                shearing_sound: SoundHolder::Registry(6),
            })),
            DataComponent::Repairable(HolderSet::Tag("minecraft:iron_tool_materials".into())),
            DataComponent::Glider,
            DataComponent::TooltipStyle("minecraft:custom".into()),
            DataComponent::DeathProtection(vec![
                ConsumeEffect::ClearAllEffects,
                ConsumeEffect::TeleportRandomly(8.0),
                ConsumeEffect::RemoveEffects(HolderSet::Ids(vec![4])),
                ConsumeEffect::PlaySound(sound.clone()),
            ]),
            DataComponent::BlocksAttacks(Box::new(BlocksAttacks {
                block_delay_seconds: 0.25,
                disable_cooldown_scale: 1.0,
                damage_reductions: vec![DamageReduction {
                    horizontal_blocking_angle: 90.0,
                    kind: None,
                    base: 0.0,
                    factor: 1.0,
                }],
                item_damage: ItemDamageFunction {
                    threshold: 3.0,
                    base: 1.0,
                    factor: 1.0,
                },
                bypassed_by: Some("minecraft:bypasses_shield".into()),
                block_sound: Some(sound.clone()),
                disable_sound: None,
            })),
            DataComponent::PiercingWeapon(Box::new(PiercingWeapon {
                deals_knockback: true,
                dismounts: true,
                sound: Some(sound.clone()),
                hit_sound: None,
            })),
            DataComponent::KineticWeapon(Box::new(KineticWeapon {
                contact_cooldown_ticks: 10,
                delay_ticks: 0,
                dismount_conditions: Some(KineticCondition {
                    max_duration_ticks: 40,
                    min_speed: 5.0,
                    min_relative_speed: 3.0,
                }),
                knockback_conditions: None,
                damage_conditions: None,
                forward_movement: 0.5,
                damage_multiplier: 1.25,
                sound: None,
                hit_sound: Some(sound.clone()),
            })),
            DataComponent::SwingAnimation(SwingAnimation {
                kind: 2,
                duration: 6,
            }),
            DataComponent::StoredEnchantments(vec![(33, 1)]),
            DataComponent::DyedColor(0x00aa_bbcc),
            DataComponent::MapColor(0x0011_2233),
            DataComponent::MapId(42),
            DataComponent::MapDecorations(Nbt::Compound(Vec::new())),
            DataComponent::MapPostProcessing(1),
            DataComponent::ChargedProjectiles(vec![sample_slot()]),
            DataComponent::BundleContents(vec![sample_slot(), Slot::empty()]),
            DataComponent::PotionContents(Box::new(PotionContents {
                potion_id: Some(7),
                custom_color: Some(0x00ff_00ff),
                custom_effects: vec![effect],
                custom_name: Some("swift".into()),
            })),
            DataComponent::PotionDurationScale(0.5),
            DataComponent::SuspiciousStewEffects(vec![SuspiciousStewEffect {
                effect_id: 23,
                duration: 160,
            }]),
            DataComponent::WritableBookContent(vec![FilterableString {
                raw: "page 1".into(),
                filtered: Some("safe".into()),
            }]),
            DataComponent::WrittenBookContent(Box::new(WrittenBookContent {
                title: FilterableString {
                    raw: "Book".into(),
                    filtered: None,
                },
                author: "Steve".into(),
                generation: 1,
                pages: vec![FilterableNbt {
                    raw: text("Chapter 1"),
                    filtered: Some(text("Clean 1")),
                }],
                resolved: true,
            })),
            DataComponent::Trim(Box::new(ArmorTrim {
                material: RegistryHolder::Direct(Box::new(TrimMaterialData {
                    asset_base: "quartz".into(),
                    override_armor_assets: vec![("minecraft:iron".into(), "iron_darker".into())],
                    description: text("Quartz"),
                })),
                pattern: RegistryHolder::Direct(Box::new(TrimPatternData {
                    asset_id: "minecraft:ward".into(),
                    description: text("Ward"),
                    decal: true,
                })),
            })),
            DataComponent::DebugStickState(Nbt::Compound(Vec::new())),
            DataComponent::EntityData(Box::new(TypedEntityData {
                kind: 90,
                data: Nbt::Compound(Vec::new()),
            })),
            DataComponent::BucketEntityData(Nbt::Compound(Vec::new())),
            DataComponent::BlockEntityData(Box::new(TypedEntityData {
                kind: 3,
                data: Nbt::Compound(Vec::new()),
            })),
            DataComponent::Instrument(Box::new(EitherHolder::Holder(RegistryHolder::Direct(
                Box::new(InstrumentData {
                    sound: sound.clone(),
                    use_duration: 7.0,
                    range: 256.0,
                    description: text("Ponder"),
                }),
            )))),
            DataComponent::ProvidesTrimMaterial(Box::new(EitherHolder::Key(
                "minecraft:amethyst".into(),
            ))),
            DataComponent::OminousBottleAmplifier(2),
            DataComponent::JukeboxPlayable(Box::new(EitherHolder::Holder(RegistryHolder::Direct(
                Box::new(JukeboxSongData {
                    sound: sound.clone(),
                    description: text("Cat"),
                    length_seconds: 185.0,
                    comparator_output: 2,
                }),
            )))),
            DataComponent::ProvidesBannerPatterns("minecraft:pattern_item/flower".into()),
            DataComponent::Recipes(Nbt::List(vec![text("minecraft:stick")])),
            DataComponent::LodestoneTracker(Box::new(LodestoneTracker {
                target: Some(GlobalPos {
                    dimension: "minecraft:overworld".into(),
                    position: BlockPos {
                        x: 10,
                        y: 64,
                        z: -20,
                    }
                    .to_packed(),
                }),
                tracked: true,
            })),
            DataComponent::FireworkExplosion(Box::new(explosion.clone())),
            DataComponent::Fireworks(Box::new(Fireworks {
                flight_duration: 3,
                explosions: vec![explosion],
            })),
            DataComponent::Profile(Box::new(profile)),
            DataComponent::NoteBlockSound("minecraft:entity.creeper.primed".into()),
            DataComponent::BannerPatterns(vec![BannerPatternLayer {
                pattern: RegistryHolder::Direct(Box::new(BannerPatternData {
                    asset_id: "minecraft:creeper".into(),
                    translation_key: "block.minecraft.banner.creeper".into(),
                })),
                color: 14,
            }]),
            DataComponent::BaseColor(11),
            DataComponent::PotDecorations(vec![1, 2, 3, 4]),
            DataComponent::Container(vec![sample_slot(), Slot::empty()]),
            DataComponent::BlockState(vec![("lit".into(), "true".into())]),
            DataComponent::Bees(vec![BeehiveOccupant {
                entity_data: TypedEntityData {
                    kind: 11,
                    data: Nbt::Compound(vec![("x".into(), Nbt::Int(1))]),
                },
                ticks_in_hive: 120,
                min_ticks_in_hive: 2400,
            }]),
            DataComponent::Lock(Nbt::Compound(Vec::new())),
            DataComponent::ContainerLoot(Nbt::Compound(Vec::new())),
            DataComponent::BreakSound(Box::new(sound)),
            DataComponent::VillagerVariant(0),
            DataComponent::WolfVariant(1),
            DataComponent::WolfSoundVariant(2),
            DataComponent::WolfCollar(3),
            DataComponent::FoxVariant(1),
            DataComponent::SalmonSize(2),
            DataComponent::ParrotVariant(4),
            DataComponent::TropicalFishPattern(5),
            DataComponent::TropicalFishBaseColor(6),
            DataComponent::TropicalFishPatternColor(7),
            DataComponent::MooshroomVariant(1),
            DataComponent::RabbitVariant(3),
            DataComponent::PigVariant(2),
            DataComponent::CowVariant(1),
            DataComponent::ChickenVariant(EitherHolder::Holder(2)),
            DataComponent::ZombieNautilusVariant(EitherHolder::Key("minecraft:warm".into())),
            DataComponent::FrogVariant(1),
            DataComponent::HorseVariant(4),
            DataComponent::PaintingVariant(Box::new(RegistryHolder::Direct(Box::new(
                PaintingVariantData {
                    width: 2,
                    height: 3,
                    asset_id: "minecraft:kebab".into(),
                    title: Some(text("Kebab")),
                    author: None,
                },
            )))),
            DataComponent::LlamaVariant(2),
            DataComponent::AxolotlVariant(4),
            DataComponent::CatVariant(8),
            DataComponent::CatCollar(14),
            DataComponent::SheepColor(10),
            DataComponent::ShulkerColor(9),
        ];
        assert_eq!(all.len(), 104);
        for (expected_id, comp) in all.iter().enumerate() {
            assert_eq!(comp.id(), expected_id as i32);
        }

        let mega_slot = Slot {
            count: 3,
            item_id: 99,
            added: all,
            removed: vec![0, 4],
        };
        let mut wire = Vec::new();
        mega_slot.write(&mut wire).unwrap();
        let mut r = wire.as_slice();
        let decoded = Slot::read(&mut r).unwrap();
        assert_eq!(decoded, mega_slot);
        assert!(r.is_empty());
        assert_eq!(decoded.custom_name(), Some(&text("Blade")));
        assert_eq!(decoded.damage(), Some(10));
        assert_eq!(decoded.max_damage(), Some(250));
        assert_eq!(decoded.enchantments(), Some(&[(16, 5), (20, 2)][..]));
    }

    #[test]
    fn codec_fixes_match_wire_layout() {
        let painting = PaintingVariantData {
            width: 2,
            height: 3,
            asset_id: "a".into(),
            title: None,
            author: None,
        };
        let mut out = Vec::new();
        painting.write(&mut out).unwrap();
        assert_eq!(out, [0, 0, 0, 2, 0, 0, 0, 3, 1, b'a', 0, 0]);
        assert_eq!(PaintingVariantData::read(&mut &out[..]).unwrap(), painting);

        let predicate = BlockPredicate {
            blocks: None,
            properties: Some(vec![PropertyMatcher {
                name: "p".into(),
                value: PropertyValue::Range {
                    min: "1".into(),
                    max: "2".into(),
                },
            }]),
            nbt: Some(Nbt::Compound(Vec::new())),
            components: DataComponentMatchers {
                exact: Vec::new(),
                partial: vec![PartialMatcher {
                    id: 4,
                    value: Nbt::Compound(Vec::new()),
                }],
            },
        };
        let mut out = Vec::new();
        predicate.write_depth(&mut out, 0).unwrap();
        assert_eq!(
            out,
            [0, 1, 1, 1, b'p', 0, 1, b'1', 1, b'2', 10, 0, 0, 1, 4, 10, 0]
        );
        let mut r = &out[..];
        assert_eq!(BlockPredicate::read_depth(&mut r, 0).unwrap(), predicate);
        assert!(r.is_empty());

        let absent = BlockPredicate {
            nbt: None,
            ..predicate
        };
        let mut out = Vec::new();
        absent.write_depth(&mut out, 0).unwrap();
        assert_eq!(out[10], 0);
        assert_eq!(
            BlockPredicate::read_depth(&mut &out[..], 0).unwrap(),
            absent
        );

        let bees = DataComponent::Bees(vec![BeehiveOccupant {
            entity_data: TypedEntityData {
                kind: 11,
                data: Nbt::Compound(Vec::new()),
            },
            ticks_in_hive: 1,
            min_ticks_in_hive: 2,
        }]);
        let mut out = Vec::new();
        bees.write_depth(&mut out, 0).unwrap();
        assert_eq!(out, [75, 1, 11, 10, 0, 1, 2]);
        assert_eq!(DataComponent::read_depth(&mut &out[..], 0).unwrap(), bees);
    }

    #[test]
    fn slot_packets_and_bounds_work() {
        round_trip(cb::ContainerSetContent {
            container_id: 1,
            state_id: 5,
            items: vec![Slot::empty(), sample_slot()],
            carried_item: sample_slot(),
        });
        round_trip(cb::ContainerSetData {
            container_id: 2,
            property: 0,
            value: 150,
        });
        round_trip(cb::ContainerSetSlot {
            container_id: -1,
            state_id: 9,
            slot: -1,
            item: sample_slot(),
        });
        round_trip(cb::Cooldown {
            cooldown_group: "minecraft:ender_pearl".into(),
            cooldown_ticks: 20,
        });
        round_trip(cb::SetCursorItem {
            item: sample_slot(),
        });
        round_trip(cb::SetEquipment {
            entity_id: 77,
            slots: vec![(0, sample_slot()), (5, Slot::empty())],
        });
        round_trip(cb::SetPlayerInventory {
            slot: 40,
            item: sample_slot(),
        });
        round_trip(sb::SetCreativeModeSlot {
            slot: 36,
            item: sample_slot(),
        });

        let eq = cb::SetEquipment {
            entity_id: 1,
            slots: vec![(0, Slot::empty()), (4, Slot::empty())],
        };
        let raw_eq = eq.encode().unwrap();
        assert_eq!(raw_eq, vec![0x64, 1, 0x80, 0, 0x04, 0]);
        assert_eq!(cb::SetEquipment::decode(&raw_eq).unwrap(), eq);

        let empty_eq = cb::SetEquipment {
            entity_id: 1,
            slots: Vec::new(),
        };
        assert!(empty_eq.encode().is_err());

        let mut deep = Slot::empty();
        for _ in 0..=MAX_SLOT_DEPTH {
            deep = Slot {
                count: 1,
                item_id: 1,
                added: vec![DataComponent::UseRemainder(Box::new(deep))],
                removed: Vec::new(),
            };
        }
        assert!(matches!(
            deep.write(&mut Vec::new()),
            Err(Error::SlotTooDeep)
        ));

        let mut bad_comp = vec![1u8, 1, 1, 0];
        write_var_int(&mut bad_comp, 999);
        let mut r = bad_comp.as_slice();
        assert!(matches!(
            Slot::read(&mut r),
            Err(Error::InvalidAction {
                what: "slot component",
                value: 999
            })
        ));
    }

    #[test]
    fn hostile_slot_encodings_are_rejected() {
        let bees = DataComponent::Bees(vec![BeehiveOccupant {
            entity_data: TypedEntityData {
                kind: 11,
                data: Nbt::Compound(Vec::new()),
            },
            ticks_in_hive: 1,
            min_ticks_in_hive: 2,
        }]);
        let slot = Slot {
            count: 3,
            item_id: 37,
            added: vec![bees],
            removed: vec![9],
        };
        let mut out = Vec::new();
        slot.write(&mut out).unwrap();
        assert_eq!(
            out,
            [3, 37, 1, 1, 75, 1, 11, 10, 0, 1, 2, 9],
            "count first, then item id, then the component patch"
        );
        assert_eq!(Slot::read(&mut &out[..]).unwrap(), slot);

        let negative_count = [0xFF, 0xFF, 0xFF, 0xFF, 0x0F];
        assert!(matches!(
            Slot::read(&mut &negative_count[..]),
            Err(Error::NegativeLength(-1))
        ));

        assert!(matches!(
            Slot::read(&mut &[1][..]),
            Err(Error::UnexpectedEof)
        ));

        let mut huge_added = vec![1u8, 1];
        write_var_int(&mut huge_added, MAX_COMPONENTS as i32 + 1);
        write_var_int(&mut huge_added, 0);
        assert!(Slot::read(&mut &huge_added[..]).is_err());

        let mut negative_removed = vec![1u8, 1, 0];
        write_var_int(&mut negative_removed, -1);
        assert!(Slot::read(&mut &negative_removed[..]).is_err());

        let mut deep = Vec::new();
        for _ in 0..MAX_SLOT_DEPTH {
            deep.extend_from_slice(&[1, 1, 1, 0, 25]);
        }
        deep.push(1);
        assert!(matches!(
            Slot::read(&mut &deep[..]),
            Err(Error::SlotTooDeep)
        ));

        let mut content = vec![0x12u8, 0, 0];
        write_var_int(&mut content, MAX_CONTAINER_SLOTS as i32 + 1);
        assert!(cb::ContainerSetContent::decode(&content).is_err());

        let mut content = vec![0x12u8, 0, 0];
        write_var_int(&mut content, -1);
        assert!(cb::ContainerSetContent::decode(&content).is_err());
    }

    #[test]
    fn select_bundle_item_round_trip() {
        let packet = sb::SelectBundleItem {
            slot_id: 5,
            selected_item_index: 2,
        };
        let encoded = packet.encode().unwrap();
        assert_eq!(encoded, vec![0x02, 0x05, 0x02]);
        assert_eq!(sb::SelectBundleItem::decode(&encoded).unwrap(), packet);

        let deselect = sb::SelectBundleItem {
            slot_id: -1,
            selected_item_index: -1,
        };
        assert_eq!(
            sb::SelectBundleItem::decode(&deselect.encode().unwrap()).unwrap(),
            deselect
        );

        assert!(sb::SelectBundleItem::decode(&[0x02, 0x05]).is_err());
    }
}
