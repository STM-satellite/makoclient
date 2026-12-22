//! Display entities: `text_display` here; block and item displays follow.
//!
//! Metadata is read by `mako_world_v774::display`. Text is laid out (wrapped at the line width)
//! and measured once when the text changes; a frame only walks the cached lines. The transformation
//! is interpolated from the value the entity had when the data changed to the new one, over the
//! synched duration and after the synched delay.

use std::collections::HashMap;

use glam::{DVec3, Mat4, Quat, Vec3};
use mako_protocol::v774::nbt::Nbt;
use mako_render::{Camera, EntityMesh, Frustum, rgb};
use mako_world_v774::World;
use mako_world_v774::display::{self, Align, Billboard, Kind, Transformation};
use rustc_hash::FxHashMap;

use crate::chat::Span;
use crate::font::{BitmapFont, Format};
use crate::text::{colored_glyphs, span_lines};
use crate::v774_chat::{FlatSpan, MARK_ITALIC, MARK_STRIKE, MARK_UNDERLINE, flatten};

type Lang = HashMap<String, String>;

/// Blocks per text unit (a font pixel), the same as name tags.
const TEXT_SCALE: f32 = 0.025;
/// Lines sit 10 text units apart (a glyph row is 9 and one unit is left between lines; measured
/// on real frames of 2 and 4 line texts).
const LINE_HEIGHT: f32 = 10.0;
/// Real frames put the text and its box one text unit right of the name tag layout (the best
/// shift of our frames onto the real ones was 1 to 2 screen pixels, a unit being 1.7 at 5 blocks).
const TEXT_SHIFT: f32 = 1.0;
const TICK: f32 = 0.05;
const FAR: f32 = 4096.0;
/// Blocks at view range 1.
const BASE_RANGE: f64 = 64.0;
const MAX_STATES: usize = 1024;
/// The longest teleport duration (Minecraft Wiki, "Display").
const MAX_GLIDE_TICKS: i32 = 59;

#[derive(Debug, Clone, PartialEq)]
struct Line {
    spans: Vec<Span>,
    width: f32,
}

#[derive(Debug)]
struct Layout {
    text: Nbt,
    line_width: i32,
    lines: Vec<Line>,
    width: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub position: DVec3,
    pub yaw: f32,
    pub pitch: f32,
}

#[derive(Debug)]
struct Glide {
    from: Placement,
    to: Placement,
    start: f32,
    duration: f32,
    seen: u64,
}

impl Glide {
    fn at(&self, clock: f32) -> Placement {
        let p = if self.duration <= 0.0 {
            1.0
        } else {
            ((clock - self.start) / self.duration).clamp(0.0, 1.0)
        };
        let turn = |a: f32, b: f32| a + ((b - a + 180.0).rem_euclid(360.0) - 180.0) * p;
        Placement {
            position: self.from.position.lerp(self.to.position, f64::from(p)),
            yaw: turn(self.from.yaw, self.to.yaw),
            pitch: turn(self.from.pitch, self.to.pitch),
        }
    }
}

#[derive(Debug)]
struct Move {
    from: Transformation,
    to: Transformation,
    start: f32,
    duration: f32,
    seen: u64,
}

/// Where each display's transformation is now: a changed target is approached from what was drawn,
/// after the synched delay, over the synched duration.
#[derive(Debug, Default)]
pub struct Interpolator {
    moves: FxHashMap<i32, Move>,
    glides: FxHashMap<i32, Glide>,
    frame: u64,
    clock: f32,
}

impl Interpolator {
    /// Starts a frame `dt` seconds after the last.
    pub fn advance(&mut self, dt: f32) {
        self.frame = self.frame.wrapping_add(1);
        self.clock += dt.max(0.0);
        if self.moves.len() > MAX_STATES {
            let frame = self.frame;
            self.moves.retain(|_, m| m.seen + 1 >= frame);
        }
        if self.glides.len() > MAX_STATES {
            let frame = self.frame;
            self.glides.retain(|_, g| g.seen + 1 >= frame);
        }
    }

    pub fn clear(&mut self) {
        self.moves.clear();
        self.glides.clear();
    }

    /// Where display `id` is drawn this frame: a new position or rotation from the server is
    /// approached over `ticks` (the synched teleport duration).
    pub fn place(&mut self, id: i32, target: Placement, ticks: i32) -> Placement {
        let clock = self.clock;
        let frame = self.frame;
        let glide = self.glides.entry(id).or_insert(Glide {
            from: target,
            to: target,
            start: clock,
            duration: 0.0,
            seen: frame,
        });
        glide.seen = frame;
        if glide.to != target {
            glide.from = glide.at(clock);
            glide.to = target;
            glide.start = clock;
            glide.duration = ticks.clamp(0, MAX_GLIDE_TICKS) as f32 * TICK;
        }
        glide.at(clock)
    }

    /// The transformation display `id` is drawn with this frame.
    pub fn current(&mut self, id: i32, base: &display::DisplayBase) -> Transformation {
        let clock = self.clock;
        let frame = self.frame;
        let target = base.transformation;
        let state = self.moves.entry(id).or_insert(Move {
            from: target,
            to: target,
            start: clock,
            duration: 0.0,
            seen: frame,
        });
        state.seen = frame;
        let progress = |s: &Move| {
            if s.duration <= 0.0 {
                1.0
            } else {
                ((clock - s.start) / s.duration).clamp(0.0, 1.0)
            }
        };
        if state.to != target {
            state.from = blend(&state.from, &state.to, progress(state));
            state.to = target;
            state.start = clock + base.interpolation_delay.max(0) as f32 * TICK;
            state.duration = base.transform_duration.max(0) as f32 * TICK;
        }
        blend(&state.from, &state.to, progress(state))
    }
}

/// Whether a display at `position` (relative to the render origin) is drawn: its culling box of
/// `width` and `height` must be in view, and a box without a size is never culled.
pub fn in_view(base: &display::DisplayBase, position: Vec3, frustum: &Frustum) -> bool {
    let (width, height) = (base.width, base.height);
    if !(width > 0.0 && height > 0.0) {
        return true;
    }
    let half = Vec3::new(width / 2.0, 0.0, width / 2.0);
    frustum.intersects_aabb(position - half, position + half + Vec3::Y * height)
}

pub struct DisplayScene<'a> {
    pub world: &'a World,
    pub camera: &'a Camera,
    pub aspect: f32,
    pub lang: &'a Lang,
    pub dt: f32,
    /// Light colour for a sky and a block light level.
    pub light: &'a dyn Fn(u8, u8) -> [f32; 3],
}

#[derive(Debug)]
pub struct Displays {
    font: BitmapFont,
    layouts: FxHashMap<i32, (Layout, u64)>,
    motion: Interpolator,
    frame: u64,
}

impl Default for Displays {
    fn default() -> Self {
        Self {
            font: BitmapFont::from_atlas(&[]),
            layouts: FxHashMap::default(),
            motion: Interpolator::default(),
            frame: 0,
        }
    }
}

fn spans_of(flat: Vec<FlatSpan>) -> Vec<Span> {
    flat.into_iter()
        .map(|span| Span {
            text: span.text,
            color: rgb(span.color),
            format: Format {
                bold: span.bold,
                italic: span.marks & MARK_ITALIC != 0,
                underline: span.marks & MARK_UNDERLINE != 0,
                strike: span.marks & MARK_STRIKE != 0,
                ..Format::default()
            },
        })
        .collect()
}

/// Breaks `spans` at newlines and, between words, where a line would pass `max` text units.
fn wrap(font: &BitmapFont, spans: &[Span], max: f32) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut current: Vec<Span> = Vec::new();
    let mut width = 0.0f32;
    let finish = |current: &mut Vec<Span>, width: &mut f32, lines: &mut Vec<Line>| {
        // A trailing space is not part of the line.
        let mut trimmed = *width;
        if let Some(last) = current.last_mut()
            && last.text.ends_with(' ')
        {
            last.text.pop();
            trimmed -= font.width_styled(" ", last.format.bold);
        }
        lines.push(Line {
            spans: std::mem::take(current),
            width: trimmed.max(0.0),
        });
        *width = 0.0;
    };
    for span in spans {
        let mut segments = span.text.split('\n').peekable();
        while let Some(segment) = segments.next() {
            for word in segment.split_inclusive(' ') {
                let w = font.width_styled(word, span.format.bold);
                let w_trim = if word.ends_with(' ') {
                    w - font.width_styled(" ", span.format.bold)
                } else {
                    w
                };
                if width > 0.0 && width + w_trim > max {
                    finish(&mut current, &mut width, &mut lines);
                }
                width += w;
                current.push(Span {
                    text: word.to_string(),
                    color: span.color,
                    format: span.format,
                });
            }
            if segments.peek().is_some() {
                finish(&mut current, &mut width, &mut lines);
            }
        }
    }
    if !current.is_empty() || lines.is_empty() {
        finish(&mut current, &mut width, &mut lines);
    }
    lines
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn quat(q: [f32; 4]) -> Quat {
    let q = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    if q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// The transformation `p` of the way (0 to 1) from `a` to `b`.
pub fn blend(a: &Transformation, b: &Transformation, p: f32) -> Transformation {
    let q = |x: [f32; 4], y: [f32; 4]| quat(x).slerp(quat(y), p).to_array();
    Transformation {
        translation: lerp3(a.translation, b.translation, p),
        scale: lerp3(a.scale, b.scale, p),
        left: q(a.left, b.left),
        right: q(a.right, b.right),
    }
}

/// The matrix of a transformation: translate, left rotation, scale, right rotation.
pub fn transform_matrix(t: &Transformation) -> Mat4 {
    Mat4::from_translation(Vec3::from_array(t.translation))
        * Mat4::from_quat(quat(t.left))
        * Mat4::from_scale(Vec3::from_array(t.scale))
        * Mat4::from_quat(quat(t.right))
}

/// Rotation that points a display's front (+Z) the way its billboard mode asks. `forward` is the
/// camera's view direction.
pub fn billboard_rotation(mode: Billboard, yaw: f32, pitch: f32, forward: Vec3) -> Mat4 {
    let fixed =
        Mat4::from_rotation_y(-yaw.to_radians()) * Mat4::from_rotation_x(pitch.to_radians());
    let flat = Vec3::new(forward.x, 0.0, forward.z);
    let camera_yaw = if flat.length_squared() > 1e-10 {
        // The front must point back at the viewer: -forward.
        (-flat.x).atan2(-flat.z)
    } else {
        0.0
    };
    let camera_pitch = (-forward.y).clamp(-1.0, 1.0).asin();
    match mode {
        Billboard::Fixed => fixed,
        Billboard::Vertical => Mat4::from_rotation_y(camera_yaw),
        Billboard::Horizontal => {
            Mat4::from_rotation_y(-yaw.to_radians()) * Mat4::from_rotation_x(-camera_pitch)
        }
        Billboard::Center => {
            Mat4::from_rotation_y(camera_yaw) * Mat4::from_rotation_x(-camera_pitch)
        }
    }
}

fn argb(value: u32) -> [f32; 4] {
    let channel = |shift: u32| ((value >> shift) & 0xff) as f32 / 255.0;
    [channel(16), channel(8), channel(0), channel(24)]
}

impl Displays {
    pub fn set_font(&mut self, sheet: &mako_assets::Image) {
        self.font = BitmapFont::from_sheet(sheet);
        self.layouts.clear();
    }

    pub fn clear(&mut self) {
        self.layouts.clear();
        self.motion.clear();
    }

    /// Adds this frame's displays to `mesh` (which the name tags cleared).
    pub fn fill(&mut self, scene: &DisplayScene<'_>, mesh: &mut EntityMesh) {
        self.frame = self.frame.wrapping_add(1);
        self.motion.advance(scene.dt);
        let world = scene.world;
        let camera = scene.camera;
        let eye = camera.eye();
        let origin = camera.render_origin().as_dvec3();
        let forward = camera.forward();
        mesh.set_origin(camera.render_origin());
        let view_proj = camera.relative_view_proj_reaching(scene.aspect, Mat4::IDENTITY, FAR);
        let frustum = Frustum::from_view_proj(&view_proj);
        for entity in world.entities.iter() {
            let Some(name) = world.entity_name(entity.id) else {
                continue;
            };
            let Some(kind) = display::kind_of(name) else {
                continue;
            };
            let base = display::base(entity);
            let at = self.motion.place(
                entity.id,
                Placement {
                    position: DVec3::from_array(entity.position),
                    yaw: entity.yaw,
                    pitch: entity.pitch,
                },
                base.position_duration,
            );
            let position = at.position;
            let range = BASE_RANGE * f64::from(base.view_range.clamp(0.0, 64.0));
            if position.distance_squared(eye) >= range * range {
                continue;
            }
            let current = self.motion.current(entity.id, &base);
            if kind != Kind::Text {
                continue;
            }
            let Some(text) = display::text(entity) else {
                continue;
            };
            let style = display::text_style(entity);
            let stale = self
                .layouts
                .get(&entity.id)
                .is_none_or(|(l, _)| &l.text != text || l.line_width != style.line_width);
            if stale {
                let flat = flatten(text, scene.lang);
                let spans = spans_of(flat);
                let lines = wrap(&self.font, &spans, style.line_width.max(1) as f32);
                let width = lines.iter().map(|l| l.width).fold(0.0, f32::max);
                let layout = Layout {
                    text: text.clone(),
                    line_width: style.line_width,
                    lines,
                    width,
                };
                self.layouts.insert(entity.id, (layout, self.frame));
            }
            let Some((layout, seen)) = self.layouts.get_mut(&entity.id) else {
                continue;
            };
            *seen = self.frame;
            let relative = (position - origin).as_vec3();
            if !in_view(&base, relative, &frustum) {
                continue;
            }
            // The box ends at the last line's glyph row, so n lines are n * 10 - 1 tall.
            let height = layout.lines.len() as f32 * LINE_HEIGHT - 1.0;
            let m = Mat4::from_translation(relative)
                * billboard_rotation(base.billboard, at.yaw, at.pitch, forward)
                * transform_matrix(&current)
                * Mat4::from_scale(Vec3::splat(TEXT_SCALE))
                * Mat4::from_translation(Vec3::new(TEXT_SHIFT, height, 0.0));
            let light = match base.brightness {
                Some((block, sky)) => (scene.light)(sky, block),
                None => {
                    let cell = |v: f64| v.floor() as i32;
                    let (x, y, z) = (
                        cell(entity.position[0]),
                        cell(entity.position[1]),
                        cell(entity.position[2]),
                    );
                    let sky = world.sky_light(x, y, z).unwrap_or(15);
                    let block = world.block_light(x, y, z).unwrap_or(0);
                    (scene.light)(sky, block)
                }
            };
            let alpha = if style.opacity <= 3 {
                1.0
            } else {
                f32::from(style.opacity) / 255.0
            };
            let half = (layout.width / 2.0).trunc();
            let background = if style.default_background {
                display::DEFAULT_BACKGROUND
            } else {
                style.background
            };
            if background >> 24 != 0 {
                mesh.display_rect(
                    &m,
                    style.see_through,
                    [-half - 1.0, -1.0, -half + layout.width, height],
                    argb(background),
                );
            }
            for (index, line) in layout.lines.iter().enumerate() {
                let left = match style.align {
                    Align::Center => -(line.width / 2.0).trunc(),
                    Align::Left => -half,
                    Align::Right => -half + layout.width - line.width,
                };
                let tint = move |[r, g, b, a]: [f32; 4]| {
                    [r * light[0], g * light[1], b * light[2], a * alpha]
                };
                mesh.display_line(
                    &m,
                    style.see_through,
                    (left, index as f32 * LINE_HEIGHT),
                    style.shadow,
                    (
                        colored_glyphs(&self.font, &line.spans)
                            .map(move |(c, x, color, i)| (c, x, tint(color), i)),
                        span_lines(&self.font, &line.spans).map(move |l| mako_render::LabelLine {
                            color: tint(l.color),
                            ..l
                        }),
                    ),
                );
            }
        }
        if self.layouts.len() > MAX_STATES {
            let frame = self.frame;
            self.layouts.retain(|_, (_, seen)| *seen == frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(text: &str) -> Vec<Span> {
        vec![Span {
            text: text.to_string(),
            color: rgb(0xffffff),
            format: Format::default(),
        }]
    }

    #[test]
    fn newlines_and_the_line_width_break_lines() {
        let font = BitmapFont::from_atlas(&[]);
        let lines = wrap(&font, &spans("ab\ncd"), 200.0);
        assert_eq!(lines.len(), 2);
        let long = wrap(&font, &spans("aaaa bbbb cccc"), 40.0);
        assert!(long.len() >= 2);
        assert!(long.iter().all(|l| l.width <= 40.0));
        assert!(
            long.iter()
                .all(|l| !l.spans.last().unwrap().text.ends_with(' '))
        );
        assert_eq!(wrap(&font, &spans(""), 200.0).len(), 1);
    }

    #[test]
    fn a_changed_transformation_moves_over_its_duration_after_its_delay() {
        let mut displays = Interpolator::default();
        let mut base = display::DisplayBase {
            transformation: Transformation::default(),
            interpolation_delay: 2,
            transform_duration: 20,
            position_duration: 0,
            billboard: Billboard::Fixed,
            brightness: None,
            view_range: 1.0,
            shadow_radius: 0.0,
            shadow_strength: 1.0,
            width: 0.0,
            height: 0.0,
            glow_color: -1,
        };
        assert_eq!(displays.current(1, &base).scale, [1.0; 3]);
        base.transformation.scale = [3.0; 3];
        displays.advance(0.05);
        // Before the delay is over it has not moved.
        assert_eq!(displays.current(1, &base).scale, [1.0; 3]);
        // The delay (0.1 s) and half the duration (0.5 s).
        displays.advance(0.1 + 0.5);
        let half = displays.current(1, &base).scale[0];
        assert!((half - 2.0).abs() < 1e-4, "{half}");
        displays.advance(5.0);
        assert_eq!(displays.current(1, &base).scale, [3.0; 3]);
    }

    #[test]
    fn a_teleported_display_glides_over_its_duration() {
        let mut displays = Interpolator::default();
        let at = |x: f64, yaw: f32| Placement {
            position: DVec3::new(x, 0.0, 0.0),
            yaw,
            pitch: 0.0,
        };
        assert_eq!(displays.place(1, at(0.0, 170.0), 10), at(0.0, 170.0));
        displays.advance(0.05);
        assert_eq!(displays.place(1, at(4.0, -170.0), 10), at(0.0, 170.0));
        displays.advance(0.25);
        let half = displays.place(1, at(4.0, -170.0), 10);
        assert!((half.position.x - 2.0).abs() < 1e-4, "{half:?}");
        assert!((half.yaw - 180.0).abs() < 1e-3, "{half:?}");
        displays.advance(1.0);
        assert_eq!(displays.place(1, at(4.0, -170.0), 10).position.x, 4.0);
        assert_eq!(displays.place(1, at(8.0, -170.0), 0).position.x, 8.0);
    }

    #[test]
    fn billboards_turn_the_front_toward_the_viewer() {
        let toward_camera = |m: Mat4| m.transform_vector3(Vec3::Z);
        // Looking along +Z, so the front must point along -Z.
        let center = billboard_rotation(Billboard::Center, 0.0, 0.0, Vec3::Z);
        assert!((toward_camera(center) + Vec3::Z).length() < 1e-5);
        // A fixed display at yaw 0 faces south (+Z); at yaw 180 north.
        let fixed = billboard_rotation(Billboard::Fixed, 180.0, 0.0, Vec3::Z);
        assert!((toward_camera(fixed) + Vec3::Z).length() < 1e-5);
        // Vertical ignores the camera's pitch.
        let down = Vec3::new(1.0, -1.0, 0.0).normalize();
        let vertical = billboard_rotation(Billboard::Vertical, 0.0, 0.0, down);
        assert!(toward_camera(vertical).y.abs() < 1e-5);
        assert!(toward_camera(vertical).x < -0.99);
    }

    #[test]
    fn a_text_display_fills_the_mesh_with_its_background_and_glyphs() {
        use mako_protocol::v774::configuration::{Registry, RegistryEntry};
        use mako_protocol::v774::entities::LpVec3;
        use mako_protocol::v774::entities::clientbound::SpawnEntity;
        use mako_protocol::v774::metadata::clientbound::SetEntityData;
        use mako_protocol::v774::metadata::{EntityDataEntry, EntityDataValue};
        let mut world = World::new(mako_world_v774::Dimension::OVERWORLD);
        let registries = vec![Registry {
            id: "minecraft:entity_type".into(),
            entries: vec![RegistryEntry {
                id: "minecraft:text_display".into(),
                data: None,
            }],
        }];
        world.registries = mako_world_v774::RegistryLookups::from_registries(&registries, &[])
            .expect("valid registry");
        world.entities.spawn(&SpawnEntity {
            entity_id: 7,
            uuid: 7,
            kind: 0,
            position: [0.0, 64.0, 5.0],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        let camera = Camera::new(Vec3::new(0.0, 64.0, 0.0), 0.0, 0.0);
        let lang = Lang::new();
        let light = |_: u8, _: u8| [1.0; 3];
        let mut displays = Displays::default();
        fn scene<'a>(
            world: &'a World,
            camera: &'a Camera,
            lang: &'a Lang,
            light: &'a dyn Fn(u8, u8) -> [f32; 3],
        ) -> DisplayScene<'a> {
            DisplayScene {
                world,
                camera,
                aspect: 16.0 / 9.0,
                lang,
                dt: 0.0,
                light,
            }
        }
        let mut mesh = EntityMesh::default();
        // No text yet: nothing to draw.
        displays.fill(&scene(&world, &camera, &lang, &light), &mut mesh);
        assert!(mesh.is_empty());
        world.entities.apply_metadata(&SetEntityData {
            entity_id: 7,
            entries: vec![EntityDataEntry {
                index: display::META_TEXT,
                value: EntityDataValue::Component(Box::new(Nbt::String("Hi".into()))),
            }],
        });
        displays.fill(&scene(&world, &camera, &lang, &light), &mut mesh);
        assert!(!mesh.is_empty());
        // Beyond view range 1 (64 blocks) it is gone.
        world.entities.apply_metadata(&SetEntityData {
            entity_id: 7,
            entries: vec![EntityDataEntry {
                index: display::META_VIEW_RANGE,
                value: EntityDataValue::Float(0.01),
            }],
        });
        mesh.clear();
        displays.fill(&scene(&world, &camera, &lang, &light), &mut mesh);
        assert!(mesh.is_empty());
    }
}
