//! The blocks the chunk mesh has nothing (or only a frame) for: decorated pots, bells, the books
//! of enchanting tables and lecterns, conduits and beacon beams. They are drawn by the entity pass
//! from the block entities the world knows about, with textures of the player's own jar.

use std::time::Instant;

use glam::{Mat4, Vec3};
use mako_assets::{Image, decode_png};
use mako_client_survival::table_books::{TableBooks, nearest_reader};
use mako_protocol::v774::nbt::Nbt;
use mako_render::book_model::{BookPose, book_quads, table_book_base};
use mako_render::v774::block_entities::{DYE_CLOTH, DYE_NAMES, ShapeQuad};
use mako_render::v774::block_things::{
    BELL_PIVOT, POT_FACING, POT_OPPOSITE, bell_quads, conduit_shell_quads, pot_base_quads,
    pot_wall_quad,
};
use mako_render::v774::{EntityMeshV774, MobQuad};
use mako_world_v774::{BlockRegistry, BlockRenderClass, BlockState, World};
use rustc_hash::{FxHashMap, FxHashSet};

use super::lids;
use crate::v774_player::LocalPlayer;

const RANGE: f64 = 64.0;
/// The jar's pottery patterns, in the order of their tiles in the pot cell (tile 0 is the plain
/// side).
const PATTERNS: [&str; 23] = [
    "angler",
    "archer",
    "arms_up",
    "blade",
    "brewer",
    "burn",
    "danger",
    "explorer",
    "flow",
    "friend",
    "guster",
    "heart",
    "heartbreak",
    "howl",
    "miner",
    "mourner",
    "plenty",
    "prize",
    "scrape",
    "sheaf",
    "shelter",
    "skull",
    "snort",
];
const CELL: u32 = 128;
const POT_COLUMNS: usize = 6;
const BOOK_SIZE: [u32; 2] = [64, 32];
/// The book on a lectern: its height over the block's floor, its tilt and its shift down the
/// slope, in blocks and degrees.
const LECTERN_HEIGHT: f32 = 1.0625;
const LECTERN_TILT: f32 = 67.5;
const LECTERN_SHIFT: f32 = -0.125;
const LECTERN_OPEN: BookPose = BookPose {
    open: 1.2,
    flip_left: 0.1,
    flip_right: 0.9,
    time: 0.0,
};
/// How long a rung bell swings, in ticks.
const RING_TICKS: u32 = 50;
const SWING_PERIOD: f32 = 19.5;
const SWING_DAMPING: f32 = 5.3;
const SWING_GROWTH: f32 = 0.336;
/// Bells swinging at once; further rings are ignored.
const MAX_RINGING: usize = 1024;

/// The cells of the entity sheet this module owns, after the lids.
const POT_CELL: u16 = 0;
const BELL_CELL: u16 = 1;
const BOOK_CELL: u16 = 2;
const CONDUIT_CELL: u16 = 3;
const BEAM_CELL: u16 = 4;
const PORTAL_CELL: u16 = 5;
pub const CELLS: u16 = 6;
/// Beacons within this many blocks send up their beam.
const BEAM_RANGE: f64 = 192.0;
/// The beam texture is 16 by 16 and stacked this many times down two sheet cells.
const BEAM_STACK: u32 = 16;
/// The height of one repeat of the beam texture, in blocks.
const BEAM_REPEAT: f32 = 0.34;
/// The corners of the turning core from its middle, and half the side of the still shell
/// around it.
const BEAM_CORE: f32 = 0.2;
const BEAM_SHELL: f32 = 0.25;
const BEAM_SHELL_ALPHA: f32 = 0.125;
/// Degrees the core turns and repeats its texture climbs in one tick, and the core's turn at
/// game time zero. These and the repeat are fitted to 44 real frames, one per tick.
const BEAM_SPIN: f32 = -2.39;
const BEAM_PHASE: f32 = 36.0;
const BEAM_SCROLL: f32 = 0.2;
/// The blocks of a beacon's pyramid.
const PYRAMID: [&str; 5] = [
    "iron_block",
    "gold_block",
    "diamond_block",
    "emerald_block",
    "netherite_block",
];

pub fn start() -> u16 {
    lids::lid_end()
}

/// Where the players are whose nearness opens an enchanting table's book (a spectator does
/// not).
pub fn book_readers(world: &World, local: &LocalPlayer) -> Vec<[f32; 3]> {
    const SPECTATOR: i8 = 3;
    let own = (local.game_mode() != SPECTATOR).then(|| local.position().map(|v| v as f32));
    let others = world
        .entities
        .iter()
        .filter(|entity| world.entity_kind_name(entity.kind) == Some("minecraft:player"))
        .map(|entity| entity.position.map(|v| v as f32));
    own.into_iter().chain(others).collect()
}

/// The blocks a real client makes a block entity for without being told, which this module or
/// its beam needs to find.
pub fn tracked_states(registry: &BlockRegistry) -> FxHashSet<BlockState> {
    (0..registry.state_count() as BlockState)
        .filter(|&state| {
            registry.short_name(state).is_some_and(|name| {
                matches!(
                    name,
                    "decorated_pot"
                        | "bell"
                        | "enchanting_table"
                        | "lectern"
                        | "conduit"
                        | "beacon"
                        | "end_portal"
                        | "end_gateway"
                )
            })
        })
        .collect()
}

struct Ring {
    /// The direction the bell was hit from: 2 north, 3 south, 4 west, 5 east.
    from: u8,
    ticks: u32,
}

#[derive(Default)]
pub struct BlockThings {
    books: TableBooks,
    ringing: FxHashMap<[i32; 3], Ring>,
    loaded: [bool; CELLS as usize],
    uploads: Vec<(u16, Image)>,
    tables: Vec<[i32; 3]>,
    quads: Vec<MobQuad>,
}

impl BlockThings {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.uploads.drain(..)
    }

    /// A Block Event packet of a bell: event 1 is a ring from the side `param`.
    pub fn on_event(&mut self, at: [i32; 3], name: &str, event: u8, param: u8) {
        if name == "bell" && event == 1 && (self.ringing.len() < MAX_RINGING) {
            self.ringing.insert(
                at,
                Ring {
                    from: param,
                    ticks: 0,
                },
            );
        }
    }

    /// One client tick: the bells swing on.
    pub fn tick(&mut self) {
        self.ringing.retain(|_, ring| {
            ring.ticks += 1;
            ring.ticks < RING_TICKS
        });
    }

    /// Adds everything near `eye` to `mesh`. `readers` are the players a table's book turns to,
    /// `partial` the part of the current tick that has passed.
    #[allow(clippy::too_many_arguments)]
    pub fn fill(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        eye: [f64; 3],
        readers: &[[f32; 3]],
        partial: f32,
        game_ticks: f64,
        now: Instant,
        mesh: &mut EntityMeshV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let origin = mesh.origin();
        self.tables.clear();
        for (pos, entry) in world.block_entities_near(eye[0], eye[2], RANGE) {
            let Some(state) = world.block(pos[0], pos[1], pos[2]) else {
                continue;
            };
            let (Some(name), Some(info)) = (registry.short_name(state), registry.state(state))
            else {
                continue;
            };
            if !matches!(
                name,
                "decorated_pot"
                    | "bell"
                    | "enchanting_table"
                    | "lectern"
                    | "conduit"
                    | "end_portal"
                    | "end_gateway"
            ) {
                continue;
            }
            let distance: f64 = (0..3)
                .map(|i| (f64::from(pos[i]) + 0.5 - eye[i]).powi(2))
                .sum();
            if distance > RANGE * RANGE {
                continue;
            }
            let property = |key: &str| {
                info.properties
                    .iter()
                    .find(|(k, _)| k.as_ref() == key)
                    .map(|(_, v)| v.as_ref())
            };
            let corner = Vec3::new(
                (pos[0] - origin.x) as f32,
                (pos[1] - origin.y) as f32,
                (pos[2] - origin.z) as f32,
            );
            let sky = world.sky_light(pos[0], pos[1], pos[2]).unwrap_or(15);
            let block_light = world.block_light(pos[0], pos[1], pos[2]).unwrap_or(0);
            let brightness = f32::from(sky.max(block_light)) / 15.0;
            match name {
                "decorated_pot" => {
                    let Some(slot) = self.pot_cell(read) else {
                        continue;
                    };
                    let facing = property("facing").unwrap_or("north");
                    let tiles = sherd_tiles(entry.data.as_ref());
                    self.quads.clear();
                    self.quads.extend(
                        pot_base_quads()
                            .iter()
                            .map(|q| mob_quad(q, corner, [0.0, 0.0], CELL as f32)),
                    );
                    for (wall, &tile) in (POT_FACING..=POT_OPPOSITE).zip(&tiles) {
                        self.quads.push(mob_quad(
                            &pot_wall_quad(wall, facing),
                            corner,
                            tile_origin(tile),
                            CELL as f32,
                        ));
                    }
                    mesh.push(&self.quads, false, slot, [CELL; 2], brightness, false);
                }
                "bell" => {
                    let Some(slot) = self.png_cell(
                        BELL_CELL,
                        "assets/minecraft/textures/entity/bell/bell_body.png",
                        [32, 32],
                        read,
                    ) else {
                        continue;
                    };
                    let swing = self
                        .ringing
                        .get(&pos)
                        .map(|ring| bell_swing(ring.from, ring.ticks as f32 + partial));
                    self.quads.clear();
                    for quad in bell_quads() {
                        let mut quad = mob_quad(&quad, corner, [0.0, 0.0], 32.0);
                        if let Some(turn) = swing {
                            let pivot = corner + Vec3::from_array(BELL_PIVOT) / 16.0;
                            quad.corners = quad
                                .corners
                                .map(|c| pivot + turn.transform_vector3(c - pivot));
                            quad.normal = turn.transform_vector3(quad.normal);
                        }
                        self.quads.push(quad);
                    }
                    mesh.push(&self.quads, false, slot, [32, 32], brightness, false);
                }
                "conduit" => {
                    let Some(slot) = self.png_cell(
                        CONDUIT_CELL,
                        "assets/minecraft/textures/entity/conduit/base.png",
                        [32, 16],
                        read,
                    ) else {
                        continue;
                    };
                    self.quads.clear();
                    self.quads.extend(conduit_shell_quads().iter().map(|q| {
                        let mut quad = mob_quad(q, corner, [0.0, 0.0], 1.0);
                        quad.uvs = quad.uvs.map(|[u, v]| [u / 32.0, v / 16.0]);
                        quad
                    }));
                    mesh.push(&self.quads, false, slot, [32, 16], brightness, false);
                }
                "enchanting_table" => self.tables.push(pos),
                "end_portal" | "end_gateway" => {
                    let Some(slot) = self.portal_cell(read) else {
                        continue;
                    };
                    self.quads.clear();
                    portal_quads(name == "end_gateway", corner, pos, &mut self.quads);
                    mesh.push_flat(&self.quads, slot, [CELL; 2], [1.0; 4]);
                }
                "lectern" if property("has_book") == Some("true") => {
                    let turn = match property("facing").unwrap_or("north") {
                        "south" => 90.0f32,
                        "west" => 180.0,
                        "north" => 270.0,
                        _ => 0.0,
                    };
                    let base = Mat4::from_translation(corner + Vec3::new(0.5, LECTERN_HEIGHT, 0.5))
                        * Mat4::from_rotation_y(-turn.to_radians())
                        * Mat4::from_rotation_z(LECTERN_TILT.to_radians())
                        * Mat4::from_translation(Vec3::new(0.0, LECTERN_SHIFT, 0.0));
                    self.book(base, &LECTERN_OPEN, brightness, mesh, read);
                }
                _ => {}
            }
        }
        self.beams(world, registry, eye, game_ticks, mesh, read);
        let tables = std::mem::take(&mut self.tables);
        self.books.update(now, &tables, |centre| {
            nearest_reader(centre, readers.iter().copied())
        });
        for &pos in &tables {
            let Some((yaw, pose)) = self.books.pose(pos) else {
                continue;
            };
            let corner = Vec3::new(
                (pos[0] - origin.x) as f32,
                (pos[1] - origin.y) as f32,
                (pos[2] - origin.z) as f32,
            );
            // The book floats above the table, so it takes the light there.
            let sky = world.sky_light(pos[0], pos[1] + 1, pos[2]).unwrap_or(15);
            let block_light = world.block_light(pos[0], pos[1] + 1, pos[2]).unwrap_or(0);
            let brightness = f32::from(sky.max(block_light)) / 15.0;
            let base = table_book_base(corner, yaw, pose.time);
            self.book(base, &pose, brightness, mesh, read);
        }
        self.tables = tables;
    }

    /// The beams of the beacons near `eye` that stand on a pyramid and see the sky.
    fn beams(
        &mut self,
        world: &World,
        registry: &BlockRegistry,
        eye: [f64; 3],
        game_ticks: f64,
        mesh: &mut EntityMeshV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let origin = mesh.origin();
        let turn =
            (f64::from(BEAM_PHASE) + game_ticks * f64::from(BEAM_SPIN)).rem_euclid(360.0) as f32;
        let climb = (game_ticks * f64::from(BEAM_SCROLL)).rem_euclid(1.0) as f32;
        for (pos, _) in world.block_entities_near(eye[0], eye[2], BEAM_RANGE) {
            let is_beacon = world
                .block(pos[0], pos[1], pos[2])
                .and_then(|state| registry.short_name(state))
                == Some("beacon");
            if !is_beacon || !on_pyramid(world, registry, pos) {
                continue;
            }
            let segments = beam_segments(world, registry, pos);
            if segments.is_empty() {
                continue;
            }
            let Some(slot) = self.beam_cell(read) else {
                return;
            };
            let middle = Vec3::new(
                (pos[0] - origin.x) as f32 + 0.5,
                -origin.y as f32,
                (pos[2] - origin.z) as f32 + 0.5,
            );
            for segment in segments {
                let [r, g, b] = segment.color;
                let size = [16, 16 * BEAM_STACK];
                self.quads.clear();
                prism(middle, BEAM_CORE, turn, &segment, climb, &mut self.quads);
                mesh.push_flat(&self.quads, slot, size, [r, g, b, 1.0]);
                self.quads.clear();
                let corner = BEAM_SHELL * std::f32::consts::SQRT_2;
                prism(middle, corner, 45.0, &segment, climb, &mut self.quads);
                mesh.push_flat(&self.quads, slot, size, [r, g, b, BEAM_SHELL_ALPHA]);
            }
        }
    }

    fn beam_cell(&mut self, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Option<u16> {
        let slot = start() + BEAM_CELL;
        if !self.loaded[usize::from(BEAM_CELL)] {
            let tile =
                decode_png(&read("assets/minecraft/textures/entity/beacon_beam.png")?).ok()?;
            if tile.width != 16 || tile.height != 16 {
                return None;
            }
            let image = Image {
                width: 16,
                height: 16 * BEAM_STACK,
                rgba: tile.rgba.repeat(BEAM_STACK as usize),
            };
            self.uploads.push((slot, image));
            self.loaded[usize::from(BEAM_CELL)] = true;
        }
        Some(slot)
    }

    /// The portals' surface: a still picture of the jar's star field, its copies tinted and laid
    /// over a dark ground at several scales.
    fn portal_cell(&mut self, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Option<u16> {
        let slot = start() + PORTAL_CELL;
        if !self.loaded[usize::from(PORTAL_CELL)] {
            let stars =
                decode_png(&read("assets/minecraft/textures/entity/end_portal.png")?).ok()?;
            self.uploads.push((slot, portal_picture(&stars)));
            self.loaded[usize::from(PORTAL_CELL)] = true;
        }
        Some(slot)
    }

    fn book(
        &mut self,
        base: Mat4,
        pose: &BookPose,
        brightness: f32,
        mesh: &mut EntityMeshV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        let Some(slot) = self.png_cell(
            BOOK_CELL,
            "assets/minecraft/textures/entity/enchanting_table_book.png",
            BOOK_SIZE,
            read,
        ) else {
            return;
        };
        self.quads.clear();
        let [w, h] = BOOK_SIZE.map(|side| side as f32);
        self.quads.extend(book_quads(base, pose).map(|face| {
            let [u0, v0, u1, v1] = face.uv;
            let [a, b, _, d] = face.corners;
            MobQuad {
                corners: face.corners,
                uvs: [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(|[u, v]| [u / w, v / h]),
                normal: (d - a).cross(b - a).normalize_or_zero(),
                part: "book",
                overlay: false,
                translucent: false,
            }
        }));
        mesh.push(&self.quads, false, slot, BOOK_SIZE, brightness, false);
    }

    /// The sheet cell holding the jar's texture at `path`, loaded on first use.
    fn png_cell(
        &mut self,
        cell: u16,
        path: &str,
        size: [u32; 2],
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) -> Option<u16> {
        let slot = start() + cell;
        if !self.loaded[usize::from(cell)] {
            let image = decode_png(&read(path)?).ok()?;
            if [image.width, image.height] != size {
                return None;
            }
            self.uploads.push((slot, image));
            self.loaded[usize::from(cell)] = true;
        }
        Some(slot)
    }

    /// The pot's cell: the base texture top left, the plain side and the patterns beside it.
    fn pot_cell(&mut self, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Option<u16> {
        let slot = start() + POT_CELL;
        if !self.loaded[usize::from(POT_CELL)] {
            let mut image = Image {
                width: CELL,
                height: CELL,
                rgba: vec![0; (CELL * CELL * 4) as usize],
            };
            let folder = "assets/minecraft/textures/entity/decorated_pot";
            let base = decode_png(&read(&format!("{folder}/decorated_pot_base.png"))?).ok()?;
            copy(&mut image, &base, [0, 0]);
            let side = decode_png(&read(&format!("{folder}/decorated_pot_side.png"))?).ok()?;
            copy(&mut image, &side, tile_origin(0).map(|v| v as u32));
            for (i, name) in PATTERNS.iter().enumerate() {
                let path = format!("{folder}/{name}_pottery_pattern.png");
                if let Some(pattern) = read(&path).and_then(|bytes| decode_png(&bytes).ok()) {
                    copy(&mut image, &pattern, tile_origin(i + 1).map(|v| v as u32));
                }
            }
            self.uploads.push((slot, image));
            self.loaded[usize::from(POT_CELL)] = true;
        }
        Some(slot)
    }
}

/// One stretch of a beam in one colour, from height `from` up to `to`.
struct Segment {
    from: i32,
    to: i32,
    color: [f32; 3],
}

/// Whether a full 3 by 3 layer of a pyramid's blocks lies right under the beacon.
fn on_pyramid(world: &World, registry: &BlockRegistry, at: [i32; 3]) -> bool {
    (-1..=1).all(|x| {
        (-1..=1).all(|z| {
            world
                .block(at[0] + x, at[1] - 1, at[2] + z)
                .and_then(|state| registry.short_name(state))
                .is_some_and(|name| PYRAMID.contains(&name))
        })
    })
}

/// The beam above a beacon: stained glass colours it (the first glass sets the colour, each
/// later one is mixed half and half), an opaque block other than bedrock stops it altogether.
fn beam_segments(world: &World, registry: &BlockRegistry, at: [i32; 3]) -> Vec<Segment> {
    let top = world.dimension.min_y + 16 * world.dimension.sections() as i32;
    let mut segments = vec![Segment {
        from: at[1] + 1,
        to: top,
        color: [1.0; 3],
    }];
    let mut tinted = false;
    for y in at[1] + 1..top {
        let Some(state) = world.block(at[0], y, at[2]) else {
            continue;
        };
        let Some(name) = registry.short_name(state) else {
            continue;
        };
        if let Some(dye) = glass_dye(name) {
            let last = segments.len() - 1;
            let before = segments[last].color;
            let color = if tinted {
                std::array::from_fn(|i| (before[i] + dye[i]) / 2.0)
            } else {
                dye
            };
            tinted = true;
            if before != color {
                segments[last].to = y;
                segments.push(Segment {
                    from: y,
                    to: top,
                    color,
                });
            }
        } else if name != "bedrock"
            && (name == "tinted_glass" || registry.render_class(state) == BlockRenderClass::Opaque)
        {
            return Vec::new();
        }
    }
    segments.retain(|segment| segment.to > segment.from);
    segments
}

fn glass_dye(name: &str) -> Option<[f32; 3]> {
    let color = name
        .strip_suffix("_stained_glass")
        .or_else(|| name.strip_suffix("_stained_glass_pane"))?;
    let index = DYE_NAMES.iter().position(|d| *d == color)?;
    let [_, r, g, b] = DYE_CLOTH[index].to_be_bytes();
    Some([r, g, b].map(|c| f32::from(c) / 255.0))
}

/// The four walls of a beam stretch: a square column whose corners lie `radius` from `middle`,
/// the first at `angle` degrees. The texture has climbed `climb` of one repeat.
fn prism(
    middle: Vec3,
    radius: f32,
    angle: f32,
    segment: &Segment,
    climb: f32,
    out: &mut Vec<MobQuad>,
) {
    let corner = |i: u8| {
        let a = (angle + 90.0 * f32::from(i)).to_radians();
        middle + Vec3::new(a.cos() * radius, 0.0, a.sin() * radius)
    };
    let mut y = segment.from as f32;
    let end = segment.to as f32;
    while y < end {
        // One piece reaches at most to where the stacked texture runs out.
        let phase = (y / BEAM_REPEAT - climb).rem_euclid(1.0);
        let repeats = ((end - y) / BEAM_REPEAT).min(BEAM_STACK as f32 - phase);
        let height = repeats * BEAM_REPEAT;
        let v_low = 1.0 - phase / BEAM_STACK as f32;
        let v_high = 1.0 - (phase + repeats) / BEAM_STACK as f32;
        for i in 0..4 {
            // Left and right as seen from outside.
            let (left, right) = (corner(i + 1), corner(i));
            out.push(MobQuad {
                corners: [
                    left + Vec3::Y * (y + height),
                    right + Vec3::Y * (y + height),
                    right + Vec3::Y * y,
                    left + Vec3::Y * y,
                ],
                uvs: [[0.0, v_high], [1.0, v_high], [1.0, v_low], [0.0, v_low]],
                normal: Vec3::Y,
                part: "beam",
                overlay: false,
                translucent: false,
            });
        }
        // Never less than a sliver, so the walk ends.
        y += height.max(0.01);
    }
}

/// The faces of a portal block: the two sides of an end portal's sheet, or the whole cube of a
/// gateway. Each block shows its own quarter of the picture so neighbours differ.
fn portal_quads(gateway: bool, corner: Vec3, pos: [i32; 3], out: &mut Vec<MobQuad>) {
    let (low, high) = if gateway { (0.0, 1.0) } else { (0.375, 0.75) };
    let quarter = |a: i32| a.rem_euclid(2) as f32 * 0.5;
    let (u, v) = (quarter(pos[0]), quarter(pos[2]));
    let uvs = [[u, v], [u + 0.5, v], [u + 0.5, v + 0.5], [u, v + 0.5]];
    let p = |x: f32, y: f32, z: f32| corner + Vec3::new(x, y, z);
    let mut face = |corners: [Vec3; 4]| {
        out.push(MobQuad {
            corners,
            uvs,
            normal: Vec3::Y,
            part: "portal",
            overlay: false,
            translucent: false,
        });
    };
    face([
        p(0., high, 0.),
        p(1., high, 0.),
        p(1., high, 1.),
        p(0., high, 1.),
    ]);
    face([
        p(0., low, 1.),
        p(1., low, 1.),
        p(1., low, 0.),
        p(0., low, 0.),
    ]);
    if gateway {
        face([p(0., 1., 1.), p(1., 1., 1.), p(1., 0., 1.), p(0., 0., 1.)]);
        face([p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 0.), p(1., 0., 0.)]);
        face([p(1., 1., 1.), p(1., 1., 0.), p(1., 0., 0.), p(1., 0., 1.)]);
        face([p(0., 1., 0.), p(0., 1., 1.), p(0., 0., 1.), p(0., 0., 0.)]);
    }
}

/// The dark ground with four tinted copies of the star field, each at its own scale and shift.
fn portal_picture(stars: &Image) -> Image {
    // (star texels per picture texel as a fraction, shift, colour)
    const LAYERS: [(u32, u32, [u32; 2], [u32; 3]); 4] = [
        (1, 1, [0, 0], [20, 110, 110]),
        (2, 1, [71, 33], [30, 60, 100]),
        (1, 1, [139, 97], [60, 45, 80]),
        (1, 4, [11, 201], [25, 85, 75]),
    ];
    const GROUND: [u32; 3] = [4, 14, 22];
    let mut rgba = Vec::with_capacity((CELL * CELL * 4) as usize);
    let complete = stars.width > 0
        && stars.height > 0
        && stars.rgba.len() == (stars.width * stars.height * 4) as usize;
    for y in 0..CELL {
        for x in 0..CELL {
            let mut color = GROUND;
            for &(times, per, shift, tint) in LAYERS.iter().filter(|_| complete) {
                let sx = (x * times / per + shift[0]) % stars.width;
                let sy = (y * times / per + shift[1]) % stars.height;
                let star = u32::from(stars.rgba[((sy * stars.width + sx) * 4) as usize]);
                for (c, t) in color.iter_mut().zip(tint) {
                    *c += t * star / 255;
                }
            }
            rgba.extend(color.map(|c| c.min(255) as u8));
            rgba.push(255);
        }
    }
    Image {
        width: CELL,
        height: CELL,
        rgba,
    }
}

/// Where tile `index` of the pot cell starts, in texels.
fn tile_origin(index: usize) -> [f32; 2] {
    [
        (32 + 16 * (index % POT_COLUMNS)) as f32,
        (16 * (index / POT_COLUMNS)) as f32,
    ]
}

/// The tiles of the pot's walls (back, left, right, front) from its `sherds` list; a brick or a
/// missing entry is the plain side.
fn sherd_tiles(data: Option<&Nbt>) -> [usize; 4] {
    let mut tiles = [0; 4];
    let Some(Nbt::List(sherds)) = data.and_then(|d| d.get("sherds")) else {
        return tiles;
    };
    for (tile, sherd) in tiles.iter_mut().zip(sherds) {
        let name = sherd.as_str().unwrap_or("");
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        if let Some(name) = name.strip_suffix("_pottery_sherd")
            && let Some(i) = PATTERNS.iter().position(|&p| p == name)
        {
            *tile = i + 1;
        }
    }
    tiles
}

/// Copies `from` into `to` at `at`; anything past the edge is dropped.
fn copy(to: &mut Image, from: &Image, at: [u32; 2]) {
    if from.rgba.len() != (from.width * from.height * 4) as usize {
        return;
    }
    let width = from.width.min(to.width.saturating_sub(at[0])) as usize * 4;
    for y in 0..from.height.min(to.height.saturating_sub(at[1])) {
        let src = (y * from.width * 4) as usize;
        let dst = (((at[1] + y) * to.width + at[0]) * 4) as usize;
        to.rgba[dst..dst + width].copy_from_slice(&from.rgba[src..src + width]);
    }
}

/// How the bell hit from `from` is turned `ticks` after the ring.
fn bell_swing(from: u8, ticks: f32) -> Mat4 {
    let angle = swing_angle(ticks);
    match from {
        2 => Mat4::from_rotation_x(-angle),
        3 => Mat4::from_rotation_x(angle),
        4 => Mat4::from_rotation_z(angle),
        _ => Mat4::from_rotation_z(-angle),
    }
}

/// The swing in radians: a sine that dies away over the ring. The period and the decay are a
/// least squares fit to the tilt of a rung bell in 56 real frames, one per tick.
fn swing_angle(ticks: f32) -> f32 {
    (ticks * std::f32::consts::TAU / SWING_PERIOD).sin() / (SWING_DAMPING + SWING_GROWTH * ticks)
}

/// A shape face as an entity quad: its texture starts at `shift` in a sheet texture `size`
/// texels wide and high.
fn mob_quad(quad: &ShapeQuad, corner: Vec3, shift: [f32; 2], size: f32) -> MobQuad {
    let at = |i: usize| corner + Vec3::from_array(quad.corners[i]) / 16.0;
    let uv = |i: usize| [quad.uvs[i][0] + shift[0], quad.uvs[i][1] + shift[1]].map(|v| v / size);
    let corners = [at(0), at(3), at(2), at(1)];
    let normal = (corners[3] - corners[0])
        .cross(corners[2] - corners[0])
        .normalize_or_zero();
    MobQuad {
        corners,
        uvs: [uv(0), uv(3), uv(2), uv(1)],
        normal,
        part: "block",
        overlay: false,
        translucent: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sherds_name_the_pots_walls_in_order() {
        let sherd = |name: &str| Nbt::String(name.into());
        let data = Nbt::Compound(vec![(
            "sherds".into(),
            Nbt::List(vec![
                sherd("minecraft:angler_pottery_sherd"),
                sherd("minecraft:brick"),
                sherd("minecraft:snort_pottery_sherd"),
            ]),
        )]);
        assert_eq!(sherd_tiles(Some(&data)), [1, 0, 23, 0]);
        assert_eq!(sherd_tiles(None), [0; 4]);
    }

    #[test]
    fn a_bell_swings_away_from_the_hit_and_comes_to_rest() {
        assert_eq!(swing_angle(0.0), 0.0);
        assert!(swing_angle(5.0) > swing_angle(25.0));
        assert!(swing_angle(15.0) < 0.0);
        // Hit from the north, the bottom goes south first.
        let bottom = bell_swing(2, 5.0).transform_vector3(-Vec3::Y);
        assert!(bottom.z > 0.0);
        let bottom = bell_swing(4, 5.0).transform_vector3(-Vec3::Y);
        assert!(bottom.x > 0.0);
    }

    #[test]
    fn a_beam_piece_never_runs_past_the_stacked_texture() {
        let segment = Segment {
            from: 65,
            to: 320,
            color: [1.0; 3],
        };
        let mut quads = Vec::new();
        prism(Vec3::ZERO, BEAM_CORE, 0.0, &segment, 0.7, &mut quads);
        assert!(!quads.is_empty());
        for quad in &quads {
            assert!(quad.uvs.iter().all(|[_, v]| (-1e-4..=1.0001).contains(v)));
        }
        let top = quads.iter().flat_map(|q| q.corners).map(|c| c.y);
        assert!((top.fold(0.0, f32::max) - 320.0).abs() < 0.02);
    }
}
