//! Drawing end crystals: what the entity's data says and where the textures lie.

use glam::{DVec3, Vec3};
use mako_protocol::v774::metadata::EntityDataValue;
use mako_render::v774::{
    BEAM_CELL_SIZE, BEAM_TEXTURE, BeamVertex, CRYSTAL_TEX_SIZE, CRYSTAL_TEXTURE, EntityMeshV774,
    MobQuad, beam_end, beam_triangles, centre_height, crystal_quads,
};
use mako_world_v774::entities::Entity;

/// Entity data index of the block the beam goes to.
const BEAM_TARGET: u8 = 8;
/// Entity data index of whether the base plate is drawn; it is when the server says nothing.
const SHOW_BOTTOM: u8 = 9;

/// The texture cell of the crystal, the first after the armour trims.
pub fn crystal_slot() -> u16 {
    super::trims::trim_start() + super::trims::TRIM_SLOTS as u16
}

/// The texture cell of the beam.
pub fn beam_slot() -> u16 {
    crystal_slot() + 1
}

/// The crystal's textures as the sheet takes them: (cell, jar path, size).
pub fn crystal_texture() -> (u16, &'static str, [u32; 2]) {
    (crystal_slot(), CRYSTAL_TEXTURE, CRYSTAL_TEX_SIZE)
}

/// The beam's jar path.
pub fn beam_texture() -> &'static str {
    BEAM_TEXTURE
}

fn show_bottom(entity: &Entity) -> bool {
    !matches!(
        entity.metadata.get(&SHOW_BOTTOM),
        Some(EntityDataValue::Boolean(false))
    )
}

/// The far end of the crystal's beam, if it has a target.
pub fn beam_target(entity: &Entity) -> Option<DVec3> {
    let Some(EntityDataValue::OptionalBlockPos(Some(block))) = entity.metadata.get(&BEAM_TARGET)
    else {
        return None;
    };
    Some(DVec3::new(block.x.into(), block.y.into(), block.z.into()))
}

/// Scratch buffers of the crystals drawn in a frame.
#[derive(Default)]
pub struct Crystals {
    quads: Vec<MobQuad>,
    beam: Vec<[BeamVertex; 3]>,
}

impl Crystals {
    /// Draws the crystal standing at `position` and its beam, both relative to `origin`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        entity: &Entity,
        position: Vec3,
        origin: DVec3,
        eye: Vec3,
        age: f32,
        brightness: f32,
        mesh: &mut EntityMeshV774,
    ) {
        crystal_quads(position, eye, age, show_bottom(entity), &mut self.quads);
        mesh.push(
            &self.quads,
            false,
            crystal_slot(),
            CRYSTAL_TEX_SIZE,
            brightness,
            false,
        );
        if let Some(block) = beam_target(entity) {
            let from = position + Vec3::Y * centre_height(age);
            let to = beam_end((block - origin).as_vec3());
            beam_triangles(from, to, age, &mut self.beam);
            mesh.push_beam(&self.beam, beam_slot(), BEAM_CELL_SIZE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crystal_cells_are_free() {
        use super::super::super::block_things;
        let block_things_end = block_things::start() + block_things::CELLS;
        assert!(block_things_end <= crystal_slot(), "{block_things_end}");
        assert!(beam_slot() < super::super::dragon_slot());
    }
}
