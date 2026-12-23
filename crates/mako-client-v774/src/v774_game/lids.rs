//! Chest lids that swing open: chests, trapped chests and ender chests (single and double).
//!
//! A Block Event packet (event 1, the number of players holding the chest open) starts a
//! `LidAnimation`. While one runs, the chunk mesh draws the chest without its lid (the world
//! marks it lidless) and this pass draws the lid and latch swung by the eased angle, with the
//! chest's own jar texture in a fixed cell of the entity sheet. When the lid is shut again the
//! chunk mesh gets the whole chest back. Chests nobody opened are never touched.

use glam::Vec3;
use mako_assets::{Image, decode_png};
use mako_render::v774::block_entities::{
    ChestLid, ShapeQuad, ShulkerLid, chest_lid_of, is_chest, is_shulker, lid_quads_into,
    shulker_lid_of, shulker_lid_quads_into,
};
use mako_render::v774::{EntityMeshV774, MobQuad, SHEET_SLOTS};
use mako_world_v774::lid::{LidAnimation, lid_angle};
use mako_world_v774::{BlockRegistry, World};
use rustc_hash::FxHashMap;

const TEXTURE: f32 = 64.0;
/// Lids within this many blocks are drawn.
const RANGE: f64 = 64.0;
/// The chest textures a lid can use, one cell each.
const TEXTURES: [&str; 7] = [
    "entity/chest/normal",
    "entity/chest/normal_left",
    "entity/chest/normal_right",
    "entity/chest/trapped",
    "entity/chest/trapped_left",
    "entity/chest/trapped_right",
    "entity/chest/ender",
];
/// Cells for the shulker box textures (the default one and the sixteen colours), after the
/// chests'.
const SHULKER_CELLS: usize = 17;
/// The block event that sets the number of players holding a chest open.
const EVENT_VIEWERS: u8 = 1;
/// Chests animating at once; further events are ignored.
const MAX_ACTIVE: usize = 1024;

/// The first texture cell of the lids, right after the banners.
pub fn lid_start() -> u16 {
    super::maps::maps_end()
}

/// The first cell after the lids.
pub fn lid_end() -> u16 {
    lid_start() + (TEXTURES.len() + SHULKER_CELLS) as u16
}

enum Lid {
    Chest(ChestLid),
    Shulker(ShulkerLid),
}

struct Active {
    anim: LidAnimation,
    lid: Lid,
}

#[derive(Default)]
pub struct Lids {
    active: FxHashMap<[i32; 3], Active>,
    loaded: [bool; TEXTURES.len()],
    /// The cell of each shulker texture asked for so far.
    shulker_cells: Vec<(String, u16)>,
    /// The shot harness draws every lid at this openness.
    forced: Option<f32>,
    uploads: Vec<(u16, Image)>,
    shape: Vec<ShapeQuad>,
    quads: Vec<MobQuad>,
}

impl Lids {
    pub fn clear(&mut self) {
        self.active.clear();
        self.loaded = [false; TEXTURES.len()];
        self.shulker_cells.clear();
        self.uploads.clear();
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.uploads.drain(..)
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// A Block Event packet. Returns true when the block at `at` needs meshing again.
    pub fn on_event(
        &mut self,
        world: &mut World,
        registry: &BlockRegistry,
        at: [i32; 3],
        event: u8,
        param: u8,
        block_id: i32,
    ) -> bool {
        if event != EVENT_VIEWERS {
            return false;
        }
        let Some(state) = world.block(at[0], at[1], at[2]) else {
            return false;
        };
        if registry.block_protocol_id(state) != Some(block_id) {
            return false;
        }
        if let Some(active) = self.active.get_mut(&at) {
            active.anim.set_users(param);
            return false;
        }
        let (Some(block), Some(info)) = (registry.block(state), registry.state(state)) else {
            return false;
        };
        if param == 0 || self.active.len() >= MAX_ACTIVE {
            return false;
        }
        let lid = if is_shulker(&block.short_name) {
            shulker_lid_of(&block.short_name, &info.properties).map(Lid::Shulker)
        } else if is_chest(&block.short_name) {
            chest_lid_of(&block.short_name, &info.properties).map(Lid::Chest)
        } else {
            None
        };
        let Some(lid) = lid else {
            return false;
        };
        let mut anim = LidAnimation::new();
        anim.set_users(param);
        self.active.insert(at, Active { anim, lid });
        world.set_lidless(at, true)
    }

    /// One client tick: moves every lid and hands the chests whose lid shut (or that were
    /// replaced) back to the chunk mesh; their positions go to `dirty`.
    pub fn tick(&mut self, world: &mut World, registry: &BlockRegistry, dirty: &mut Vec<[i32; 3]>) {
        self.active.retain(|&at, active| {
            let still_chest = world
                .block(at[0], at[1], at[2])
                .and_then(|state| registry.short_name(state))
                .is_some_and(|name| is_chest(name) || is_shulker(name));
            if still_chest {
                active.anim.tick();
            }
            if still_chest && !active.anim.at_rest() {
                return true;
            }
            if world.set_lidless(at, false) {
                dirty.push(at);
            }
            false
        });
    }

    /// Adds the swinging lids near `eye` to `mesh`; `partial` is how far the client is into
    /// the current tick.
    /// The shot harness: draw every lid at `openness` (dev comparisons with real frames).
    #[cfg(feature = "dev")]
    pub fn force_openness(&mut self, openness: Option<f32>) {
        self.forced = openness;
    }

    pub fn fill(
        &mut self,
        world: &World,
        eye: [f64; 3],
        partial: f32,
        mesh: &mut EntityMeshV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    ) {
        debug_assert!(
            usize::from(lid_start()) + TEXTURES.len() + SHULKER_CELLS <= usize::from(SHEET_SLOTS)
        );
        let origin = mesh.origin();
        for (&at, active) in &self.active {
            let (dx, dy, dz) = (
                f64::from(at[0]) + 0.5 - eye[0],
                f64::from(at[1]) + 0.5 - eye[1],
                f64::from(at[2]) + 0.5 - eye[2],
            );
            if dx * dx + dy * dy + dz * dz > RANGE * RANGE {
                continue;
            }
            let openness = self.forced.unwrap_or_else(|| active.anim.openness(partial));
            let slot = match &active.lid {
                Lid::Chest(lid) => {
                    let Some(index) = TEXTURES.iter().position(|t| *t == lid.texture) else {
                        continue;
                    };
                    if !self.loaded[index] {
                        self.loaded[index] = true;
                        let path = format!("assets/minecraft/textures/{}.png", TEXTURES[index]);
                        if let Some(image) = read(&path).and_then(|bytes| decode_png(&bytes).ok()) {
                            self.uploads.push((lid_start() + index as u16, image));
                        }
                    }
                    let angle = lid_angle(openness);
                    lid_quads_into(&mut self.shape, lid, angle);
                    lid_start() + index as u16
                }
                Lid::Shulker(lid) => {
                    let known = self.shulker_cells.iter().find(|(t, _)| *t == lid.texture);
                    let slot = if let Some((_, slot)) = known {
                        *slot
                    } else {
                        if self.shulker_cells.len() >= SHULKER_CELLS {
                            continue;
                        }
                        let slot = lid_start() + (TEXTURES.len() + self.shulker_cells.len()) as u16;
                        self.shulker_cells.push((lid.texture.clone(), slot));
                        let path = format!("assets/minecraft/textures/{}.png", lid.texture);
                        if let Some(image) = read(&path).and_then(|bytes| decode_png(&bytes).ok()) {
                            log::info!("shulker lid texture {path} into cell {slot}");
                            self.uploads.push((slot, image));
                        } else {
                            log::warn!("shulker lid texture {path} not readable");
                        }
                        slot
                    };
                    let progress = openness;
                    shulker_lid_quads_into(&mut self.shape, lid, progress);
                    slot
                }
            };
            let corner = Vec3::new(
                (at[0] - origin.x) as f32,
                (at[1] - origin.y) as f32,
                (at[2] - origin.z) as f32,
            );
            self.quads.clear();
            self.quads
                .extend(self.shape.iter().map(|q| mob_quad(q, corner)));
            let sky = world.sky_light(at[0], at[1], at[2]).unwrap_or(15);
            let light = sky.max(world.block_light(at[0], at[1], at[2]).unwrap_or(0));
            let brightness = f32::from(light) / 15.0;
            mesh.push(
                &self.quads,
                false,
                slot,
                [TEXTURE as u32; 2],
                brightness,
                false,
            );
        }
    }
}

/// A shape quad (block pixels, counter-clockwise from outside) as an entity quad (blocks,
/// clockwise from outside) with `corner` the block's position in the mesh's space.
fn mob_quad(quad: &ShapeQuad, corner: Vec3) -> MobQuad {
    let at = |i: usize| corner + Vec3::from_array(quad.corners[i]) / 16.0;
    let uv = |i: usize| quad.uvs[i].map(|v| v / TEXTURE);
    let corners = [at(0), at(3), at(2), at(1)];
    let normal = (corners[3] - corners[0])
        .cross(corners[2] - corners[0])
        .normalize_or_zero();
    MobQuad {
        corners,
        uvs: [uv(0), uv(3), uv(2), uv(1)],
        normal,
        part: "lid",
        overlay: false,
        translucent: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cells_fit_in_the_sheet() {
        assert!(
            usize::from(lid_start()) + TEXTURES.len() + SHULKER_CELLS <= usize::from(SHEET_SLOTS)
        );
    }

    #[test]
    fn every_chest_texture_has_a_cell() {
        let lid = chest_lid_of("chest", &[("type".into(), "left".into())]).unwrap();
        assert!(TEXTURES.contains(&lid.texture));
        for name in ["trapped_chest", "ender_chest"] {
            let lid = chest_lid_of(name, &[]).unwrap();
            assert!(TEXTURES.contains(&lid.texture), "{name}");
        }
    }
}
