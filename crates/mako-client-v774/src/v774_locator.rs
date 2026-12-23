//! The locator bar: dots on the experience bar's place showing where the server's waypoints
//! are.
//!
//! Sources: frames of the real 1.21.11 client on the scenarios `1.21.11-shots-locator-dimension`
//! (runs 50949717179, 50950940448, 50987901136, 50996517283), the Minecraft Wiki pages "Locator
//! Bar" (120 degrees shown, 100 ticks of the experience bar) and "Waypoint style" (near and far
//! distance), and the jar's sprite `.mcmeta` and style files. Our own choice: which of two dots
//! equally far lies on top. Not measured: the order measured from the feet rather than the
//! camera, and the eye heights of followed entities.

use std::cell::RefCell;

use mako_assets::{Image, VersionJar, decode_png};
use mako_protocol::v774::play::clientbound::{
    TrackedWaypoint, WaypointData, WaypointId, WaypointOperation,
};
use mako_render::Renderer;
use mako_render::ui::{Ui, rgb};
use rustc_hash::FxHashMap;
use serde_json::Value;

const WHITE: u32 = 0xffffff;
const BAR_WIDTH: f32 = 182.0;
const BAR_HEIGHT: f32 = 5.0;
const BAR_TOP_FROM_BOTTOM: f32 = 29.0;
const DOT: f32 = 9.0;
/// A dot travels the bar over the 120 degrees shown.
const PIXELS_PER_DEGREE: f64 = (BAR_WIDTH - DOT) as f64 / (2.0 * HALF_SPAN as f64);
const HALF_SPAN: f32 = 60.0;
const ARROW_WIDTH: f32 = 7.0;
const ARROW_HEIGHT: f32 = 5.0;
/// The arrows' tops, from the bar's top.
const ARROW_UP_OFFSET: f32 = -6.0;
const ARROW_DOWN_OFFSET: f32 = 6.0;
const DOT_OFFSET: f32 = -2.0;
/// The arrows' two frames last 10 and 4 ticks.
const ARROW_FIRST_TICKS: u64 = 10;
const ARROW_CYCLE_TICKS: u64 = 14;
const NEAR_DISTANCE: f64 = 128.0;
const FAR_DISTANCE: f64 = 332.0;
/// How long the experience bar stays after the experience changed.
const EXPERIENCE_SECONDS: f32 = 5.0;
/// A server cannot make the bar slow: further waypoints are ignored.
const MAX_WAYPOINTS: usize = 2048;
const MAX_STYLES: usize = 64;
const MAX_STYLE_SPRITES: usize = 16;
const FOLLOW_BLOCKS: f64 = 3.0;

/// Free atlas rows beside the boss bars.
const ATLAS_X: u32 = 640;
const BACKGROUND_AT: (u32, u32) = (ATLAS_X, 152);
const ARROW_UP_AT: (u32, u32) = (ATLAS_X + 184, 152);
const ARROW_DOWN_AT: (u32, u32) = (ATLAS_X + 192, 152);
const CELL: u32 = 32;
const CELLS_AT_Y: u32 = 168;
const CELLS_PER_ROW: u32 = 12;
const CELL_COUNT: u32 = CELLS_PER_ROW * 2;

const SPRITES: &str = "textures/gui/sprites/hud/";

/// A dot sprite in the atlas: where it is and its size.
type Sprite = [f32; 4];

#[derive(Debug, Clone, PartialEq)]
struct Style {
    name: String,
    near: f64,
    far: f64,
    sprites: Vec<Sprite>,
}

impl Style {
    /// The first sprite below `near`, the last from `far` on, the ones between share the way
    /// (measured, run 50949717179).
    fn sprite(&self, distance: f64) -> Option<Sprite> {
        let last = self.sprites.len().checked_sub(1)?;
        let index = if distance < self.near {
            0
        } else if distance >= self.far || last < 2 {
            last
        } else {
            let way = (distance - self.near) / (self.far - self.near);
            1 + (way * (last - 1) as f64) as usize
        };
        self.sprites.get(index.min(last)).copied()
    }
}

/// The waypoint styles and pictures of the jar and the resource packs.
#[derive(Debug, Clone, Default)]
pub struct LocatorSprites {
    styles: Vec<Style>,
    missing: Sprite,
    uploads: Vec<(u32, u32, Image)>,
}

impl LocatorSprites {
    pub fn load(jar: &mut VersionJar) -> Self {
        let mut sheet = Self::default();
        let mut cells = 0;
        sheet.missing = sheet
            .cell(&mut cells, missing_picture())
            .unwrap_or_default();
        let read = |jar: &mut VersionJar, path: &str| {
            jar.read(path).and_then(|bytes| decode_png(&bytes)).ok()
        };
        if let Some(image) = read(
            jar,
            &format!("assets/minecraft/{SPRITES}locator_bar_background.png"),
        ) && let Some(bar) = stretched(&image)
        {
            sheet.uploads.push((BACKGROUND_AT.0, BACKGROUND_AT.1, bar));
        }
        for (name, at) in [("arrow_up", ARROW_UP_AT), ("arrow_down", ARROW_DOWN_AT)] {
            if let Some(image) = read(
                jar,
                &format!("assets/minecraft/{SPRITES}locator_bar_{name}.png"),
            ) && (image.width, image.height) == (ARROW_WIDTH as u32, 2 * ARROW_HEIGHT as u32)
            {
                sheet.uploads.push((at.0, at.1, image));
            }
        }
        let mut pictures: FxHashMap<String, Sprite> = FxHashMap::default();
        let mut files = jar.names_with("assets/", ".json");
        files.retain(|path| path.contains("/waypoint_style/"));
        for path in files.into_iter().take(MAX_STYLES) {
            let Some((namespace, style)) = path
                .strip_prefix("assets/")
                .and_then(|rest| rest.split_once("/waypoint_style/"))
                .and_then(|(namespace, file)| Some((namespace, file.strip_suffix(".json")?)))
            else {
                continue;
            };
            let Some(json) = jar
                .read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            else {
                log::warn!("cannot read the waypoint style {path}");
                continue;
            };
            let names = json["sprites"].as_array().into_iter().flatten();
            let sprites = names
                .take(MAX_STYLE_SPRITES)
                .filter_map(Value::as_str)
                .map(|id| {
                    let (space, file) = id.split_once(':').unwrap_or(("minecraft", id));
                    let file = format!("assets/{space}/{SPRITES}locator_bar_dot/{file}.png");
                    if let Some(sprite) = pictures.get(&file) {
                        return *sprite;
                    }
                    let sprite = read(jar, &file)
                        .and_then(|image| sheet.cell(&mut cells, image))
                        .unwrap_or(sheet.missing);
                    pictures.insert(file, sprite);
                    sprite
                })
                .collect();
            sheet.styles.push(Style {
                name: format!("{namespace}:{style}"),
                near: json["near_distance"].as_f64().unwrap_or(NEAR_DISTANCE),
                far: json["far_distance"].as_f64().unwrap_or(FAR_DISTANCE),
                sprites,
            });
        }
        sheet
    }

    /// Puts a picture into the next cell; one larger than a cell is scaled down, as it is drawn
    /// 9 by 9 either way.
    fn cell(&mut self, used: &mut u32, image: Image) -> Option<Sprite> {
        if *used >= CELL_COUNT || image.width == 0 || image.height == 0 {
            return None;
        }
        let image = fitted(image, CELL);
        let x = ATLAS_X + *used % CELLS_PER_ROW * CELL;
        let y = CELLS_AT_Y + *used / CELLS_PER_ROW * CELL;
        *used += 1;
        let sprite = [x as f32, y as f32, image.width as f32, image.height as f32];
        self.uploads.push((x, y, image));
        Some(sprite)
    }

    pub fn upload(&self, renderer: &Renderer) {
        for (x, y, image) in &self.uploads {
            if !renderer.set_gui_region(*x, *y, image) {
                log::warn!("cannot upload a locator bar sprite at {x},{y}");
            }
        }
    }
}

fn missing_picture() -> Image {
    let size = 16;
    let rgba = (0..size * size)
        .flat_map(|i| {
            let magenta = (i % size < size / 2) != (i / size < size / 2);
            if magenta {
                [0xf8, 0, 0xf8, 0xff]
            } else {
                [0, 0, 0, 0xff]
            }
        })
        .collect();
    Image {
        width: size,
        height: size,
        rgba,
    }
}

fn fitted(image: Image, most: u32) -> Image {
    if image.width <= most && image.height <= most {
        return image;
    }
    let (width, height) = (image.width.min(most), image.height.min(most));
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let from = (y * image.height / height) * image.width + x * image.width / width;
            let from = from as usize * 4;
            rgba.extend_from_slice(image.rgba.get(from..from + 4).unwrap_or(&[0; 4]));
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

/// The background sprite is a nine slice with a 5 pixel cap at each end and a plain middle.
fn stretched(image: &Image) -> Option<Image> {
    let (width, height) = (BAR_WIDTH as u32, BAR_HEIGHT as u32);
    let cap = 5;
    if image.width <= 2 * cap || image.height != height {
        return None;
    }
    let middle = image.width - 2 * cap;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let from = if x < cap {
                x
            } else if x >= width - cap {
                image.width - (width - x)
            } else {
                cap + (x - cap) % middle
            };
            let at = ((y * image.width + from) * 4) as usize;
            rgba.extend_from_slice(image.rgba.get(at..at + 4)?);
        }
    }
    Some(Image {
        width,
        height,
        rgba,
    })
}

/// Where the picture is taken from.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LocatorView {
    pub eye: [f64; 3],
    /// The player's feet, which the drawing order is measured from.
    pub feet: [f64; 3],
    /// Degrees, the game's own way round: 0 looks south.
    pub yaw: f32,
    pub pitch: f32,
    /// The vertical field of view, radians.
    pub fov_y: f32,
}

#[derive(Debug, Clone)]
struct Point {
    data: WaypointData,
    style: String,
    color: u32,
    /// When it was first tracked: of dots equally far the newer one lies on top.
    order: u64,
    /// The eyes of the entity this waypoint stands for, when it is loaded right there.
    eyes: Option<[f64; 3]>,
}

#[derive(Debug, Clone, Copy)]
struct Dot {
    /// What the dots are ordered by.
    apart: f64,
    order: u64,
    left: f32,
    color: u32,
    sprite: Sprite,
    up: bool,
    down: bool,
}

#[derive(Default)]
pub struct Locator {
    sprites: LocatorSprites,
    points: FxHashMap<WaypointId, Point>,
    tracked: u64,
    progress: f32,
    /// The real client does not show the bar for the first change it ever sees.
    changed_before: bool,
    experience_left: f32,
    seconds: f64,
    dots: RefCell<Vec<Dot>>,
}

impl Locator {
    pub fn set_sprites(&mut self, sprites: LocatorSprites) {
        self.sprites = sprites;
    }

    /// A new world or server: nothing is tracked there yet.
    pub fn clear(&mut self) {
        self.points.clear();
        self.respawned();
    }

    pub fn apply(&mut self, packet: &TrackedWaypoint) {
        let waypoint = &packet.waypoint;
        match packet.operation {
            WaypointOperation::Track => {
                let known = self.points.get(&waypoint.identifier).map(|p| p.order);
                if known.is_none() && self.points.len() >= MAX_WAYPOINTS {
                    return;
                }
                self.tracked += 1;
                let point = Point {
                    data: waypoint.data.clone(),
                    style: waypoint.icon.style.clone(),
                    color: waypoint.icon.color.map_or_else(
                        || default_color(&waypoint.identifier),
                        |[r, g, b]| u32::from_be_bytes([0, r, g, b]),
                    ),
                    order: known.unwrap_or(self.tracked),
                    eyes: None,
                };
                self.points.insert(waypoint.identifier.clone(), point);
            }
            WaypointOperation::Untrack => {
                self.points.remove(&waypoint.identifier);
            }
            // Only the place moves, and only between places of one kind. The real client fails
            // on an unknown one; we ignore it.
            WaypointOperation::Update => {
                if let Some(point) = self.points.get_mut(&waypoint.identifier)
                    && std::mem::discriminant(&point.data) == std::mem::discriminant(&waypoint.data)
                {
                    point.data = waypoint.data.clone();
                }
            }
        }
    }

    /// Forgets the entities followed in the last frame.
    pub fn unfollow(&mut self) {
        for point in self.points.values_mut() {
            point.eyes = None;
        }
    }

    /// Whether a waypoint of this entity could move with it.
    pub fn may_follow(&self, uuid: u128) -> bool {
        self.points
            .get(&WaypointId::Uuid(uuid))
            .is_some_and(|point| matches!(point.data, WaypointData::Block { .. }))
    }

    /// A loaded entity: the block waypoint with its id follows its eyes while the entity's block
    /// is at most three steps along the axes from the waypoint's. Run 50996517283: it follows at
    /// 1, 2 and 3 steps (sideways, up, and one on each axis) and not at 4 or 6.
    pub fn follow(&mut self, uuid: u128, feet: [f64; 3], eye_height: f64) {
        if let Some(point) = self.points.get_mut(&WaypointId::Uuid(uuid))
            && let WaypointData::Block { x, y, z } = point.data
        {
            let apart: f64 = feet
                .iter()
                .zip([x, y, z])
                .map(|(at, block)| (at.floor() - f64::from(block)).abs())
                .sum();
            if apart <= FOLLOW_BLOCKS {
                point.eyes = Some([feet[0], feet[1] + eye_height, feet[2]]);
            }
        }
    }

    /// A new player after death or a dimension change: the waypoints stay, the experience starts
    /// over.
    pub fn respawned(&mut self) {
        self.progress = 0.0;
        self.changed_before = false;
        self.experience_left = 0.0;
    }

    /// The experience as the server last sent it.
    pub fn experience(&mut self, progress: f32) {
        if progress != self.progress {
            self.progress = progress;
            if self.changed_before {
                self.experience_left = EXPERIENCE_SECONDS;
            }
            self.changed_before = true;
        }
    }

    /// The anvil or the enchanting table closed.
    pub fn experience_screen_closed(&mut self) {
        self.experience_left = EXPERIENCE_SECONDS;
    }

    pub fn advance(&mut self, dt: f32) {
        self.experience_left = (self.experience_left - dt).max(0.0);
        self.seconds += f64::from(dt);
    }

    pub fn shows_experience(&self) -> bool {
        self.experience_left > 0.0
    }

    pub fn is_tracking(&self) -> bool {
        !self.points.is_empty()
    }

    pub fn draw(&self, ui: &mut Ui, width: f32, height: f32, view: &LocatorView) {
        let bar_x = ((width - BAR_WIDTH) / 2.0).floor();
        let top = height - BAR_TOP_FROM_BOTTOM;
        let background = [
            BACKGROUND_AT.0 as f32,
            BACKGROUND_AT.1 as f32,
            BAR_WIDTH,
            BAR_HEIGHT,
        ];
        ui.sprite(bar_x, top, BAR_WIDTH, BAR_HEIGHT, background, rgb(WHITE));
        let mut dots = self.dots.borrow_mut();
        dots.clear();
        let origin = ((width - DOT) / 2.0).ceil();
        for point in self.points.values() {
            let (angle, distance, direction) = match point.eyes {
                Some(eyes) => towards(std::array::from_fn(|i| eyes[i] - view.eye[i]), view),
                None => locate(&point.data, view),
            };
            if angle <= -HALF_SPAN || angle > HALF_SPAN {
                continue;
            }
            let style = self.sprites.styles.iter().find(|s| s.name == point.style);
            let sprite = style
                .and_then(|style| style.sprite(distance))
                .unwrap_or(self.sprites.missing);
            let (up, down) = arrows(direction, view);
            dots.push(Dot {
                apart: apart(&point.data, view.feet),
                order: point.order,
                // Through an integer, so an angle that is not a number gives 0.
                left: origin + (f64::from(angle) * PIXELS_PER_DEGREE).floor() as i32 as f32,
                color: point.color,
                sprite,
                up,
                down,
            });
        }
        // The farthest first, so the nearest lies on top (`09_order`, run 50949717179). Each
        // dot's arrows are drawn right after it.
        dots.sort_unstable_by(|a, b| b.apart.total_cmp(&a.apart).then(a.order.cmp(&b.order)));
        let ticks = (self.seconds * 20.0) as u64;
        let frame = if ticks % ARROW_CYCLE_TICKS < ARROW_FIRST_TICKS {
            0.0
        } else {
            ARROW_HEIGHT
        };
        for dot in dots.iter() {
            ui.sprite(
                dot.left,
                top + DOT_OFFSET,
                DOT,
                DOT,
                dot.sprite,
                rgb(dot.color),
            );
            for (shown, (x, y), offset) in [
                (dot.up, ARROW_UP_AT, ARROW_UP_OFFSET),
                (dot.down, ARROW_DOWN_AT, ARROW_DOWN_OFFSET),
            ] {
                if shown {
                    let source = [x as f32, y as f32 + frame, ARROW_WIDTH, ARROW_HEIGHT];
                    ui.sprite(
                        dot.left,
                        top + offset,
                        ARROW_WIDTH,
                        ARROW_HEIGHT,
                        source,
                        rgb(WHITE),
                    );
                }
            }
        }
    }
}

/// How far the place in the packet is from the feet, also when the dot follows an entity: a
/// block's middle, a chunk's middle at the feet's height, endless for a bare direction.
fn apart(data: &WaypointData, feet: [f64; 3]) -> f64 {
    let [x, y, z] = feet;
    let to = match *data {
        WaypointData::Block {
            x: bx,
            y: by,
            z: bz,
        } => [
            f64::from(bx) + 0.5 - x,
            f64::from(by) + 0.5 - y,
            f64::from(bz) + 0.5 - z,
        ],
        WaypointData::Chunk { x: cx, z: cz } => [
            f64::from(cx) * 16.0 + 8.5 - x,
            0.0,
            f64::from(cz) * 16.0 + 8.5 - z,
        ],
        WaypointData::Azimuth(_) | WaypointData::Empty => return f64::INFINITY,
    };
    (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt()
}

/// The angle right of the view in degrees, the distance that picks the sprite and the direction
/// for the arrows. An angle that is not a number lands in the middle, as in the real client.
fn locate(data: &WaypointData, view: &LocatorView) -> (f32, f64, [f64; 3]) {
    let [x, y, z] = view.eye;
    let to = match *data {
        WaypointData::Block {
            x: bx,
            y: by,
            z: bz,
        } => [
            f64::from(bx) + 0.5 - x,
            f64::from(by) + 0.5 - y,
            f64::from(bz) + 0.5 - z,
        ],
        // The middle of the chunk, at the camera's height.
        WaypointData::Chunk { x: cx, z: cz } => [
            f64::from(cx) * 16.0 + 8.5 - x,
            0.0,
            f64::from(cz) * 16.0 + 8.5 - z,
        ],
        WaypointData::Azimuth(angle) => {
            let bearing = angle.to_degrees();
            return (
                wrap_degrees(bearing - view.yaw),
                f64::INFINITY,
                horizontal(bearing),
            );
        }
        WaypointData::Empty => return (0.0, f64::INFINITY, horizontal(view.yaw)),
    };
    towards(to, view)
}

fn towards(to: [f64; 3], view: &LocatorView) -> (f32, f64, [f64; 3]) {
    let bearing = (-to[0]).atan2(to[2]).to_degrees() as f32;
    let distance = (to[0] * to[0] + to[1] * to[1] + to[2] * to[2]).sqrt();
    (wrap_degrees(bearing - view.yaw), distance, to)
}

fn horizontal(bearing: f32) -> [f64; 3] {
    let (sin, cos) = f64::from(bearing).to_radians().sin_cos();
    [-sin, 0.0, cos]
}

fn wrap_degrees(angle: f32) -> f32 {
    let mut wrapped = angle % 360.0;
    if wrapped >= 180.0 {
        wrapped -= 360.0;
    }
    if wrapped < -180.0 {
        wrapped += 360.0;
    }
    wrapped
}

/// Whether the point is above or below the picture.
fn arrows(to: [f64; 3], view: &LocatorView) -> (bool, bool) {
    let (sin_yaw, cos_yaw) = f64::from(view.yaw).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(view.pitch).to_radians().sin_cos();
    let forward = -sin_yaw * cos_pitch * to[0] - sin_pitch * to[1] + cos_yaw * cos_pitch * to[2];
    let up = -sin_yaw * sin_pitch * to[0] + cos_pitch * to[1] + cos_yaw * sin_pitch * to[2];
    let edge = forward.abs() * f64::from(view.fov_y / 2.0).tan();
    (up > edge, -up > edge)
}

/// A waypoint without a colour gets one from its id: the low 24 bits of the public Java
/// `hashCode` of the string or UUID, at the same hue and saturation with the brightness at 90 %.
/// Matches all 128 colours of the recording `08_colors` (run 50949717179).
fn default_color(id: &WaypointId) -> u32 {
    let hash = match id {
        WaypointId::Uuid(uuid) => {
            let halves = (uuid >> 64) as u64 ^ *uuid as u64;
            ((halves >> 32) ^ halves) as u32
        }
        WaypointId::Named(name) => name.encode_utf16().fold(0u32, |hash, unit| {
            hash.wrapping_mul(31).wrapping_add(u32::from(unit))
        }),
    };
    let [_, r, g, b] = hash.to_be_bytes();
    let most = r.max(g).max(b);
    let brightness = 0.9_f32;
    let [r, g, b] = [r, g, b].map(|channel| {
        // How far the channel is below the strongest one, as a share of it: grey stays grey.
        let short = if most == 0 {
            0.0
        } else {
            f32::from(most - channel) / f32::from(most)
        };
        // Single precision: an exact half rounds as in the recording.
        u32::from((brightness * (1.0 - short) * 255.0 + 0.5) as u8)
    });
    r << 16 | g << 8 | b
}

#[cfg(test)]
#[path = "v774_locator_tests.rs"]
mod tests;
