use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};

use mako_assets::{BlockAtlas, Blockstate, Dir, Variant, bake_variants, blockstate_path};
use mako_world_v774::position::{JavaRandom, block_offset, position_seed};
use mako_world_v774::{BlockRegistry, BlockRenderClass, BlockState};

use super::block_entities;
use crate::mesher::{PASS_CUTOUT, PASS_OPAQUE, PASS_TRANSLUCENT};
use crate::vertex::{MODEL_BIAS, MODEL_FRACTION_BITS, MODEL_NO_SHADE, POS_SCALE};

pub const MAX_V774_TILES: usize = 4096;
pub const NO_CULL: u8 = 6;
const NO_MODEL: u32 = u32::MAX;
const UNITS_PER_STEP: f32 = 8.0;
const UV_STEPS: f32 = 4.0;
const MAX_UV: f32 = 16.0;
const BLOCK_UNITS: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TintKind {
    None,
    Grass,
    Foliage,
    /// The dry foliage map (leaf litter).
    DryFoliage,
    Water,
    /// Fixed colours: birch and spruce leaves and the lily pad.
    Birch,
    Spruce,
    LilyPad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V774Quad {
    pub corners: [[u16; 3]; 4],
    pub uvs: [[u8; 2]; 4],
    pub tile: u16,
    pub tint_index: i8,
    pub cull: u8,
    pub shade: u8,
    pub normal: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct V774Model {
    start: u32,
    len: u32,
    box_start: u32,
    box_len: u32,
    pub ambient_occlusion: bool,
    pub pass: u8,
    pub occludes: bool,
    /// Every face of the model is hidden when all six neighbours occlude.
    pub enclosed: bool,
    pub is_leaves: bool,
    /// Whether a cell of this block darkens the corners next to it.
    pub shades: bool,
    pub is_liquid: bool,
    pub is_translucent: bool,
    pub tint_kind: TintKind,
    pub particle: u16,
}

/// The fluid in a cell: its kind, its amount (1 to 8, a source and falling fluid are 8) and
/// whether it falls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fluid {
    pub lava: bool,
    pub amount: u8,
    pub falling: bool,
}

impl Fluid {
    const WATER_SOURCE: Fluid = Fluid {
        lava: false,
        amount: 8,
        falling: false,
    };

    fn from_level(lava: bool, level: u8) -> Self {
        let amount = if level == 0 || level >= 8 {
            8
        } else {
            8 - level
        };
        Self {
            lava,
            amount,
            falling: level >= 8,
        }
    }

    /// The fluid's own surface height in blocks, without the fluid above it.
    pub fn own_height(self) -> f32 {
        f32::from(self.amount) / 9.0
    }
}

/// One part of a model that differs with the block's position: the models it picks between,
/// each with the sum of the weights up to it.
#[derive(Debug)]
struct Choice {
    upto: Box<[(i32, u32)]>,
}

/// A state whose blocks don't all look alike.
#[derive(Debug)]
struct Placed {
    /// Multipart states seed every part with one number drawn from the position's.
    reseed: bool,
    parts: Box<[Choice]>,
}

/// Added to a block's height before its model is picked. Zero in play; the screenshot harness
/// builds its world lower than the real client's and sets the difference.
pub static PICK_Y_OFFSET: AtomicI32 = AtomicI32::new(0);

const NOT_PLACED: u32 = u32::MAX;

#[derive(Debug)]
pub struct ModelSetV774 {
    placed: Vec<Placed>,
    /// Each state's entry in `placed`, or `NOT_PLACED`.
    state_to_placed: Vec<u32>,
    /// States whose model and outline shift inside the cell with the position.
    shifted: Vec<bool>,
    quads: Vec<V774Quad>,
    boxes: Vec<[[f32; 3]; 2]>,
    models: Vec<V774Model>,
    state_to_model: Vec<u32>,
    /// For a state that holds water without being water (waterlogged blocks, kelp, seagrass), the
    /// water model drawn in its cell as well.
    state_to_water: Vec<u32>,
    /// A chest state's model without the lid, drawn while the lid swings as its own entity.
    lidless: HashMap<u32, u32>,
    textures: Vec<String>,
    /// Per state: 0 for no fluid, else 1 + the fluid's level property, plus 32 for lava.
    fluids: Vec<u8>,
    /// Per state: `EMITS` and `EMISSIVE`.
    lights: Vec<u8>,
    /// Still and flowing tiles of water and lava.
    fluid_tiles: [[u16; 2]; 2],
}

impl Default for ModelSetV774 {
    fn default() -> Self {
        Self::empty()
    }
}

impl ModelSetV774 {
    pub fn empty() -> Self {
        Self {
            placed: Vec::new(),
            state_to_placed: Vec::new(),
            shifted: Vec::new(),
            quads: Vec::new(),
            boxes: Vec::new(),
            models: Vec::new(),
            state_to_model: Vec::new(),
            state_to_water: Vec::new(),
            lidless: Default::default(),
            textures: vec!["stone".to_string()],
            fluids: Vec::new(),
            lights: Vec::new(),
            fluid_tiles: [[0; 2]; 2],
        }
    }

    pub fn build(registry: &BlockRegistry, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Self {
        let mut set = Self {
            placed: Vec::new(),
            state_to_placed: vec![NOT_PLACED; registry.state_count()],
            shifted: vec![false; registry.state_count()],
            quads: Vec::new(),
            boxes: Vec::new(),
            models: Vec::new(),
            state_to_model: vec![NO_MODEL; registry.state_count()],
            state_to_water: vec![NO_MODEL; registry.state_count()],
            lidless: Default::default(),
            textures: vec!["stone".to_string()],
            fluids: vec![0; registry.state_count()],
            lights: vec![0; registry.state_count()],
            fluid_tiles: [[0; 2]; 2],
        };
        let mut builder = Builder {
            states: HashMap::new(),
            baked: HashMap::new(),
            tile_map: HashMap::from([("stone".to_string(), 0u16)]),
            entity_models: HashMap::new(),
            clear_pixels: HashMap::new(),
        };

        for state_id in 0..registry.state_count() as u32 {
            if registry.is_air(state_id) {
                continue;
            }
            let Some(info) = registry.state(state_id) else {
                continue;
            };
            let Some(entry) = registry.block(state_id) else {
                continue;
            };
            set.lights[state_id as usize] = light_flags(&entry.short_name, &info.properties);
            let model_idx = if entry.render_class == BlockRenderClass::Liquid {
                let level = info
                    .properties
                    .iter()
                    .find(|(k, _)| k.as_ref() == "level")
                    .map_or("0", |(_, v)| v.as_ref());
                let lava = entry.short_name == "lava";
                set.fluids[state_id as usize] =
                    1 + level.parse::<u8>().unwrap_or(0).min(15) + if lava { 32 } else { 0 };
                builder.liquid(&mut set, &entry.short_name, level)
            } else if let Some(shape) =
                block_entities::shape_of(&entry.short_name, &info.properties)
            {
                builder.entity_model(&mut set, &entry.short_name, &info.properties, shape)
            } else {
                builder.block_model(
                    &mut set,
                    read,
                    &entry.short_name,
                    entry.render_class,
                    &info.properties,
                )
            };
            if let Some(idx) = model_idx {
                set.state_to_model[state_id as usize] = idx;
            }
            set.shifted[state_id as usize] = block_offset(&entry.short_name, 0, 0) != [0.0; 3];
            if let Some(placed) = builder.placed_model(
                &mut set,
                read,
                &entry.short_name,
                entry.render_class,
                &info.properties,
            ) {
                set.state_to_placed[state_id as usize] = set.placed.len() as u32;
                set.placed.push(placed);
            }
            // Waterlogged blocks and the plants that always grow in water hold a water source.
            let holds_water = entry.render_class != BlockRenderClass::Liquid
                && (matches!(
                    entry.short_name.as_str(),
                    "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass"
                ) || info
                    .properties
                    .iter()
                    .any(|(k, v)| k.as_ref() == "waterlogged" && v.as_ref() == "true"));
            if holds_water && let Some(water) = builder.liquid(&mut set, "water", "0") {
                set.state_to_water[state_id as usize] = water;
            }
            if let Some(shape) =
                block_entities::lidless_shape_of(&entry.short_name, &info.properties)
            {
                let name = format!("{}-lidless", entry.short_name);
                if let Some(idx) = builder.entity_model(&mut set, &name, &info.properties, shape) {
                    set.lidless.insert(state_id, idx);
                }
            }
        }
        for (slot, name) in ["water_still", "water_flow", "lava_still", "lava_flow"]
            .into_iter()
            .enumerate()
        {
            set.fluid_tiles[slot / 2][slot % 2] = builder.tile(&mut set, name).unwrap_or(0);
        }
        set
    }

    /// The fluid in a cell of this state: water for waterlogged blocks and water plants.
    pub fn fluid(&self, state: BlockState) -> Option<Fluid> {
        if self
            .state_to_water
            .get(state as usize)
            .is_some_and(|&slot| slot != NO_MODEL)
        {
            return Some(Fluid::WATER_SOURCE);
        }
        let code = *self.fluids.get(state as usize)?;
        (code != 0).then(|| Fluid::from_level(code & 32 != 0, (code - 1) & 15))
    }

    /// The still and the flowing tile of water or lava.
    pub fn fluid_tiles(&self, lava: bool) -> [u16; 2] {
        self.fluid_tiles[usize::from(lava)]
    }

    /// The water model drawn inside a waterlogged block or a water plant, if the state holds water.
    pub fn water_model(&self, state: BlockState) -> Option<&V774Model> {
        let slot = *self.state_to_water.get(state as usize)?;
        self.models.get(slot as usize)
    }

    /// Whether the cell is full of water: a water block or a state that holds water.
    pub fn holds_water(&self, state: BlockState) -> bool {
        self.water_model(state).is_some()
            || self
                .model(state)
                .is_some_and(|m| m.is_liquid && m.is_translucent)
    }

    /// Whether the block gives off light: such blocks are lit flat, without corner shading.
    pub fn emits(&self, state: BlockState) -> bool {
        self.light_flags(state) & EMITS != 0
    }

    /// Whether the block is drawn at full brightness whatever the light around it.
    pub fn emissive(&self, state: BlockState) -> bool {
        self.light_flags(state) & EMISSIVE != 0
    }

    fn light_flags(&self, state: BlockState) -> u8 {
        self.lights.get(state as usize).copied().unwrap_or(0)
    }

    pub fn model(&self, state: BlockState) -> Option<&V774Model> {
        let slot = *self.state_to_model.get(state as usize)?;
        self.models.get(slot as usize)
    }

    /// The models a block of this state at `at` is made of, when they depend on where it is;
    /// otherwise [`ModelSetV774::model`] is the whole block.
    pub fn placed_models(
        &self,
        state: BlockState,
        at: [i32; 3],
    ) -> Option<impl Iterator<Item = &V774Model>> {
        let index = *self.state_to_placed.get(state as usize)?;
        let placed = self.placed.get(index as usize)?;
        let y = at[1].wrapping_add(PICK_Y_OFFSET.load(Ordering::Relaxed));
        let mut seed = position_seed(at[0], y, at[2]);
        if placed.reseed {
            seed = JavaRandom::new(seed).next_long();
        }
        Some(placed.parts.iter().filter_map(move |part| {
            let total = part.upto.last()?.0;
            let pick = JavaRandom::new(seed).next_int(total);
            let (_, model) = part.upto.iter().find(|(upto, _)| pick < *upto)?;
            self.models.get(*model as usize)
        }))
    }

    /// How far a block of this state at `at` sits from the middle of its cell, in blocks.
    pub fn offset(&self, registry: &BlockRegistry, state: BlockState, at: [i32; 3]) -> [f32; 3] {
        if !self.shifted.get(state as usize).copied().unwrap_or(false) {
            return [0.0; 3];
        }
        registry.block(state).map_or([0.0; 3], |entry| {
            block_offset(&entry.short_name, at[0], at[2]).map(|v| v as f32)
        })
    }

    /// The model of a chest state with its lid left out, `None` for other states.
    pub fn lidless_model(&self, state: BlockState) -> Option<&V774Model> {
        let slot = *self.lidless.get(&state)?;
        self.models.get(slot as usize)
    }

    pub fn quads(&self, model: &V774Model) -> &[V774Quad] {
        &self.quads[model.start as usize..(model.start + model.len) as usize]
    }

    /// The model's element boxes as `[min, max]` in block units, empty for
    /// liquids.
    pub fn boxes(&self, model: &V774Model) -> &[[[f32; 3]; 2]] {
        &self.boxes[model.box_start as usize..(model.box_start + model.box_len) as usize]
    }

    /// The model's faces as four corners in block units.
    pub fn faces(&self, model: &V774Model) -> impl Iterator<Item = [[f32; 3]; 4]> + '_ {
        let scale = (POS_SCALE << MODEL_FRACTION_BITS) as f32;
        self.quads(model).iter().map(move |quad| {
            quad.corners
                .map(|c| c.map(|v| (f32::from(v) - MODEL_BIAS as f32) / scale))
        })
    }

    pub fn textures(&self) -> &[String] {
        &self.textures
    }

    pub fn model_count(&self) -> usize {
        self.models.len()
    }

    pub fn quad_count(&self) -> usize {
        self.quads.len()
    }

    pub fn tile_table(&self, atlas: &BlockAtlas, fancy: bool) -> Vec<[f32; 4]> {
        let rect = |name: &str| atlas.tiles.get(name).map(|r| [r.u0, r.v0, r.u1, r.v1]);
        let fallback = rect("stone")
            .or_else(|| {
                atlas
                    .tiles
                    .values()
                    .next()
                    .map(|r| [r.u0, r.v0, r.u1, r.v1])
            })
            .unwrap_or([0.0, 0.0, 1.0, 1.0]);
        self.textures
            .iter()
            .map(|name| {
                let chosen = if !fancy && (name.starts_with("leaves_") || name.ends_with("_leaves"))
                {
                    rect(&format!("{name}_opaque")).or_else(|| rect(name))
                } else {
                    rect(name)
                };
                chosen.unwrap_or(fallback)
            })
            .collect()
    }
}

const EMITS: u8 = 1;
const EMISSIVE: u8 = 2;

/// Which blocks give off light (the Minecraft Wiki's light table) and which render emissive.
fn light_flags(name: &str, properties: &[(Box<str>, Box<str>)]) -> u8 {
    let property = |key: &str| {
        properties
            .iter()
            .find(|(k, _)| k.as_ref() == key)
            .map(|(_, v)| v.as_ref())
    };
    if name == "magma_block" {
        return EMITS | EMISSIVE;
    }
    if name.ends_with("sculk_sensor") {
        let active = property("sculk_sensor_phase") == Some("active");
        return EMITS | if active { EMISSIVE } else { 0 };
    }
    let lit = property("lit");
    let emits = match name {
        "redstone_torch" | "redstone_wall_torch" => lit != Some("false"),
        "cave_vines" | "cave_vines_plant" => property("berries") == Some("true"),
        "respawn_anchor" => property("charges") != Some("0"),
        "sea_pickle" => property("waterlogged") == Some("true"),
        "light" => property("level") != Some("0"),
        "trial_spawner" => property("trial_spawner_state") != Some("inactive"),
        "furnace"
        | "blast_furnace"
        | "smoker"
        | "redstone_lamp"
        | "campfire"
        | "soul_campfire"
        | "redstone_ore"
        | "deepslate_redstone_ore" => lit == Some("true"),
        "torch"
        | "wall_torch"
        | "soul_torch"
        | "soul_wall_torch"
        | "copper_torch"
        | "copper_wall_torch"
        | "fire"
        | "soul_fire"
        | "lava"
        | "glowstone"
        | "shroomlight"
        | "end_rod"
        | "beacon"
        | "conduit"
        | "end_gateway"
        | "end_portal"
        | "nether_portal"
        | "crying_obsidian"
        | "glow_lichen"
        | "brewing_stand"
        | "brown_mushroom"
        | "dragon_egg"
        | "end_portal_frame"
        | "ender_chest"
        | "enchanting_table"
        | "amethyst_cluster"
        | "large_amethyst_bud"
        | "medium_amethyst_bud"
        | "small_amethyst_bud"
        | "sculk_catalyst"
        | "vault"
        | "firefly_bush" => true,
        _ if name.ends_with("candle") || name.ends_with("candle_cake") => lit == Some("true"),
        _ if name.ends_with("copper_bulb") => lit == Some("true"),
        _ => name.ends_with("lantern") || name.ends_with("froglight"),
    };
    if emits { EMITS } else { 0 }
}

/// Full collision cubes that are not opaque but still darken corners, glass excepted.
fn shades_though_clear(name: &str) -> bool {
    matches!(
        name,
        "ice" | "frosted_ice" | "slime_block" | "beacon" | "spawner" | "trial_spawner" | "vault"
    )
}

#[derive(Hash, PartialEq, Eq)]
struct BakeKey {
    short_name: String,
    render_class: u8,
    variants: Vec<Variant>,
}

struct Builder {
    states: HashMap<String, Option<Blockstate>>,
    baked: HashMap<BakeKey, Option<u32>>,
    tile_map: HashMap<String, u16>,
    entity_models: HashMap<String, u32>,
    /// Whether a block texture (animation strips included) has fully clear pixels.
    clear_pixels: HashMap<String, bool>,
}

impl Builder {
    /// Whether the block texture `name` has a fully transparent pixel, so a solid class block
    /// that uses it (a campfire's flames, a sculk sensor's tendrils, a candle) needs alpha
    /// testing or the clear pixels draw black.
    fn has_clear_pixels(
        &mut self,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        name: &str,
    ) -> bool {
        if let Some(&known) = self.clear_pixels.get(name) {
            return known;
        }
        let clear = read(&format!("assets/minecraft/textures/block/{name}.png"))
            .and_then(|bytes| mako_assets::decode_png(&bytes).ok())
            .is_some_and(|image| image.rgba.iter().skip(3).step_by(4).any(|a| *a == 0));
        self.clear_pixels.insert(name.to_string(), clear);
        clear
    }

    /// A chest or bed, built in code because the game draws it as a block
    /// entity.
    fn entity_model(
        &mut self,
        set: &mut ModelSetV774,
        short_name: &str,
        properties: &[(Box<str>, Box<str>)],
        shape: block_entities::Shape,
    ) -> Option<u32> {
        let key = format!("{short_name}{properties:?}");
        if let Some(&found) = self.entity_models.get(&key) {
            return Some(found);
        }
        let tile = self.tile(set, &shape.texture)?;
        let start = set.quads.len() as u32;
        let texture_units = shape.size.map(|side| side / MAX_UV);
        for quad in &shape.quads {
            set.quads.push(V774Quad {
                corners: quad.corners.map(|p| p.map(quantise_position)),
                uvs: quad.uvs.map(|uv| {
                    [
                        quantise_uv(uv[0] / texture_units[0]),
                        quantise_uv(uv[1] / texture_units[1]),
                    ]
                }),
                tile,
                tint_index: -1,
                cull: NO_CULL,
                shade: quad.direction,
                normal: quad.direction,
            });
        }
        let box_start = set.boxes.len() as u32;
        set.boxes.extend(
            shape
                .boxes
                .iter()
                .map(|[lo, hi]| [lo.map(|v| v / BLOCK_UNITS), hi.map(|v| v / BLOCK_UNITS)]),
        );
        let index = set.models.len() as u32;
        set.models.push(V774Model {
            start,
            len: set.quads.len() as u32 - start,
            box_start,
            box_len: set.boxes.len() as u32 - box_start,
            ambient_occlusion: false,
            pass: PASS_CUTOUT as u8,
            occludes: false,
            enclosed: false,
            is_leaves: false,
            shades: false,
            is_liquid: false,
            is_translucent: false,
            tint_kind: TintKind::None,
            particle: tile,
        });
        self.entity_models.insert(key, index);
        Some(index)
    }

    fn tile(&mut self, set: &mut ModelSetV774, name: &str) -> Option<u16> {
        if let Some(&id) = self.tile_map.get(name) {
            return Some(id);
        }
        if set.textures.len() >= MAX_V774_TILES {
            log::warn!("v774 block model: no tile left for {name}");
            return None;
        }
        let id = set.textures.len() as u16;
        set.textures.push(name.to_string());
        self.tile_map.insert(name.to_string(), id);
        Some(id)
    }

    fn liquid(&mut self, set: &mut ModelSetV774, short_name: &str, level: &str) -> Option<u32> {
        let is_water = matches!(short_name, "water" | "bubble_column");
        let top = if level == "0" { 14.0 } else { 16.0 };
        let tex = if is_water {
            "water_still"
        } else {
            "lava_still"
        };
        let key = BakeKey {
            short_name: format!("__liquid:{short_name}:{top}"),
            render_class: 4,
            variants: Vec::new(),
        };
        if let Some(found) = self.baked.get(&key) {
            return *found;
        }
        let tile = self.tile(set, tex)?;
        let start = set.quads.len() as u32;
        const LIQUID_CORNERS: [[[f32; 3]; 4]; 6] = [
            [
                [0.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            [
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
            ],
            [
                [1.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            [
                [0.0, 1.0, 1.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
            ],
            [
                [1.0, 1.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
            ],
            [
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 1.0],
            ],
        ];
        for (face_idx, dir) in Dir::ALL.iter().enumerate() {
            let corners = LIQUID_CORNERS[face_idx]
                .map(|p| [p[0] * 16.0, p[1] * top, p[2] * 16.0].map(quantise_position));
            let uvs = [[0, 0], [0, 64], [64, 64], [64, 0]];
            let shade = dir.index() as u8;
            set.quads.push(V774Quad {
                corners,
                uvs,
                tile,
                tint_index: if is_water { 0 } else { -1 },
                cull: shade,
                shade,
                normal: shade,
            });
        }
        // The surface of water also shows from below (the real client draws its back face), seen
        // from under the water or from a third-person camera in the air next to it.
        if is_water {
            let up = Dir::Up.index();
            let mut corners = LIQUID_CORNERS[up]
                .map(|p| [p[0] * 16.0, p[1] * top, p[2] * 16.0].map(quantise_position));
            corners.reverse();
            let mut uvs = [[0, 0], [0, 64], [64, 64], [64, 0]];
            uvs.reverse();
            let shade = Dir::Up.index() as u8;
            set.quads.push(V774Quad {
                corners,
                uvs,
                tile,
                tint_index: 0,
                cull: shade,
                shade,
                normal: Dir::Down.index() as u8,
            });
        }
        let index = set.models.len() as u32;
        set.models.push(V774Model {
            start,
            len: set.quads.len() as u32 - start,
            box_start: set.boxes.len() as u32,
            box_len: 0,
            ambient_occlusion: false,
            pass: if is_water {
                PASS_TRANSLUCENT as u8
            } else {
                PASS_OPAQUE as u8
            },
            occludes: false,
            enclosed: false,
            is_leaves: false,
            shades: false,
            is_liquid: true,
            is_translucent: is_water,
            tint_kind: if is_water {
                TintKind::Water
            } else {
                TintKind::None
            },
            particle: tile,
        });
        self.baked.insert(key, Some(index));
        Some(index)
    }

    fn block_model(
        &mut self,
        set: &mut ModelSetV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        short_name: &str,
        render_class: BlockRenderClass,
        properties: &[(Box<str>, Box<str>)],
    ) -> Option<u32> {
        let blockstate = self.blockstate(read, short_name)?;
        let prop_refs: Vec<(&str, &str)> = properties
            .iter()
            .map(|(k, v)| (k.as_ref(), v.as_ref()))
            .collect();
        let resolved: Vec<Variant> = blockstate
            .resolve(&prop_refs)
            .into_iter()
            .cloned()
            .collect();
        self.bake(set, read, short_name, render_class, resolved)
    }

    fn blockstate(
        &mut self,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        short_name: &str,
    ) -> Option<&Blockstate> {
        self.states
            .entry(short_name.to_string())
            .or_insert_with(|| {
                let parsed = read(&blockstate_path(short_name)).and_then(|b| Blockstate::parse(&b));
                if parsed.is_none() {
                    log::warn!("v774 block model: cannot read blockstate {short_name}");
                }
                parsed
            })
            .as_ref()
    }

    /// The choices of a state whose blockstate lists more than one model for a part.
    fn placed_model(
        &mut self,
        set: &mut ModelSetV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        short_name: &str,
        render_class: BlockRenderClass,
        properties: &[(Box<str>, Box<str>)],
    ) -> Option<Placed> {
        if render_class == BlockRenderClass::Liquid {
            return None;
        }
        let blockstate = self.states.get(short_name)?.as_ref()?;
        let prop_refs: Vec<(&str, &str)> = properties
            .iter()
            .map(|(k, v)| (k.as_ref(), v.as_ref()))
            .collect();
        let reseed = blockstate.is_multipart();
        let choices: Vec<Vec<(u32, Variant)>> = blockstate
            .choices(&prop_refs)?
            .into_iter()
            .map(|part| part.into_iter().map(|(w, v)| (w, v.clone())).collect())
            .collect();
        let parts = choices
            .into_iter()
            .map(|part| {
                let mut total = 0i32;
                let upto = part
                    .into_iter()
                    .filter_map(|(weight, variant)| {
                        total = total.saturating_add(i32::try_from(weight).unwrap_or(1));
                        let model =
                            self.bake(set, read, short_name, render_class, vec![variant])?;
                        Some((total, model))
                    })
                    .collect();
                Choice { upto }
            })
            .collect();
        Some(Placed { reseed, parts })
    }

    fn bake(
        &mut self,
        set: &mut ModelSetV774,
        read: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
        short_name: &str,
        render_class: BlockRenderClass,
        variants: Vec<Variant>,
    ) -> Option<u32> {
        if variants.is_empty() {
            return None;
        }
        let key = BakeKey {
            short_name: short_name.to_string(),
            render_class: render_class as u8,
            variants,
        };
        if let Some(found) = self.baked.get(&key) {
            return *found;
        }
        let resolved: Vec<&Variant> = key.variants.iter().collect();
        let baked = bake_variants(read, &resolved);
        let built = baked.map(|baked_model| {
            let start = set.quads.len() as u32;
            for quad in &baked_model.quads {
                let Some(tile) = self.tile(set, &quad.texture) else {
                    continue;
                };
                set.quads.push(V774Quad {
                    corners: quad.positions.map(|p| p.map(quantise_position)),
                    uvs: quad.uvs.map(|uv| uv.map(quantise_uv)),
                    tile,
                    tint_index: i8::try_from(quad.tint_index).unwrap_or(-1),
                    cull: quad.cull.map_or(NO_CULL, |d| d.index() as u8),
                    shade: if quad.shade {
                        quad.normal.index() as u8
                    } else {
                        MODEL_NO_SHADE as u8
                    },
                    normal: quad.normal.index() as u8,
                });
            }
            let box_start = set.boxes.len() as u32;
            set.boxes.extend(
                baked_model
                    .boxes
                    .iter()
                    .map(|[lo, hi]| [lo.map(|v| v / BLOCK_UNITS), hi.map(|v| v / BLOCK_UNITS)]),
            );
            let particle = baked_model
                .particle
                .as_deref()
                .and_then(|name| self.tile(set, name))
                .unwrap_or(0);
            // A solid block with an overlay layer on its faces (the grass block
            // side) needs alpha testing, or the overlay's clear pixels draw black
            // over the face under it.
            let overlay = baked_model
                .quads
                .iter()
                .any(|quad| quad.texture.ends_with("_overlay"));
            let clear = matches!(render_class, BlockRenderClass::Opaque)
                && !overlay
                && baked_model
                    .quads
                    .iter()
                    .any(|quad| self.has_clear_pixels(read, &quad.texture));
            let pass = match render_class {
                BlockRenderClass::Opaque | BlockRenderClass::Air if overlay || clear => {
                    PASS_CUTOUT as u8
                }
                BlockRenderClass::Opaque | BlockRenderClass::Air => PASS_OPAQUE as u8,
                BlockRenderClass::Cutout => PASS_CUTOUT as u8,
                BlockRenderClass::Translucent | BlockRenderClass::Liquid => PASS_TRANSLUCENT as u8,
            };
            let occludes =
                render_class == BlockRenderClass::Opaque && covers_all_faces(&baked_model.quads);
            let enclosed = occludes && baked_model.quads.iter().all(|quad| quad.cull.is_some());
            let index = set.models.len() as u32;
            set.models.push(V774Model {
                enclosed,
                start,
                len: set.quads.len() as u32 - start,
                box_start,
                box_len: set.boxes.len() as u32 - box_start,
                ambient_occlusion: baked_model.ambient_occlusion,
                pass,
                occludes,
                is_leaves: short_name.ends_with("_leaves"),
                shades: occludes
                    || short_name.ends_with("_leaves")
                    || shades_though_clear(short_name),
                is_liquid: false,
                is_translucent: render_class == BlockRenderClass::Translucent,
                tint_kind: classify_tint(short_name),
                particle,
            });
            index
        });
        self.baked.insert(key, built);
        built
    }
}

fn covers_all_faces(quads: &[mako_assets::BakedQuad]) -> bool {
    Dir::ALL.into_iter().all(|dir| {
        let (fixed, expected, t1, t2) = match dir {
            Dir::Up => (1, 16.0f32, 0, 2),
            Dir::Down => (1, 0.0, 0, 2),
            Dir::North => (2, 0.0, 0, 1),
            Dir::South => (2, 16.0, 0, 1),
            Dir::East => (0, 16.0, 1, 2),
            Dir::West => (0, 0.0, 1, 2),
        };
        quads.iter().any(|q| {
            if q.cull != Some(dir) {
                return false;
            }
            let on_plane = q
                .positions
                .iter()
                .all(|p| (p[fixed] - expected).abs() <= 1e-3);
            if !on_plane {
                return false;
            }
            let span = |axis: usize| {
                let mut lo = f32::MAX;
                let mut hi = f32::MIN;
                for p in q.positions {
                    lo = lo.min(p[axis]);
                    hi = hi.max(p[axis]);
                }
                lo <= 1e-3 && hi >= 16.0 - 1e-3
            };
            span(t1) && span(t2)
        })
    })
}

fn classify_tint(short_name: &str) -> TintKind {
    if matches!(short_name, "water" | "water_cauldron") {
        return TintKind::Water;
    }
    if matches!(
        short_name,
        "grass_block"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "sugar_cane"
            | "potted_fern"
            | "pink_petals"
            | "bush"
            | "wildflowers"
    ) {
        return TintKind::Grass;
    }
    match short_name {
        "leaf_litter" => return TintKind::DryFoliage,
        "birch_leaves" => return TintKind::Birch,
        "spruce_leaves" => return TintKind::Spruce,
        "lily_pad" => return TintKind::LilyPad,
        _ => {}
    }
    if (short_name.ends_with("_leaves")
        && !matches!(
            short_name,
            "cherry_leaves" | "pale_oak_leaves" | "azalea_leaves" | "flowering_azalea_leaves"
        ))
        || short_name == "vine"
    {
        return TintKind::Foliage;
    }
    TintKind::None
}

fn quantise_position(units: f32) -> u16 {
    let steps = (units * UNITS_PER_STEP).round() + MODEL_BIAS as f32;
    steps.clamp(0.0, f32::from(u16::MAX)) as u16
}

fn quantise_uv(value: f32) -> u8 {
    (value.clamp(0.0, MAX_UV) * UV_STEPS).round() as u8
}

#[cfg(test)]
mod tests {
    use mako_assets::{Image, pack_atlas};

    use super::*;

    const SAMPLE_REPORT: &[u8] = br#"{
        "minecraft:air": {"states": [{"id": 0, "default": true}]},
        "minecraft:stone": {"states": [{"id": 1, "default": true}]},
        "minecraft:oak_stairs": {
            "states": [
                {"id": 2, "default": true, "properties": {"facing": "north", "half": "bottom"}}
            ]
        },
        "minecraft:oak_fence": {
            "states": [
                {"id": 3, "default": true, "properties": {"north": "true", "east": "false"}}
            ]
        },
        "minecraft:oak_leaves": {"states": [{"id": 4, "default": true}]},
        "minecraft:water": {"states": [{"id": 5, "default": true, "properties": {"level": "0"}}]}
    }"#;

    const CUBE_ALL: &str = r##"{
        "textures": {"particle": "#all"},
        "elements": [{
            "from": [0, 0, 0], "to": [16, 16, 16],
            "faces": {
                "down": {"texture": "#all", "cullface": "down"},
                "up": {"texture": "#all", "cullface": "up"},
                "north": {"texture": "#all", "cullface": "north"},
                "south": {"texture": "#all", "cullface": "south"},
                "west": {"texture": "#all", "cullface": "west"},
                "east": {"texture": "#all", "cullface": "east"}
            }
        }]
    }"##;

    fn sample_assets() -> HashMap<String, Vec<u8>> {
        let mut files = HashMap::new();
        let mut put = |k: &str, v: &str| {
            files.insert(k.to_string(), v.as_bytes().to_vec());
        };
        put("assets/minecraft/models/block/cube_all.json", CUBE_ALL);
        put(
            "assets/minecraft/blockstates/stone.json",
            r#"{"variants": {"": {"model": "minecraft:block/stone"}}}"#,
        );
        put(
            "assets/minecraft/models/block/stone.json",
            r#"{"parent": "minecraft:block/cube_all", "textures": {"all": "minecraft:block/stone"}}"#,
        );
        put(
            "assets/minecraft/blockstates/oak_stairs.json",
            r#"{"variants": {"half=bottom,facing=north": {"model": "minecraft:block/oak_stairs", "y": 90}}}"#,
        );
        put(
            "assets/minecraft/models/block/oak_stairs.json",
            r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [{
                "from": [0, 0, 0], "to": [16, 8, 16],
                "faces": {"up": {"texture": "#t"}}
            }]}"##,
        );
        put(
            "assets/minecraft/blockstates/oak_fence.json",
            r#"{"multipart": [
                {"apply": {"model": "minecraft:block/fence_post"}},
                {"when": {"north": "true"}, "apply": {"model": "minecraft:block/fence_side"}}
            ]}"#,
        );
        put(
            "assets/minecraft/models/block/fence_post.json",
            r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [{
                "from": [6, 0, 6], "to": [10, 16, 10],
                "faces": {"up": {"texture": "#t"}}
            }]}"##,
        );
        put(
            "assets/minecraft/models/block/fence_side.json",
            r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [{
                "from": [7, 6, 0], "to": [9, 15, 6],
                "faces": {"up": {"texture": "#t"}}
            }]}"##,
        );
        put(
            "assets/minecraft/blockstates/oak_leaves.json",
            r#"{"variants": {"": {"model": "minecraft:block/oak_leaves"}}}"#,
        );
        put(
            "assets/minecraft/models/block/oak_leaves.json",
            r##"{"parent": "minecraft:block/cube_all", "textures": {"all": "minecraft:block/oak_leaves"}}"##,
        );
        files
    }

    #[test]
    fn every_leaf_block_has_its_real_tint() {
        for biome in ["oak", "jungle", "acacia", "dark_oak", "mangrove"] {
            assert_eq!(
                classify_tint(&format!("{biome}_leaves")),
                TintKind::Foliage,
                "{biome}"
            );
        }
        assert_eq!(classify_tint("birch_leaves"), TintKind::Birch);
        assert_eq!(classify_tint("spruce_leaves"), TintKind::Spruce);
        for plain in [
            "cherry_leaves",
            "pale_oak_leaves",
            "azalea_leaves",
            "flowering_azalea_leaves",
        ] {
            assert_eq!(classify_tint(plain), TintKind::None, "{plain}");
        }
        assert_eq!(classify_tint("vine"), TintKind::Foliage);
        assert_eq!(classify_tint("leaf_litter"), TintKind::DryFoliage);
        assert_eq!(classify_tint("snow"), TintKind::None);
    }

    #[test]
    fn bakes_cube_stairs_multipart_leaves_and_water() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let set = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());

        assert!(set.model(0).is_none());

        let stone = set.model(1).unwrap();
        assert!(stone.occludes);
        assert_eq!(stone.pass, PASS_OPAQUE as u8);
        assert_eq!(set.quads(stone).len(), 6);

        let stairs = set.model(2).unwrap();
        assert!(!stairs.occludes);
        assert_eq!(stairs.pass, PASS_OPAQUE as u8);
        assert_eq!(set.quads(stairs).len(), 1);

        let fence = set.model(3).unwrap();
        assert!(!fence.occludes);
        assert_eq!(set.quads(fence).len(), 2);

        let leaves = set.model(4).unwrap();
        assert!(!leaves.occludes);
        assert!(leaves.is_leaves);
        assert_eq!(leaves.pass, PASS_CUTOUT as u8);
        assert_eq!(leaves.tint_kind, TintKind::Foliage);

        let water = set.model(5).unwrap();
        assert!(!water.occludes);
        assert!(water.is_liquid);
        assert!(water.is_translucent);
        assert_eq!(water.pass, PASS_TRANSLUCENT as u8);
        assert_eq!(water.tint_kind, TintKind::Water);
        assert_eq!(set.quads(water).len(), 7);
    }

    #[test]
    fn boxes_and_faces_come_from_the_baked_elements() {
        let reg = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:stone": {"states": [{"id": 1, "default": true}]},
            "minecraft:oak_stairs": {"states": [{"id": 2, "default": true}]},
            "minecraft:dandelion": {"states": [{"id": 3, "default": true}]},
            "minecraft:water": {"states": [{"id": 4, "default": true, "properties": {"level": "0"}}]}
        }"#,
        )
        .unwrap();
        let mut assets = sample_assets();
        let mut put = |k: &str, v: &str| {
            assets.insert(k.to_string(), v.as_bytes().to_vec());
        };
        put(
            "assets/minecraft/blockstates/oak_stairs.json",
            r#"{"variants": {"": {"model": "minecraft:block/two_boxes"}}}"#,
        );
        put(
            "assets/minecraft/models/block/two_boxes.json",
            r##"{"textures": {"t": "minecraft:block/oak_planks"}, "elements": [
                {"from": [0, 0, 0], "to": [16, 8, 16], "faces": {"up": {"texture": "#t"}}},
                {"from": [8, 8, 0], "to": [16, 16, 16], "faces": {"up": {"texture": "#t"}}}
            ]}"##,
        );
        put(
            "assets/minecraft/blockstates/dandelion.json",
            r#"{"variants": {"": {"model": "minecraft:block/cross"}}}"#,
        );
        put(
            "assets/minecraft/models/block/cross.json",
            r##"{"textures": {"t": "minecraft:block/dandelion"}, "elements": [
                {"from": [0.8, 0, 8], "to": [15.2, 16, 8],
                 "rotation": {"origin": [8, 8, 8], "axis": "y", "angle": 45},
                 "faces": {"north": {"texture": "#t"}, "south": {"texture": "#t"}}}
            ]}"##,
        );
        let set = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());

        let stone = set.model(1).unwrap();
        assert_eq!(set.boxes(stone), [[[0.0; 3], [1.0; 3]]]);

        let stairs = set.model(2).unwrap();
        assert_eq!(
            set.boxes(stairs),
            [
                [[0.0, 0.0, 0.0], [1.0, 0.5, 1.0]],
                [[0.5, 0.5, 0.0], [1.0, 1.0, 1.0]]
            ]
        );
        let top = set.faces(stairs).next().unwrap();
        assert!(top.iter().all(|corner| corner[1] == 0.5));

        let flower = set.model(3).unwrap();
        let [[min_x, min_y, _], [max_x, max_y, _]] = set.boxes(flower)[0];
        assert!(min_x > 0.1 && max_x < 0.9 && min_x < 0.3);
        assert_eq!((min_y, max_y), (0.0, 1.0));

        assert!(set.boxes(set.model(4).unwrap()).is_empty());
    }

    #[test]
    fn a_solid_block_with_an_overlay_is_drawn_with_alpha_testing() {
        let reg = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:grass_block": {"states": [{"id": 1, "default": true}]}
        }"#,
        )
        .unwrap();
        let mut assets = sample_assets();
        assets.insert(
            "assets/minecraft/blockstates/grass_block.json".into(),
            br#"{"variants": {"": {"model": "minecraft:block/grass_block"}}}"#.to_vec(),
        );
        assets.insert(
            "assets/minecraft/models/block/grass_block.json".into(),
            br##"{"textures": {"side": "minecraft:block/grass_block_side", "overlay": "minecraft:block/grass_block_side_overlay"},
                "elements": [
                    {"from": [0, 0, 0], "to": [16, 16, 16], "faces": {"north": {"texture": "#side", "cullface": "north"}}},
                    {"from": [0, 0, 0], "to": [16, 16, 16], "faces": {"north": {"texture": "#overlay", "tintindex": 0, "cullface": "north"}}}
                ]}"##
                .to_vec(),
        );
        let set = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());
        let grass = set.model(1).unwrap();
        assert_eq!(grass.pass, PASS_CUTOUT as u8);
        assert_eq!(set.quads(grass).len(), 2);
    }

    #[test]
    fn chests_and_beds_are_built_in_code_without_any_model_file() {
        let reg = BlockRegistry::from_blocks_report(
            br#"{
            "minecraft:air": {"states": [{"id": 0, "default": true}]},
            "minecraft:chest": {"states": [
                {"id": 1, "default": true, "properties": {"facing": "north"}},
                {"id": 2, "properties": {"facing": "east"}}]},
            "minecraft:red_bed": {"states": [
                {"id": 3, "default": true, "properties": {"part": "foot"}},
                {"id": 4, "properties": {"part": "head"}}]}
        }"#,
        )
        .unwrap();
        let set = ModelSetV774::build(&reg, &mut |_| None);
        for state in 1..=4 {
            let model = set.model(state).unwrap_or_else(|| panic!("state {state}"));
            assert_eq!(model.pass, PASS_CUTOUT as u8);
            assert!(!model.occludes);
            assert!(!set.boxes(model).is_empty(), "{state} has an outline");
        }
        let chest = set.model(1).unwrap();
        assert_eq!(set.quads(chest).len(), 18);
        // A bed half draws only its outer end: the foot has no face toward the head.
        assert_eq!(set.quads(set.model(3).unwrap()).len(), 17);
        assert_ne!(
            set.quads(chest)[0].corners,
            set.quads(set.model(2).unwrap())[0].corners,
            "the facing turns the chest"
        );
        let names = set.textures();
        assert!(names.iter().any(|n| n == "entity/chest/normal"));
        assert!(names.iter().any(|n| n == "entity/bed/red"));
        let tile = set.quads(chest)[0].tile;
        assert_eq!(names[usize::from(tile)], "entity/chest/normal");
        let top = set.quads(chest).iter().find(|q| q.normal == 0).unwrap();
        assert!(top.uvs.iter().all(|uv| uv[0] <= 64 && uv[1] <= 64));
    }

    #[test]
    fn tile_table_swaps_leaves_in_fast_mode() {
        let reg = BlockRegistry::from_blocks_report(SAMPLE_REPORT).unwrap();
        let assets = sample_assets();
        let set = ModelSetV774::build(&reg, &mut |p| assets.get(p).cloned());

        let img = |v: u8| Image {
            width: 2,
            height: 2,
            rgba: vec![v; 16],
        };
        let mut leaf = img(50);
        leaf.rgba[3] = 0;
        let atlas = pack_atlas(vec![
            ("stone".to_string(), img(10)),
            ("oak_planks".to_string(), img(20)),
            ("oak_leaves".to_string(), leaf),
        ])
        .unwrap();

        let leaf_tile = set
            .textures()
            .iter()
            .position(|t| t == "oak_leaves")
            .unwrap();
        let fancy = set.tile_table(&atlas, true);
        let fast = set.tile_table(&atlas, false);
        let r_cut = atlas.tiles["oak_leaves"];
        let r_opq = atlas.tiles["oak_leaves_opaque"];
        assert_eq!(fancy[leaf_tile], [r_cut.u0, r_cut.v0, r_cut.u1, r_cut.v1]);
        assert_eq!(fast[leaf_tile], [r_opq.u0, r_opq.v0, r_opq.u1, r_opq.v1]);
    }
}
