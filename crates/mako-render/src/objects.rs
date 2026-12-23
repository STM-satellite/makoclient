use std::f32::consts::PI;

use glam::{Mat3, Mat4, Vec3};
use mako_assets::MobTexture;

use crate::daylight::Lamp;
use crate::entities::{
    Armour, EntityMesh, FrameContent, HeadItem, HeldItem, Layer, MAP_PIXELS, head_item_matrix,
    sheet_uv,
};
use crate::mob_model::{cube_box, texture_origin};
use crate::mob_parts::{ARMOR_STAND, BOAT, MINECART, Part};
use crate::player_model::{
    ARMOUR_SLOTS, Joint, PartKind, PlayerPose, display_matrix, hand_matrix, root_matrix,
};
use mako_physics::{copy_offsets, orb_color, stack_copies};
use mako_world::SkinModel;

const HURT_TINT: f32 = 0.3;
const ITEM_LIFT: f32 = 0.25;
const FLAT_ITEM_SIZE: f32 = 0.5;
const BLOCK_ITEM_SIZE: f32 = 0.25;
const RESTING_LIFT: f32 = 0.02;
const ORB_SIZE: f32 = 0.3;
const ORB_LIFT: f32 = 0.1;
const LEASH_SEGMENTS: usize = 24;
const LINE_SEGMENTS: usize = 16;
const ARROW_SCALE: f32 = 0.05625;
const GUARDIAN_BEAM_RADIUS: f32 = 0.282;
const GUARDIAN_BEAM_TILES: f32 = 2.5;
const GUARDIAN_BEAM_SEGMENTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintingArt {
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
}

const fn art(width: u32, height: u32, x: u32, y: u32) -> PaintingArt {
    PaintingArt {
        width,
        height,
        x,
        y,
    }
}

pub const PAINTING_ART: [PaintingArt; 26] = [
    art(16, 16, 0, 0),
    art(16, 16, 16, 0),
    art(16, 16, 32, 0),
    art(16, 16, 48, 0),
    art(16, 16, 64, 0),
    art(16, 16, 80, 0),
    art(16, 16, 96, 0),
    art(32, 16, 0, 32),
    art(32, 16, 32, 32),
    art(32, 16, 64, 32),
    art(32, 16, 96, 32),
    art(32, 16, 128, 32),
    art(16, 32, 0, 64),
    art(16, 32, 16, 64),
    art(32, 32, 0, 128),
    art(32, 32, 32, 128),
    art(32, 32, 64, 128),
    art(32, 32, 96, 128),
    art(32, 32, 128, 128),
    art(32, 32, 160, 128),
    art(64, 32, 0, 96),
    art(64, 64, 0, 192),
    art(64, 64, 64, 192),
    art(64, 64, 128, 192),
    art(64, 48, 192, 64),
    art(64, 48, 192, 112),
];

const PAINTING_BACK: (f32, f32) = (200.0, 8.0);
const PAINTING_HALF_DEPTH: f32 = 1.0 / 32.0;
const HANGING_OFFSET: f32 = 0.46875;
const FRAME_BAR: f32 = 1.0 / 16.0;
const FRAME_SIZE: f32 = 0.75;
const MAP_FRAME_BACK: f32 = 14.0 / 16.0;

pub fn facing(direction: u8) -> Vec3 {
    match direction & 3 {
        0 => Vec3::Z,
        1 => Vec3::NEG_X,
        2 => Vec3::NEG_Z,
        _ => Vec3::X,
    }
}

pub fn xp_icon(count: i16) -> u8 {
    match count {
        2477.. => 10,
        1237..=2476 => 9,
        617..=1236 => 8,
        307..=616 => 7,
        149..=306 => 6,
        73..=148 => 5,
        37..=72 => 4,
        17..=36 => 3,
        7..=16 => 2,
        3..=6 => 1,
        _ => 0,
    }
}

pub fn tnt_swell(fuse: f32) -> f32 {
    let f = (1.0 - (fuse + 1.0) / 100.0).clamp(0.0, 1.0);
    1.0 + f * f * f * f * 0.3
}

pub fn tnt_flash(fuse: f32) -> f32 {
    if (fuse / 5.0).floor() as i32 % 2 != 0 {
        return 0.0;
    }
    ((1.0 - (fuse + 1.0) / 100.0) * 0.8).clamp(0.0, 1.0)
}

pub fn painting_center(block: Vec3, art: &PaintingArt, direction: u8) -> Vec3 {
    let f = facing(direction);
    let r = (-f).cross(Vec3::Y);
    let lateral = if art.width.is_multiple_of(32) {
        0.5
    } else {
        0.0
    };
    let lift = if art.height.is_multiple_of(32) {
        0.5
    } else {
        0.0
    };
    block + Vec3::splat(0.5) - f * HANGING_OFFSET + r * lateral + Vec3::Y * lift
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInstance {
    pub position: Vec3,
    pub yaw: f32,
    pub pose: [[f32; 3]; 6],
    pub small: bool,
    pub arms: bool,
    pub base: bool,
    pub visible: bool,
    pub armour: [Option<Armour>; ARMOUR_SLOTS],
    pub hurt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CartTilt {
    pub yaw: f32,
    pub pitch: f32,
    pub wobble: f32,
}

pub fn wobble_degrees(hit: f32, damage: f32, direction: i32) -> f32 {
    if hit <= 0.0 {
        return 0.0;
    }
    hit.sin() * hit * damage.max(0.0) / 10.0 * direction.signum() as f32
}

pub fn arrow_direction(yaw: f32, pitch: f32) -> Vec3 {
    let (sy, cy) = yaw.to_radians().sin_cos();
    let (sp, cp) = pitch.to_radians().sin_cos();
    Vec3::new(sy * cp, sp, cy * cp)
}

pub fn leash_points(from: Vec3, to: Vec3, segments: usize) -> impl Iterator<Item = Vec3> {
    let sag = 0.15 + from.distance(to) * 0.04;
    (0..=segments).map(move |i| {
        let t = i as f32 / segments as f32;
        let hang = 1.0 - (2.0 * t - 1.0) * (2.0 * t - 1.0);
        from.lerp(to, t) - Vec3::Y * (hang * sag)
    })
}

fn radians(angles: [f32; 3]) -> Vec3 {
    Vec3::from(angles) * (PI / 180.0)
}

/// The least block light on an experience orb, which glows a little.
const ORB_LIGHT: u8 = 8;
const FIRE_WIDTH: f32 = 1.4;
const FIRE_HALF_WIDTH: f32 = 0.5;
const FIRE_HEIGHT: f32 = 1.4;
const FIRE_STEP: f32 = 0.45;
const FIRE_TAPER: f32 = 0.9;
const FIRE_NEAR: f32 = 0.3;
const FIRE_NEAR_STEP: f32 = 0.02;
const FIRE_DEPTH_STEP: f32 = 0.03;
const FIRE_FRAMES: u64 = 32;
const FIRE_CELL: f32 = 16.0;
const MAX_FIRE_LAYERS: usize = 64;

impl EntityMesh {
    #[allow(clippy::too_many_arguments)]
    fn front_quad(
        &mut self,
        center: Vec3,
        r: Vec3,
        u: Vec3,
        half: (f32, f32),
        origin: (u32, u32),
        rect: [f32; 4],
        color: [f32; 4],
        extra: [f32; 2],
    ) {
        self.shaded_front_quad(center, r, u, half, origin, rect, (color, 1.0), extra);
    }

    #[allow(clippy::too_many_arguments)]
    fn shaded_front_quad(
        &mut self,
        center: Vec3,
        r: Vec3,
        u: Vec3,
        half: (f32, f32),
        origin: (u32, u32),
        rect: [f32; 4],
        paint: ([f32; 4], f32),
        extra: [f32; 2],
    ) {
        let (hr, hu) = (r * half.0, u * half.1);
        let corners = [
            center + hr - hu,
            center - hr - hu,
            center - hr + hu,
            center + hr + hu,
        ];
        let [u0, v0, u1, v1] = rect;
        let uv = [
            sheet_uv(origin, u1, v1),
            sheet_uv(origin, u0, v1),
            sheet_uv(origin, u0, v0),
            sheet_uv(origin, u1, v0),
        ];
        self.shaded_quad(Layer::Model, corners, uv, paint, extra);
    }

    #[allow(clippy::too_many_arguments)]
    fn oriented_box(
        &mut self,
        center: Vec3,
        r: Vec3,
        u: Vec3,
        f: Vec3,
        half: Vec3,
        origin: (u32, u32),
        spot: (f32, f32),
        color: [f32; 4],
        extra: [f32; 2],
    ) {
        let rect = [spot.0, spot.1, spot.0 + 1.0, spot.1 + 1.0];
        let lamp = self.lamp_rgb();
        let tint = |shade: f32| {
            let lit = [
                color[0] * shade * lamp[0],
                color[1] * shade * lamp[1],
                color[2] * shade * lamp[2],
                color[3],
            ];
            (lit, shade)
        };
        self.shaded_front_quad(
            center + f * half.z,
            r,
            u,
            (half.x, half.y),
            origin,
            rect,
            tint(0.8),
            extra,
        );
        self.shaded_front_quad(
            center - f * half.z,
            -r,
            u,
            (half.x, half.y),
            origin,
            rect,
            tint(0.8),
            extra,
        );
        self.shaded_front_quad(
            center + r * half.x,
            -f,
            u,
            (half.z, half.y),
            origin,
            rect,
            tint(0.6),
            extra,
        );
        self.shaded_front_quad(
            center - r * half.x,
            f,
            u,
            (half.z, half.y),
            origin,
            rect,
            tint(0.6),
            extra,
        );
        self.shaded_front_quad(
            center + u * half.y,
            r,
            -f,
            (half.x, half.z),
            origin,
            rect,
            tint(1.0),
            extra,
        );
        self.shaded_front_quad(
            center - u * half.y,
            r,
            f,
            (half.x, half.z),
            origin,
            rect,
            tint(0.5),
            extra,
        );
    }

    pub fn painting(&mut self, block: Vec3, motive: u8, direction: u8, lamp: impl Into<Lamp>) {
        let lamp = lamp.into();
        let Some(art) = PAINTING_ART.get(usize::from(motive)) else {
            return;
        };
        let f = facing(direction);
        let r = (-f).cross(Vec3::Y);
        let center = painting_center(block, art, direction);
        let (w, h) = (art.width as f32 / 16.0, art.height as f32 / 16.0);
        let sheet = texture_origin(MobTexture::Paintings);
        let paint = [
            art.x as f32,
            art.y as f32,
            (art.x + art.width) as f32,
            (art.y + art.height) as f32,
        ];
        let before = self.lamp();
        self.set_lamp(lamp);
        let color = [lamp.rgb[0], lamp.rgb[1], lamp.rgb[2], 1.0];
        self.front_quad(
            center + f * (PAINTING_HALF_DEPTH + 0.002),
            r,
            Vec3::Y,
            (w / 2.0, h / 2.0),
            sheet,
            paint,
            color,
            [1.0, 0.0],
        );
        self.oriented_box(
            center,
            r,
            Vec3::Y,
            f,
            Vec3::new(w / 2.0, h / 2.0, PAINTING_HALF_DEPTH),
            sheet,
            PAINTING_BACK,
            [1.0; 4],
            [1.0, 0.0],
        );
        self.set_lamp(before);
    }

    pub fn item_frame(
        &mut self,
        block: Vec3,
        direction: u8,
        content: FrameContent<'_>,
        rotation: u8,
        lamp: impl Into<Lamp>,
    ) {
        let lamp = lamp.into();
        let f = facing(direction);
        let r = (-f).cross(Vec3::Y);
        let center = block + Vec3::splat(0.5) - f * HANGING_OFFSET;
        let before = self.lamp();
        self.set_lamp(lamp);
        let planks = texture_origin(MobTexture::Planks);
        let back = texture_origin(MobTexture::ItemFrameBack);
        let framed_map = matches!(content, FrameContent::Map(_));
        let (half, back_half, back_rect, back_lift, bar_lift) = if framed_map {
            (
                0.5,
                MAP_FRAME_BACK / 2.0,
                [1.0, 1.0, 15.0, 15.0],
                PAINTING_HALF_DEPTH * 0.95,
                0.0,
            )
        } else {
            (
                FRAME_SIZE / 2.0,
                FRAME_SIZE / 2.0,
                [0.0, 0.0, 16.0, 16.0],
                PAINTING_HALF_DEPTH * 0.5,
                PAINTING_HALF_DEPTH,
            )
        };
        self.front_quad(
            center + f * back_lift,
            r,
            Vec3::Y,
            (back_half, back_half),
            back,
            back_rect,
            [lamp.rgb[0], lamp.rgb[1], lamp.rgb[2], 1.0],
            [1.0, 0.0],
        );
        let depth = Vec3::new(0.0, 0.0, PAINTING_HALF_DEPTH);
        let bars: [(Vec3, (f32, f32)); 4] = [
            (Vec3::Y * (half - FRAME_BAR / 2.0), (half, FRAME_BAR / 2.0)),
            (
                Vec3::NEG_Y * (half - FRAME_BAR / 2.0),
                (half, FRAME_BAR / 2.0),
            ),
            (Vec3::X * (half - FRAME_BAR / 2.0), (FRAME_BAR / 2.0, half)),
            (
                Vec3::NEG_X * (half - FRAME_BAR / 2.0),
                (FRAME_BAR / 2.0, half),
            ),
        ];
        for (offset, size) in bars {
            let c = center + r * offset.x + Vec3::Y * offset.y + f * bar_lift;
            self.oriented_box(
                c,
                r,
                Vec3::Y,
                f,
                Vec3::new(size.0, size.1, depth.z),
                planks,
                (4.0, 4.0),
                [1.0; 4],
                [1.0, 0.0],
            );
        }
        self.set_lamp(before);
        match content {
            FrameContent::Map(Some(map)) => {
                let turn = Mat4::from_rotation_z(-f32::from(rotation & 3) * PI / 2.0);
                let basis = Mat4::from_cols(
                    r.extend(0.0),
                    Vec3::Y.extend(0.0),
                    f.extend(0.0),
                    (center + f * 0.05).extend(1.0),
                );
                let size = MAP_PIXELS as f32;
                let m = basis
                    * turn
                    * Mat4::from_scale(Vec3::splat(1.0 / size))
                    * Mat4::from_translation(Vec3::new(-size / 2.0, -size / 2.0, 0.0));
                self.framed_map_card(m, map, lamp);
            }
            FrameContent::Item(held) => {
                let spin = Mat4::from_rotation_z(-(f32::from(rotation & 7)) * PI / 4.0);
                let basis = Mat4::from_cols(
                    r.extend(0.0),
                    Vec3::Y.extend(0.0),
                    f.extend(0.0),
                    (center + f * 0.07).extend(1.0),
                );
                let front = if held.model.frame_turned {
                    Mat4::from_rotation_y(PI)
                } else {
                    Mat4::IDENTITY
                };
                let m = basis
                    * spin
                    * front
                    * Mat4::from_scale(Vec3::splat(0.5))
                    * Mat4::from_translation(Vec3::splat(-0.5));
                self.held_lit(m, held, lamp, 0.0);
            }
            FrameContent::Map(None) | FrameContent::Empty => {}
        }
    }

    pub fn xp_orb(
        &mut self,
        center: Vec3,
        count: i16,
        age: f32,
        right: Vec3,
        up: Vec3,
        lamp: impl Into<Lamp>,
    ) {
        let lamp = lamp.into();
        let icon = u32::from(xp_icon(count));
        let (col, row) = (icon % 4, icon / 4);
        let origin = texture_origin(MobTexture::ExperienceOrb);
        let rect = [
            (col * 16) as f32,
            (row * 16) as f32,
            (col * 16 + 16) as f32,
            (row * 16 + 16) as f32,
        ];
        let glow = Lamp {
            rgb: lamp.rgb.map(|c| c.max(0.75)),
            block: lamp.block.max(ORB_LIGHT),
            ..lamp
        };
        let [red, green, blue] = orb_color(age).map(|channel| f32::from(channel) / 255.0);
        let lit = [
            red * glow.rgb[0],
            green * glow.rgb[1],
            blue * glow.rgb[2],
            1.0,
        ];
        let before = self.replace_baked(Some(glow));
        self.front_quad(
            center + Vec3::Y * (ORB_LIFT + ORB_SIZE * 0.25),
            right,
            up,
            (ORB_SIZE / 2.0, ORB_SIZE / 2.0),
            origin,
            rect,
            lit,
            [1.0, 0.0],
        );
        self.replace_baked(before);
    }

    pub fn block_cube(
        &mut self,
        base: Vec3,
        held: &HeldItem<'_>,
        scale: f32,
        lamp: impl Into<Lamp>,
        flash: f32,
    ) {
        let lamp = lamp.into();
        let m = Mat4::from_translation(base + Vec3::Y * (scale / 2.0))
            * Mat4::from_scale(Vec3::splat(scale))
            * Mat4::from_translation(Vec3::splat(-0.5));
        self.held_lit(m, held, lamp, -flash);
    }

    pub fn item_entity(
        &mut self,
        base: Vec3,
        spin: f32,
        bob: f32,
        count: u8,
        held: &HeldItem<'_>,
        lamp: impl Into<Lamp>,
    ) {
        let lamp = lamp.into();
        let flat = !held.model.block;
        let size = if flat {
            FLAT_ITEM_SIZE
        } else {
            BLOCK_ITEM_SIZE
        };
        let copies = stack_copies(count);
        let offsets = copy_offsets(copies, flat);
        let turned = Mat4::from_translation(base + Vec3::Y * (ITEM_LIFT + bob))
            * Mat4::from_rotation_y(spin);
        for offset in offsets.iter().take(copies) {
            let m = turned
                * Mat4::from_translation(Vec3::from(*offset))
                * Mat4::from_scale(Vec3::splat(size))
                * Mat4::from_translation(Vec3::splat(-0.5));
            self.held_lit(m, held, lamp, 0.0);
        }
    }

    pub fn item_entity_facing(
        &mut self,
        base: Vec3,
        bob: f32,
        held: &HeldItem<'_>,
        basis: (Vec3, Vec3, Vec3),
        lamp: impl Into<Lamp>,
    ) {
        let lamp = lamp.into();
        let center = base + Vec3::Y * (ITEM_LIFT + bob);
        self.sprite(center, held, FLAT_ITEM_SIZE, basis, lamp);
    }

    pub fn item_entity_resting(
        &mut self,
        base: Vec3,
        yaw: f32,
        count: u8,
        held: &HeldItem<'_>,
        lamp: impl Into<Lamp>,
    ) {
        let lamp = lamp.into();
        let flat = !held.model.block;
        let copies = stack_copies(count);
        let offsets = copy_offsets(copies, flat);
        if flat {
            let lowest = offsets
                .iter()
                .take(copies)
                .map(|o| o[2])
                .fold(0.0_f32, f32::min);
            let lying = Mat4::from_translation(base + Vec3::Y * (RESTING_LIFT - lowest))
                * Mat4::from_rotation_y(yaw)
                * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
            for offset in offsets.iter().take(copies) {
                let m = lying
                    * Mat4::from_translation(Vec3::from(*offset))
                    * Mat4::from_scale(Vec3::splat(FLAT_ITEM_SIZE))
                    * Mat4::from_translation(Vec3::splat(-0.5));
                self.held_lit(m, held, lamp, 0.0);
            }
        } else {
            let bottom = held
                .model
                .quads
                .iter()
                .flat_map(|quad| quad.corners)
                .map(|corner| corner[1])
                .fold(f32::INFINITY, f32::min);
            let bottom = if bottom.is_finite() { bottom } else { 0.0 };
            let lift = (0.5 - bottom) * BLOCK_ITEM_SIZE;
            let sitting =
                Mat4::from_translation(base + Vec3::Y * lift) * Mat4::from_rotation_y(yaw);
            for offset in offsets.iter().take(copies) {
                let [x, y, z] = *offset;
                let m = sitting
                    * Mat4::from_translation(Vec3::new(x, y.abs(), z))
                    * Mat4::from_scale(Vec3::splat(BLOCK_ITEM_SIZE))
                    * Mat4::from_translation(Vec3::splat(-0.5));
                self.held_lit(m, held, lamp, 0.0);
            }
        }
    }

    pub fn ribbon(&mut self, a: Vec3, b: Vec3, half: f32, toward: Vec3, color: [f32; 4]) {
        let side = (b - a).cross(toward).normalize_or_zero() * half;
        let corners = [a - side, a + side, b + side, b - side];
        let uv = [[0.0; 2]; 4];
        self.quad(Layer::Model, corners, uv, color, [0.0, 0.0]);
        self.quad(
            Layer::Model,
            [corners[3], corners[2], corners[1], corners[0]],
            uv,
            color,
            [0.0, 0.0],
        );
    }

    pub fn leash(&mut self, from: Vec3, to: Vec3, toward: Vec3, lamp: impl Into<Lamp>) {
        let lamp = lamp.into();
        let points: Vec<Vec3> = leash_points(from, to, LEASH_SEGMENTS).collect();
        let before = self.replace_baked(Some(lamp));
        for (i, pair) in points.windows(2).enumerate() {
            let shade = if i % 2 == 0 { 1.0 } else { 0.7 };
            let color = [
                0.5 * shade * lamp.rgb[0],
                0.4 * shade * lamp.rgb[1],
                0.3 * shade * lamp.rgb[2],
                1.0,
            ];
            self.ribbon(pair[0], pair[1], 0.012, toward, color);
        }
        self.replace_baked(before);
    }

    pub fn fishing_line(&mut self, from: Vec3, to: Vec3, toward: Vec3) {
        let points: Vec<Vec3> = leash_points(from, to, LINE_SEGMENTS).collect();
        let before = self.replace_baked(Some(Lamp::FULL));
        for pair in points.windows(2) {
            self.ribbon(pair[0], pair[1], 0.006, toward, [0.0, 0.0, 0.0, 1.0]);
        }
        self.replace_baked(before);
    }

    pub fn guardian_beam(&mut self, from: Vec3, to: Vec3, progress: f32, time: f32) {
        let axis = to - from;
        let length = axis.length();
        if length < 1e-3 || !length.is_finite() {
            return;
        }
        let f = axis / length;
        let seed = if f.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
        let side = f.cross(seed).normalize_or_zero();
        let up = side.cross(f).normalize_or_zero();
        let strength = progress.clamp(0.0, 1.0);
        let heat = strength * strength;
        let color = [
            (64.0 + heat * 191.0) / 255.0,
            (32.0 + heat * 191.0) / 255.0,
            (128.0 - heat * 64.0) / 255.0,
            1.0,
        ];
        let origin = texture_origin(MobTexture::GuardianBeam);
        let spin = time * 0.05 * -1.5;
        let corner = |step: usize| {
            let angle =
                spin + std::f32::consts::FRAC_PI_4 + step as f32 * std::f32::consts::FRAC_PI_2;
            (side * angle.cos() + up * angle.sin()) * GUARDIAN_BEAM_RADIUS
        };
        let scroll = (time * 0.5).fract();
        let tiles = length * GUARDIAN_BEAM_TILES;
        let segments = tiles.ceil() as usize + 1;
        let before = self.replace_baked(Some(Lamp::FULL));
        for index in 0..segments.min(GUARDIAN_BEAM_SEGMENTS) {
            let start = (index as f32 - scroll).max(0.0);
            let end = (index as f32 + 1.0 - scroll).min(tiles);
            if end <= start {
                continue;
            }
            let v0 = (start - (index as f32 - scroll)) * 32.0;
            let v1 = v0 + (end - start) * 32.0;
            let a = from + f * (start / GUARDIAN_BEAM_TILES);
            let b = from + f * (end / GUARDIAN_BEAM_TILES);
            for step in 0..4 {
                let (c0, c1) = (corner(step), corner(step + 1));
                let uv = [
                    sheet_uv(origin, 0.0, v0),
                    sheet_uv(origin, 32.0, v0),
                    sheet_uv(origin, 32.0, v1),
                    sheet_uv(origin, 0.0, v1),
                ];
                let corners = [a + c0, a + c1, b + c1, b + c0];
                self.quad(Layer::Model, corners, uv, color, [1.0, 0.0]);
                self.quad(
                    Layer::Model,
                    [corners[3], corners[2], corners[1], corners[0]],
                    [uv[3], uv[2], uv[1], uv[0]],
                    color,
                    [1.0, 0.0],
                );
            }
        }
        self.replace_baked(before);
    }

    pub fn leash_knot(&mut self, center: Vec3, lamp: impl Into<Lamp>) {
        let lamp = lamp.into();
        let origin = texture_origin(MobTexture::LeashKnot);
        let m = Mat4::from_translation(center + Vec3::Y * 0.25)
            * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0));
        let cube = crate::mob_parts::c([0.0, 0.0], [-3.0, -8.0, -3.0], [6.0, 8.0, 6.0]);
        let color = [lamp.rgb[0], lamp.rgb[1], lamp.rgb[2], 1.0];
        let before = self.replace_baked(Some(lamp));
        self.skin_box(
            &cube_box(&cube),
            m,
            Mat3::IDENTITY,
            origin,
            color,
            [1.0, 0.0],
        );
        self.replace_baked(before);
    }

    pub fn arrow(&mut self, center: Vec3, direction: Vec3, lamp: impl Into<Lamp>) {
        let lamp = lamp.into();
        let f = direction.normalize_or_zero();
        if f == Vec3::ZERO {
            return;
        }
        let seed = if f.y.abs() > 0.99 { Vec3::X } else { Vec3::Y };
        let side = f.cross(seed).normalize_or_zero();
        let up = side.cross(f).normalize_or_zero();
        let origin = texture_origin(MobTexture::Arrow);
        let color = [lamp.rgb[0], lamp.rgb[1], lamp.rgb[2], 1.0];
        let half = ARROW_SCALE * 8.0;
        let thick = ARROW_SCALE * 2.0;
        let before = self.replace_baked(Some(lamp));
        for (r, u) in [(f, up), (f, side)] {
            for flip in [1.0, -1.0] {
                self.front_quad(
                    center,
                    r * flip,
                    u,
                    (half, thick),
                    origin,
                    [0.0, 0.0, 16.0, 5.0],
                    color,
                    [1.0, 0.0],
                );
            }
        }
        let cap = ARROW_SCALE * 2.5;
        for dir in [f, -f] {
            for (r, u) in [(up, side), (side, up)] {
                self.front_quad(
                    center + dir * half,
                    r * dir.dot(f),
                    u,
                    (cap, cap),
                    origin,
                    [0.0, 5.0, 5.0, 10.0],
                    color,
                    [1.0, 0.0],
                );
            }
        }
        self.replace_baked(before);
    }

    pub fn sprite(
        &mut self,
        center: Vec3,
        held: &HeldItem<'_>,
        size: f32,
        basis: (Vec3, Vec3, Vec3),
        lamp: impl Into<Lamp>,
    ) {
        let lamp = lamp.into();
        let (right, up, toward) = basis;
        let m = Mat4::from_cols(
            right.extend(0.0),
            up.extend(0.0),
            toward.extend(0.0),
            center.extend(1.0),
        ) * Mat4::from_scale(Vec3::splat(size))
            * Mat4::from_translation(Vec3::splat(-0.5));
        self.held_lit(m, held, lamp, 0.0);
    }

    pub fn wither_skull(
        &mut self,
        center: Vec3,
        yaw: f32,
        pitch: f32,
        blue: bool,
        lamp: impl Into<Lamp>,
    ) {
        let lamp = lamp.into();
        let texture = if blue {
            MobTexture::WitherInvulnerable
        } else {
            MobTexture::WitherSkeleton
        };
        let origin = texture_origin(texture);
        let m = Mat4::from_translation(center)
            * Mat4::from_rotation_y((180.0 - yaw).to_radians())
            * Mat4::from_rotation_x(pitch.to_radians())
            * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0));
        let cube = crate::mob_parts::c([0.0, 0.0], [-4.0, -4.0, -4.0], [8.0, 8.0, 8.0]);
        let color = [lamp.rgb[0], lamp.rgb[1], lamp.rgb[2], 1.0];
        let before = self.replace_baked(Some(lamp));
        self.skin_box(
            &cube_box(&cube),
            m,
            Mat3::IDENTITY,
            origin,
            color,
            [1.0, 0.0],
        );
        self.replace_baked(before);
    }

    pub fn bobber(&mut self, center: Vec3, right: Vec3, up: Vec3, lamp: impl Into<Lamp>) {
        let lamp = lamp.into();
        let size = 0.1;
        let red = [
            0.85 * lamp.rgb[0],
            0.1 * lamp.rgb[1],
            0.1 * lamp.rgb[2],
            1.0,
        ];
        let white = [lamp.rgb[0], lamp.rgb[1], lamp.rgb[2], 1.0];
        let before = self.replace_baked(Some(lamp));
        for (offset, color) in [(up * size * 0.5, red), (-up * size * 0.5, white)] {
            let c = center + offset;
            let corners = [
                c + right * size - up * size * 0.5,
                c - right * size - up * size * 0.5,
                c - right * size + up * size * 0.5,
                c + right * size + up * size * 0.5,
            ];
            self.quad(Layer::Model, corners, [[0.0; 2]; 4], color, [0.0, 0.0]);
        }
        self.replace_baked(before);
    }

    pub fn boat(
        &mut self,
        position: Vec3,
        yaw: f32,
        wobble: f32,
        lamp: impl Into<Lamp>,
        hurt: bool,
    ) {
        let lamp = lamp.into();
        let root = Mat4::from_translation(position + Vec3::Y * 0.25)
            * Mat4::from_rotation_y((180.0 - yaw).to_radians())
            * Mat4::from_rotation_x(wobble.to_radians())
            * Mat4::from_scale(Vec3::new(-0.75, -0.75, 0.75));
        self.cart_parts(&BOAT, root, MobTexture::Boat, lamp, hurt);
    }

    pub fn minecart(
        &mut self,
        position: Vec3,
        tilt: CartTilt,
        content: Option<&HeldItem<'_>>,
        lamp: impl Into<Lamp>,
        hurt: bool,
    ) {
        let lamp = lamp.into();
        let CartTilt { yaw, pitch, wobble } = tilt;
        let lean =
            Mat4::from_rotation_z(-pitch.to_radians()) * Mat4::from_rotation_x(wobble.to_radians());
        let root = Mat4::from_translation(position + Vec3::Y * 0.375)
            * Mat4::from_rotation_y((180.0 - yaw).to_radians())
            * lean
            * Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0));
        self.cart_parts(&MINECART, root, MobTexture::Minecart, lamp, hurt);
        if let Some(held) = content {
            let m = Mat4::from_translation(position + Vec3::Y * 0.375)
                * Mat4::from_rotation_y((180.0 - yaw).to_radians())
                * lean
                * Mat4::from_translation(Vec3::Y * 0.125)
                * Mat4::from_scale(Vec3::splat(0.75))
                * Mat4::from_translation(Vec3::splat(-0.5));
            self.held_lit(m, held, lamp, 0.0);
        }
    }

    fn cart_parts(
        &mut self,
        parts: &[Part],
        root: Mat4,
        texture: MobTexture,
        lamp: Lamp,
        hurt: bool,
    ) {
        let origin = texture_origin(texture);
        let extra = [1.0, if hurt { HURT_TINT } else { 0.0 }];
        let color = [lamp.rgb[0], lamp.rgb[1], lamp.rgb[2], 1.0];
        let before = self.replace_baked(Some(lamp));
        for part in parts {
            let joint = Joint {
                pivot: Vec3::from(part.pivot),
                angles: Vec3::from(part.angles),
            };
            let m = root * joint.matrix();
            for cube in part.cubes {
                self.skin_box(&cube_box(cube), m, Mat3::IDENTITY, origin, color, extra);
            }
        }
        self.replace_baked(before);
    }

    pub fn armor_stand(
        &mut self,
        stand: &StandInstance,
        held: Option<&HeldItem<'_>>,
        crown: Option<&HeadItem<'_>>,
        lamp: impl Into<Lamp>,
    ) {
        let lamp = lamp.into();
        let scale = if stand.small { 0.5 } else { 1.0 };
        let base = root_matrix(stand.position, stand.yaw, false);
        let root = Mat4::from_translation(stand.position)
            * Mat4::from_scale(Vec3::splat(scale))
            * Mat4::from_translation(-stand.position)
            * base;
        let angles = stand.pose.map(radians);
        let mut joints = [Joint {
            pivot: Vec3::ZERO,
            angles: Vec3::ZERO,
        }; 10];
        for (joint, part) in joints.iter_mut().zip(&ARMOR_STAND) {
            joint.pivot = Vec3::from(part.pivot);
        }
        joints[0].angles = angles[0];
        joints[1].angles = angles[1];
        joints[2].angles = angles[3];
        joints[3].angles = angles[2];
        joints[4].angles = angles[5];
        joints[5].angles = angles[4];
        for joint in &mut joints[6..9] {
            joint.angles = angles[1];
        }
        let origin = texture_origin(MobTexture::ArmorStand);
        let extra = [1.0, if stand.hurt { HURT_TINT } else { 0.0 }];
        let color = [lamp.rgb[0], lamp.rgb[1], lamp.rgb[2], 1.0];
        let before = self.replace_baked(Some(lamp));
        for (i, (part, joint)) in ARMOR_STAND.iter().zip(&joints).enumerate() {
            if !stand.visible || (i == 9 && !stand.base) || ((i == 2 || i == 3) && !stand.arms) {
                continue;
            }
            let m = root * joint.matrix();
            for cube in part.cubes {
                self.skin_box(&cube_box(cube), m, Mat3::IDENTITY, origin, color, extra);
            }
        }
        self.replace_baked(before);
        let mut skeleton = PlayerPose::default().skeleton(SkinModel::Classic);
        let order = [0usize, 1, 3, 2, 5, 4];
        for (slot, joint) in skeleton.joints.iter_mut().enumerate() {
            joint.angles = angles[order[slot]];
        }
        self.set_lamp(lamp);
        self.armour_set(
            &stand.armour,
            |part| skeleton.joint(part).matrix(),
            root,
            Mat3::IDENTITY,
            extra[1],
        );
        if let Some(held) = held {
            let hand = hand_matrix(root, &skeleton);
            self.held_item(
                hand * display_matrix(&held.model.third_person),
                held,
                Mat3::IDENTITY,
                extra[1],
            );
        }
        if let Some(crown) = crown {
            let head = root * skeleton.joint(PartKind::Head).matrix();
            self.held_item(
                head * head_item_matrix(crown),
                &crown.held,
                Mat3::IDENTITY,
                extra[1],
            );
        }
        self.set_lamp([1.0; 3]);
    }

    pub fn fire(
        &mut self,
        base: Vec3,
        width: f32,
        height: f32,
        right: Vec3,
        toward_camera: Vec3,
        tick: u64,
    ) {
        let scale = width * FIRE_WIDTH;
        if scale <= 0.0 {
            return;
        }
        let toward = Vec3::new(toward_camera.x, 0.0, toward_camera.z).normalize_or_zero();
        let tall = height / scale;
        let near = FIRE_NEAR - FIRE_NEAR_STEP * tall.floor();
        let mut half = FIRE_HALF_WIDTH;
        let mut layer = 0;
        let before = self.replace_baked(Some(Lamp::FULL));
        while (layer as f32) * FIRE_STEP < tall && layer < MAX_FIRE_LAYERS {
            let (texture, frame) = if layer % 2 == 0 {
                (MobTexture::FireLow, (tick + FIRE_FRAMES / 2) % FIRE_FRAMES)
            } else {
                (MobTexture::FireHigh, tick % FIRE_FRAMES)
            };
            let top = frame as f32 * FIRE_CELL;
            let (u0, u1) = if (layer / 2) % 2 == 0 {
                (0.0, FIRE_CELL)
            } else {
                (FIRE_CELL, 0.0)
            };
            let center = base
                + Vec3::Y * ((layer as f32 * FIRE_STEP + FIRE_HEIGHT / 2.0) * scale)
                + toward * ((near - FIRE_DEPTH_STEP * layer as f32) * scale);
            self.front_quad(
                center,
                right,
                Vec3::Y,
                (half * scale, FIRE_HEIGHT / 2.0 * scale),
                texture_origin(texture),
                [u0, top, u1, top + FIRE_CELL],
                [1.0; 4],
                [1.0, 0.0],
            );
            half *= FIRE_TAPER;
            layer += 1;
        }
        self.replace_baked(before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::{MapCard, MapCardIcon};

    #[test]
    fn xp_icons_follow_the_value_steps() {
        assert_eq!(xp_icon(1), 0);
        assert_eq!(xp_icon(3), 1);
        assert_eq!(xp_icon(17), 3);
        assert_eq!(xp_icon(148), 5);
        assert_eq!(xp_icon(2477), 10);
        assert_eq!(xp_icon(32000), 10);
    }

    fn unit_model(block: bool) -> mako_assets::HeldModel {
        let face = |z: f32| mako_assets::HeldQuad {
            corners: [[0.0, 1.0, z], [1.0, 1.0, z], [1.0, 0.0, z], [0.0, 0.0, z]],
            uv: [[0.0, 0.0]; 4],
            normal: [0.0, 0.0, 1.0],
            tint: mako_assets::TINT_NONE,
        };
        mako_assets::HeldModel {
            quads: if block {
                vec![face(0.0), face(1.0)]
            } else {
                vec![face(0.5), face(0.5)]
            },
            block,
            frame_turned: false,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        }
    }

    fn extent(mesh: &EntityMesh) -> (Vec3, Vec3) {
        mesh.positions().fold(
            (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
            |(low, high), p| (low.min(p), high.max(p)),
        )
    }

    fn drawn(model: &mako_assets::HeldModel, spin: f32, bob: f32, count: u8) -> EntityMesh {
        let held = HeldItem {
            model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut mesh = EntityMesh::default();
        mesh.item_entity(Vec3::ZERO, spin, bob, count, &held, [1.0; 3]);
        mesh
    }

    fn resting(model: &mako_assets::HeldModel, count: u8) -> EntityMesh {
        let held = HeldItem {
            model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut mesh = EntityMesh::default();
        mesh.item_entity_resting(Vec3::ZERO, 0.7, count, &held, [1.0; 3]);
        mesh
    }

    #[test]
    fn a_resting_flat_item_lies_on_the_ground() {
        for count in [1, 64] {
            let (low, high) = extent(&resting(&unit_model(false), count));
            assert!(low.y >= 0.0 && low.y < 0.05, "{count}: {low}");
            assert!(high.y - low.y < 0.2, "{count}: {low} {high}");
            assert!(high.x - low.x > 0.4, "{count}: {low} {high}");
        }
    }

    #[test]
    fn a_resting_block_sits_on_the_ground() {
        for count in [1, 64] {
            let (low, _) = extent(&resting(&unit_model(true), count));
            assert!(low.y.abs() < 1e-4, "{count}: {low}");
        }
    }

    #[test]
    fn a_resting_block_model_lands_on_its_lowest_point() {
        for shift in [0.5, -0.875] {
            let mut model = unit_model(true);
            for quad in &mut model.quads {
                for corner in &mut quad.corners {
                    corner[1] += shift;
                }
            }
            let (low, _) = extent(&resting(&model, 1));
            assert!(low.y.abs() < 1e-4, "{shift}: {low}");
        }
    }

    #[test]
    fn a_facing_item_is_a_half_block_sprite_above_the_ground() {
        let model = unit_model(false);
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[1.0; 4]; 5],
        };
        let mut mesh = EntityMesh::default();
        mesh.item_entity_facing(
            Vec3::ZERO,
            0.1,
            &held,
            (Vec3::X, Vec3::Y, Vec3::Z),
            [1.0; 3],
        );
        let (low, high) = extent(&mesh);
        assert!((high.x - low.x - 0.5).abs() < 1e-5);
        assert!((high.y - low.y - 0.5).abs() < 1e-5);
        assert!(low.y > 0.0);
    }

    #[test]
    fn a_dropped_block_is_a_quarter_wide_and_a_flat_item_half_wide() {
        let (low, high) = extent(&drawn(&unit_model(true), 0.0, 0.0, 1));
        assert!((high.x - low.x - 0.25).abs() < 1e-5);
        assert!((high.y - low.y - 0.25).abs() < 1e-5);
        let (low, high) = extent(&drawn(&unit_model(false), 0.0, 0.0, 1));
        assert!((high.x - low.x - 0.5).abs() < 1e-5);
        assert!((high.y - low.y - 0.5).abs() < 1e-5);
    }

    #[test]
    fn the_bob_lifts_the_item_and_the_spin_turns_it() {
        let flat = unit_model(false);
        let (low, _) = extent(&drawn(&flat, 0.0, 0.0, 1));
        let (raised, _) = extent(&drawn(&flat, 0.0, 0.2, 1));
        assert!(low.y.abs() < 1e-5);
        assert!((raised.y - 0.2).abs() < 1e-5);
        let (_, facing) = extent(&drawn(&flat, 0.0, 0.0, 1));
        let (_, turned) = extent(&drawn(&flat, std::f32::consts::FRAC_PI_2, 0.0, 1));
        assert!(facing.x > 0.2 && turned.x < 0.01);
        assert!(turned.z > 0.2 && facing.z < 0.01);
    }

    #[test]
    fn a_full_flat_stack_is_layered_and_a_full_block_stack_scatters() {
        let flat = drawn(&unit_model(false), 0.0, 0.0, 64);
        assert_eq!(flat.quad_count(), 10);
        let (low, high) = extent(&flat);
        assert!(
            (high.z - low.z - 4.0 * 0.0234375).abs() < 1e-5,
            "{}",
            high.z - low.z
        );
        let block = drawn(&unit_model(true), 0.0, 0.0, 64);
        let (low, high) = extent(&block);
        assert!(high.x - low.x > 0.25);
    }

    #[test]
    fn the_orb_keeps_one_size_for_every_value() {
        let draw = |count: i16, age: f32| {
            let mut mesh = EntityMesh::default();
            mesh.xp_orb(Vec3::ZERO, count, age, Vec3::X, Vec3::Y, [1.0; 3]);
            mesh
        };
        let (low, high) = extent(&draw(1, 0.0));
        let (big_low, big_high) = extent(&draw(2477, 0.0));
        assert!((high.x - low.x - 0.3).abs() < 1e-5);
        assert_eq!(high - low, big_high - big_low);
        assert_eq!(draw(1, 0.0).quad_count(), 1);
    }

    #[test]
    fn tnt_swells_late_and_flashes_every_other_five_ticks() {
        assert!(tnt_swell(80.0) < 1.001);
        assert!(tnt_swell(0.0) > 1.25);
        assert!(tnt_flash(80.0) < 0.2);
        assert!(tnt_flash(9.0) == 0.0);
        assert!(tnt_flash(4.0) > 0.7);
    }

    #[test]
    fn painting_table_has_every_title() {
        assert_eq!(PAINTING_ART.len(), mako_world::PAINTING_TITLES.len());
        for art in PAINTING_ART {
            assert!(art.width % 16 == 0 && art.height % 16 == 0);
            assert!(art.x + art.width <= 256 && art.y + art.height <= 256);
        }
        assert_eq!(PAINTING_ART[25].width, 64);
        assert_eq!(PAINTING_ART[25].height, 48);
    }

    #[test]
    fn wide_paintings_shift_along_the_wall_and_sit_behind_the_block_centre() {
        let kebab = painting_center(Vec3::ZERO, &PAINTING_ART[0], 0);
        assert!((kebab - Vec3::new(0.5, 0.5, 0.03125)).length() < 1e-5);
        let pool = painting_center(Vec3::ZERO, &PAINTING_ART[7], 0);
        assert!((pool.x - 1.0).abs() < 1e-5);
        let big = painting_center(Vec3::ZERO, &PAINTING_ART[21], 2);
        assert!((big.y - 1.0).abs() < 1e-5);
        assert!((big.x - 0.0).abs() < 1e-5);
    }

    #[test]
    fn wobble_decays_with_the_hit_timer_and_follows_the_direction() {
        assert_eq!(wobble_degrees(0.0, 40.0, 1), 0.0);
        let swing = wobble_degrees(5.0, 20.0, 1);
        assert!((swing - 5.0f32.sin() * 5.0 * 2.0).abs() < 1e-5);
        assert_eq!(wobble_degrees(5.0, 20.0, -1), -swing);
        assert_eq!(wobble_degrees(5.0, -3.0, 1), 0.0);
    }

    #[test]
    fn arrows_point_where_yaw_and_pitch_say() {
        let ahead = arrow_direction(0.0, 0.0);
        assert!((ahead - Vec3::Z).length() < 1e-6);
        let east = arrow_direction(90.0, 0.0);
        assert!((east - Vec3::X).length() < 1e-6);
        let up = arrow_direction(0.0, 90.0);
        assert!((up - Vec3::Y).length() < 1e-6);
    }

    #[test]
    fn leashes_sag_between_their_ends() {
        let a = Vec3::new(0.0, 2.0, 0.0);
        let b = Vec3::new(6.0, 2.0, 0.0);
        let points: Vec<_> = leash_points(a, b, 24).collect();
        assert_eq!(points.len(), 25);
        assert_eq!(points[0], a);
        assert_eq!(points[24], b);
        assert!(points[12].y < 2.0 - 0.2);
        let mut mesh = EntityMesh::default();
        mesh.leash(a, b, Vec3::Z, [1.0; 3]);
        assert_eq!(mesh.quad_count(), 48);
        let mut line = EntityMesh::default();
        line.fishing_line(a, b, Vec3::Z);
        assert_eq!(line.quad_count(), 32);
    }

    #[test]
    fn projectiles_and_knots_draw_quads() {
        let lamp = [1.0; 3];
        let mut mesh = EntityMesh::default();
        mesh.arrow(Vec3::ZERO, Vec3::X, lamp);
        assert_eq!(mesh.quad_count(), 8);
        mesh.arrow(Vec3::ZERO, Vec3::ZERO, lamp);
        assert_eq!(mesh.quad_count(), 8);
        mesh.leash_knot(Vec3::ZERO, lamp);
        mesh.wither_skull(Vec3::ZERO, 0.0, 0.0, true, lamp);
        mesh.bobber(Vec3::ZERO, Vec3::X, Vec3::Y, lamp);
        assert_eq!(mesh.quad_count(), 8 + 6 + 6 + 2);
    }

    #[test]
    fn facings_are_unit_horizontal_vectors() {
        for d in 0..4 {
            assert!((facing(d).length() - 1.0).abs() < 1e-6);
            assert_eq!(facing(d).y, 0.0);
        }
        assert_eq!(facing(4), facing(0));
    }

    #[test]
    fn a_framed_map_covers_exactly_the_block_face() {
        let card = MapCard {
            slot: 0,
            icons: &[],
        };
        let f = facing(2);
        let bounds = |content| {
            let mut mesh = EntityMesh::default();
            mesh.item_frame(Vec3::new(0.0, 64.0, 0.0), 2, content, 0, [1.0; 3]);
            let vertices = &mesh.batches[Layer::Model as usize].vertices;
            assert!(!vertices.is_empty());
            let (mut low, mut high) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let (mut back, mut front) = (f32::MAX, f32::MIN);
            for v in vertices {
                let pos = Vec3::from(v.pos);
                low = low.min(pos);
                high = high.max(pos);
                back = back.min(pos.dot(f));
                front = front.max(pos.dot(f));
            }
            (high - low, back, front)
        };
        let (size, _, map_front) = bounds(FrameContent::Map(Some(&card)));
        assert!((size.x - 1.0).abs() < 1e-3, "{size}");
        assert!((size.y - 1.0).abs() < 1e-3, "{size}");
        let (frame_size, frame_back, frame_front) = bounds(FrameContent::Map(None));
        assert!((frame_size.x - 1.0).abs() < 1e-3, "{frame_size}");
        assert!(map_front > frame_front, "the map is in front of the frame");
        assert!(frame_front - frame_back <= 1.0 / 16.0 + 1e-4);
    }

    #[test]
    fn framed_maps_show_only_frame_markers() {
        let icon = |kind| MapCardIcon {
            kind,
            rotation: 0,
            x: 0,
            z: 0,
        };
        let icons = [icon(0), icon(1), icon(6), icon(7)];
        let quads = |icons| {
            let card = MapCard { slot: 0, icons };
            let mut mesh = EntityMesh::default();
            mesh.item_frame(Vec3::ZERO, 2, FrameContent::Map(Some(&card)), 0, [1.0; 3]);
            mesh.quad_count()
        };
        assert_eq!(quads(&icons), quads(&[]) + 1);
        let mut held = EntityMesh::default();
        held.map_card(
            Mat4::IDENTITY,
            &MapCard {
                slot: 0,
                icons: &icons,
            },
            [1.0; 3],
        );
        let mut bare = EntityMesh::default();
        bare.map_card(
            Mat4::IDENTITY,
            &MapCard {
                slot: 0,
                icons: &[],
            },
            [1.0; 3],
        );
        assert_eq!(held.quad_count(), bare.quad_count() + 4);
    }

    #[test]
    fn paintings_frames_orbs_and_carts_draw_quads() {
        let lamp = [1.0; 3];
        let mut mesh = EntityMesh::default();
        mesh.painting(Vec3::new(1.0, 2.0, 3.0), 7, 1, lamp);
        assert_eq!(mesh.quad_count(), 7);
        mesh.painting(Vec3::ZERO, 99, 0, lamp);
        assert_eq!(mesh.quad_count(), 7);
        let mut mesh = EntityMesh::default();
        mesh.item_frame(Vec3::ZERO, 2, FrameContent::Empty, 3, lamp);
        assert!(mesh.quad_count() > 10);
        let mut mesh = EntityMesh::default();
        mesh.guardian_beam(Vec3::ZERO, Vec3::new(0.0, 0.0, 3.0), 0.5, 7.0);
        assert!(mesh.quad_count() >= 8);
        let mut empty = EntityMesh::default();
        empty.guardian_beam(Vec3::ONE, Vec3::ONE, 0.5, 7.0);
        assert_eq!(empty.quad_count(), 0);
        let mut mesh = EntityMesh::default();
        mesh.xp_orb(Vec3::ZERO, 5, 3.0, Vec3::X, Vec3::Y, lamp);
        assert_eq!(mesh.quad_count(), 1);
        let mut mesh = EntityMesh::default();
        mesh.boat(Vec3::ZERO, 30.0, 4.0, lamp, false);
        mesh.minecart(Vec3::ZERO, CartTilt::default(), None, lamp, true);
        assert!(mesh.quad_count() >= 60);
    }

    #[test]
    fn armor_stand_hides_arms_and_base_when_flags_say_so() {
        let stand = |arms, base| StandInstance {
            position: Vec3::ZERO,
            yaw: 0.0,
            pose: mako_world::STAND_DEFAULT_POSE,
            small: false,
            arms,
            base,
            visible: true,
            armour: [None; ARMOUR_SLOTS],
            hurt: false,
        };
        let mut full = EntityMesh::default();
        full.armor_stand(&stand(true, true), None, None, [1.0; 3]);
        let mut bare = EntityMesh::default();
        bare.armor_stand(&stand(false, false), None, None, [1.0; 3]);
        assert_eq!(full.quad_count() - bare.quad_count(), 18);
    }

    #[test]
    fn invisible_armor_stand_draws_no_body_parts() {
        let mut stand = StandInstance {
            position: Vec3::ZERO,
            yaw: 0.0,
            pose: mako_world::STAND_DEFAULT_POSE,
            small: false,
            arms: true,
            base: true,
            visible: false,
            armour: [None; ARMOUR_SLOTS],
            hurt: false,
        };
        let mut mesh = EntityMesh::default();
        mesh.armor_stand(&stand, None, None, [1.0; 3]);
        assert_eq!(mesh.quad_count(), 0);
        stand.visible = true;
        mesh.armor_stand(&stand, None, None, [1.0; 3]);
        assert!(mesh.quad_count() > 0);
    }

    #[test]
    fn an_armor_stand_draws_a_head_item_even_when_invisible() {
        let stand = StandInstance {
            position: Vec3::ZERO,
            yaw: 0.0,
            pose: mako_world::STAND_DEFAULT_POSE,
            small: false,
            arms: true,
            base: true,
            visible: false,
            armour: [None; ARMOUR_SLOTS],
            hurt: false,
        };
        let model = unit_model(true);
        let crown = HeadItem {
            held: HeldItem {
                model: &model,
                enchanted: false,
                uv_shift: [0.0; 2],
                skull_skin: None,
                tints: [[1.0; 4]; 5],
            },
            skull: true,
        };
        let mut mesh = EntityMesh::default();
        mesh.armor_stand(&stand, None, Some(&crown), [1.0; 3]);
        assert_eq!(mesh.quad_count(), 2);
    }

    #[test]
    fn fire_stacks_the_layers_measured_on_the_real_client() {
        let layers = |width: f32, height: f32| {
            let mut mesh = EntityMesh::default();
            mesh.fire(Vec3::ZERO, width, height, Vec3::X, Vec3::Z, 0);
            let quads: Vec<Vec<Vec3>> = mesh
                .positions()
                .collect::<Vec<_>>()
                .chunks(4)
                .map(<[Vec3]>::to_vec)
                .collect();
            quads
        };
        assert_eq!(layers(0.9, 0.9).len(), 2);
        assert_eq!(layers(0.4, 0.7).len(), 3);
        let zombie = layers(0.6, 1.8);
        assert_eq!(zombie.len(), 5);
        let scale = 0.84f32;
        for (i, quad) in zombie.iter().enumerate() {
            let low = quad.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            let high = quad.iter().map(|p| p.y).fold(f32::MIN, f32::max);
            let wide = quad.iter().map(|p| p.x.abs()).fold(0.0, f32::max);
            let step = i as f32;
            assert!((low - 0.45 * step * scale).abs() < 1e-4);
            assert!((high - low - 1.4 * scale).abs() < 1e-4);
            assert!((wide - 0.5 * 0.9f32.powi(i as i32) * scale).abs() < 1e-4);
            assert!((quad[0].z - (0.26 - 0.03 * step) * scale).abs() < 1e-4);
        }
        assert!(layers(0.0, 1.0).is_empty());
    }
}
