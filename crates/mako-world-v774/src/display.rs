//! Display entities (`text_display`, `block_display`, `item_display`): their synched data.
//!
//! Indices are the Minecraft Wiki's entity metadata table (Display: 8 to 22; Text Display: 23 to
//! 27; Block Display: 23; Item Display: 23 and 24). Missing entries read as the defaults the wiki
//! lists.

use mako_protocol::v774::metadata::EntityDataValue;
use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::Slot;

use crate::Entity;

pub const META_INTERPOLATION_DELAY: u8 = 8;
pub const META_TRANSFORM_DURATION: u8 = 9;
pub const META_POSITION_DURATION: u8 = 10;
pub const META_TRANSLATION: u8 = 11;
pub const META_SCALE: u8 = 12;
pub const META_LEFT_ROTATION: u8 = 13;
pub const META_RIGHT_ROTATION: u8 = 14;
pub const META_BILLBOARD: u8 = 15;
pub const META_BRIGHTNESS: u8 = 16;
pub const META_VIEW_RANGE: u8 = 17;
pub const META_SHADOW_RADIUS: u8 = 18;
pub const META_SHADOW_STRENGTH: u8 = 19;
pub const META_WIDTH: u8 = 20;
pub const META_HEIGHT: u8 = 21;
pub const META_GLOW_COLOR: u8 = 22;
pub const META_TEXT: u8 = 23;
pub const META_LINE_WIDTH: u8 = 24;
pub const META_BACKGROUND: u8 = 25;
pub const META_TEXT_OPACITY: u8 = 26;
pub const META_TEXT_FLAGS: u8 = 27;
pub const META_BLOCK_STATE: u8 = 23;
pub const META_ITEM: u8 = 23;
pub const META_ITEM_CONTEXT: u8 = 24;

pub const TEXT_SHADOW: i8 = 0x01;
pub const TEXT_SEE_THROUGH: i8 = 0x02;
pub const TEXT_DEFAULT_BACKGROUND: i8 = 0x04;
pub const TEXT_ALIGN_LEFT: i8 = 0x08;
pub const TEXT_ALIGN_RIGHT: i8 = 0x10;

pub const DEFAULT_BACKGROUND: u32 = 0x4000_0000;
pub const DEFAULT_LINE_WIDTH: i32 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Block,
    Item,
}

/// Which display an entity type name is, if any.
pub fn kind_of(name: &str) -> Option<Kind> {
    match name.strip_prefix("minecraft:").unwrap_or(name) {
        "text_display" => Some(Kind::Text),
        "block_display" => Some(Kind::Block),
        "item_display" => Some(Kind::Item),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transformation {
    pub translation: [f32; 3],
    pub scale: [f32; 3],
    pub left: [f32; 4],
    pub right: [f32; 4],
}

impl Default for Transformation {
    fn default() -> Self {
        Self {
            translation: [0.0; 3],
            scale: [1.0; 3],
            left: [0.0, 0.0, 0.0, 1.0],
            right: [0.0, 0.0, 0.0, 1.0],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Billboard {
    #[default]
    Fixed,
    Vertical,
    Horizontal,
    Center,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayBase {
    pub transformation: Transformation,
    /// Ticks to wait before a changed transformation starts to move.
    pub interpolation_delay: i32,
    /// Ticks a changed transformation takes.
    pub transform_duration: i32,
    pub position_duration: i32,
    pub billboard: Billboard,
    /// Block and sky light 0..=15 each, when overridden.
    pub brightness: Option<(u8, u8)>,
    pub view_range: f32,
    pub shadow_radius: f32,
    pub shadow_strength: f32,
    pub width: f32,
    pub height: f32,
    pub glow_color: i32,
}

fn int(entity: &Entity, index: u8, default: i32) -> i32 {
    match entity.metadata.get(&index) {
        Some(EntityDataValue::Int(v)) => *v,
        _ => default,
    }
}

fn float(entity: &Entity, index: u8, default: f32) -> f32 {
    match entity.metadata.get(&index) {
        Some(EntityDataValue::Float(v)) if v.is_finite() => *v,
        _ => default,
    }
}

fn finite3(v: [f32; 3], default: [f32; 3]) -> [f32; 3] {
    if v.iter().all(|c| c.is_finite()) {
        v
    } else {
        default
    }
}

fn finite4(v: [f32; 4], default: [f32; 4]) -> [f32; 4] {
    if v.iter().all(|c| c.is_finite()) {
        v
    } else {
        default
    }
}

pub fn base(entity: &Entity) -> DisplayBase {
    let d = Transformation::default();
    let vec3 = |index, default: [f32; 3]| match entity.metadata.get(&index) {
        Some(EntityDataValue::Vector3(v)) => finite3(*v, default),
        _ => default,
    };
    let quat = |index, default: [f32; 4]| match entity.metadata.get(&index) {
        Some(EntityDataValue::Quaternion(v)) => finite4(*v, default),
        _ => default,
    };
    let billboard = match entity.metadata.get(&META_BILLBOARD) {
        Some(EntityDataValue::Byte(1)) => Billboard::Vertical,
        Some(EntityDataValue::Byte(2)) => Billboard::Horizontal,
        Some(EntityDataValue::Byte(3)) => Billboard::Center,
        _ => Billboard::Fixed,
    };
    // Packed as block light << 4 | sky light << 20; -1 is "no override".
    let brightness = match int(entity, META_BRIGHTNESS, -1) {
        v if v < 0 => None,
        v => Some((((v >> 4) & 15) as u8, ((v >> 20) & 15) as u8)),
    };
    DisplayBase {
        transformation: Transformation {
            translation: vec3(META_TRANSLATION, d.translation),
            scale: vec3(META_SCALE, d.scale),
            left: quat(META_LEFT_ROTATION, d.left),
            right: quat(META_RIGHT_ROTATION, d.right),
        },
        interpolation_delay: int(entity, META_INTERPOLATION_DELAY, 0),
        transform_duration: int(entity, META_TRANSFORM_DURATION, 0),
        position_duration: int(entity, META_POSITION_DURATION, 0),
        billboard,
        brightness,
        view_range: float(entity, META_VIEW_RANGE, 1.0),
        shadow_radius: float(entity, META_SHADOW_RADIUS, 0.0),
        shadow_strength: float(entity, META_SHADOW_STRENGTH, 1.0),
        width: float(entity, META_WIDTH, 0.0),
        height: float(entity, META_HEIGHT, 0.0),
        glow_color: int(entity, META_GLOW_COLOR, -1),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Center,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextStyle {
    pub line_width: i32,
    /// ARGB.
    pub background: u32,
    /// 0..=255; the wire byte -1 is 255.
    pub opacity: u8,
    pub shadow: bool,
    pub see_through: bool,
    pub default_background: bool,
    pub align: Align,
}

/// The text component, if the entity has one.
pub fn text(entity: &Entity) -> Option<&Nbt> {
    match entity.metadata.get(&META_TEXT) {
        Some(EntityDataValue::Component(nbt)) => Some(nbt),
        _ => None,
    }
}

pub fn text_style(entity: &Entity) -> TextStyle {
    let flags = match entity.metadata.get(&META_TEXT_FLAGS) {
        Some(EntityDataValue::Byte(b)) => *b,
        _ => 0,
    };
    let opacity = match entity.metadata.get(&META_TEXT_OPACITY) {
        Some(EntityDataValue::Byte(b)) => *b as u8,
        _ => 255,
    };
    TextStyle {
        line_width: int(entity, META_LINE_WIDTH, DEFAULT_LINE_WIDTH),
        background: int(entity, META_BACKGROUND, DEFAULT_BACKGROUND as i32) as u32,
        opacity,
        shadow: flags & TEXT_SHADOW != 0,
        see_through: flags & TEXT_SEE_THROUGH != 0,
        default_background: flags & TEXT_DEFAULT_BACKGROUND != 0,
        align: if flags & TEXT_ALIGN_LEFT != 0 {
            Align::Left
        } else if flags & TEXT_ALIGN_RIGHT != 0 {
            Align::Right
        } else {
            Align::Center
        },
    }
}

/// The global block state id of a block display.
pub fn block_state(entity: &Entity) -> Option<i32> {
    match entity.metadata.get(&META_BLOCK_STATE) {
        Some(EntityDataValue::BlockState(s)) => Some(*s),
        _ => None,
    }
}

/// The stack of an item display and its display context (0 none, 1/2 third person left/right
/// hand, 3/4 first person left/right hand, 5 head, 6 gui, 7 ground, 8 fixed).
pub fn item(entity: &Entity) -> Option<(&Slot, u8)> {
    match entity.metadata.get(&META_ITEM) {
        Some(EntityDataValue::ItemStack(slot)) => {
            let context = match entity.metadata.get(&META_ITEM_CONTEXT) {
                Some(EntityDataValue::Byte(b)) => *b as u8,
                _ => 0,
            };
            Some((slot, context))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustc_hash::FxHashMap;

    fn entity(entries: Vec<(u8, EntityDataValue)>) -> Entity {
        Entity {
            id: 1,
            uuid: 1,
            kind: 0,
            position: [0.0; 3],
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            head_yaw: 0.0,
            on_ground: false,
            data: 0,
            passengers: Vec::new(),
            leash_holder: None,
            attributes: FxHashMap::default(),
            effects: FxHashMap::default(),
            metadata: entries.into_iter().collect(),
            equipment: FxHashMap::default(),
            teleports: 0,
            places: 0,
            seatings: 0,
            moves: 0,
            motions: 0,
        }
    }

    #[test]
    fn defaults_without_metadata() {
        let e = entity(vec![]);
        let b = base(&e);
        assert_eq!(b.transformation, Transformation::default());
        assert_eq!(b.billboard, Billboard::Fixed);
        assert_eq!(b.brightness, None);
        assert_eq!(b.view_range, 1.0);
        let t = text_style(&e);
        assert_eq!(t.line_width, 200);
        assert_eq!(t.background, 0x4000_0000);
        assert_eq!(t.opacity, 255);
        assert_eq!(t.align, Align::Center);
    }

    #[test]
    fn reads_every_display_field_by_its_wiki_index() {
        let e = entity(vec![
            (8, EntityDataValue::Int(3)),
            (9, EntityDataValue::Int(20)),
            (11, EntityDataValue::Vector3([1.0, 2.0, 3.0])),
            (12, EntityDataValue::Vector3([2.0, 2.0, 2.0])),
            (13, EntityDataValue::Quaternion([0.0, 0.5, 0.0, 0.5])),
            (15, EntityDataValue::Byte(3)),
            (16, EntityDataValue::Int((5 << 4) | (9 << 20))),
            (17, EntityDataValue::Float(2.5)),
            (24, EntityDataValue::Int(80)),
            (25, EntityDataValue::Int(0x80ff_0000_u32 as i32)),
            (26, EntityDataValue::Byte(-128)),
            (27, EntityDataValue::Byte(0x01 | 0x02 | 0x10)),
        ]);
        let b = base(&e);
        assert_eq!(b.interpolation_delay, 3);
        assert_eq!(b.transform_duration, 20);
        assert_eq!(b.transformation.translation, [1.0, 2.0, 3.0]);
        assert_eq!(b.transformation.scale, [2.0; 3]);
        assert_eq!(b.billboard, Billboard::Center);
        assert_eq!(b.brightness, Some((5, 9)));
        assert_eq!(b.view_range, 2.5);
        let t = text_style(&e);
        assert_eq!(t.line_width, 80);
        assert_eq!(t.background, 0x80ff_0000);
        assert_eq!(t.opacity, 128);
        assert!(t.shadow && t.see_through && !t.default_background);
        assert_eq!(t.align, Align::Right);
    }

    /// The synched data the real 1.21.11 client held for a `text_display` summoned with only
    /// `text:"Hello world"` (oracle `1.21.11-shots-displays/text_basic`, entity state wire bytes).
    const REAL_TEXT_DISPLAY: &str = "0000000101ac020206000308000408000508000614000701000801000901000a01000b230000000000000000000000000c233f8000003f8000003f8000000d240000000000000000000000003f8000000e240000000000000000000000003f8000000f00001001ffffffff0f11033f80000012030000000013033f8000001403000000001503000000001601ffffffff0f170508000b48656c6c6f20776f726c641801c801190180808080041a00ff1b0000";

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn the_real_clients_default_display_data_decodes_to_the_defaults() {
        use mako_protocol::packet::Packet;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        let mut body = vec![3u8];
        body.extend(unhex(REAL_TEXT_DISPLAY));
        body.push(0xff);
        let packet = SetEntityData::decode_body(&mut &body[..]).expect("decodes");
        let e = entity(
            packet
                .entries
                .into_iter()
                .map(|e| (e.index, e.value))
                .collect(),
        );
        assert_eq!(base(&e), base(&entity(vec![])));
        let style = text_style(&e);
        assert_eq!(style, text_style(&entity(vec![])));
        assert_eq!(style.line_width, 200);
        assert_eq!(style.background, 0x4000_0000);
        assert_eq!(text(&e), Some(&Nbt::String("Hello world".into())));
    }

    #[test]
    fn non_finite_transformations_fall_back() {
        let e = entity(vec![(12, EntityDataValue::Vector3([f32::NAN, 1.0, 1.0]))]);
        assert_eq!(base(&e).transformation.scale, [1.0; 3]);
    }

    #[test]
    fn kinds_by_name() {
        assert_eq!(kind_of("minecraft:text_display"), Some(Kind::Text));
        assert_eq!(kind_of("minecraft:pig"), None);
    }
}
