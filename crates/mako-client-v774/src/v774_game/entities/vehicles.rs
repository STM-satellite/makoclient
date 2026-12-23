//! What a minecart carries: the block model baked from the jar for the furnace, hopper, TNT,
//! spawner and command block carts (the chest cart draws its chest as part of its model).

use std::borrow::Cow;

use mako_protocol::v774::metadata::EntityDataValue;
use mako_world_v774::Entity;

/// Entity data index of the carried block's offset, in sixteenths.
const OFFSET_INDEX: u8 = 12;
/// Entity data index of a cart's own block (a block state id, 0 for the type's own block).
const BLOCK_INDEX: u8 = 11;
/// Entity data index of the furnace cart's fuel flag.
const FUEL_INDEX: u8 = 13;

/// The key the dropped-item ring knows a baked block model by: `model:` and the model file.
const FURNACE: &str = "model:block/furnace";
const FURNACE_ON: &str = "model:block/furnace_on";
const HOPPER: &str = "model:block/hopper";
pub const TNT: &str = "model:block/tnt";
const SPAWNER: &str = "model:block/spawner";
const COMMAND_BLOCK: &str = "model:block/command_block";

/// The baked block model key a minecart of type `kind` carries, `None` for the empty cart and the
/// chest cart.
pub fn content(kind: &str, entity: &Entity) -> Option<Cow<'static, str>> {
    // A block of the entity's own (`DisplayState`), named by its state id; the game resolves it.
    if let Some(EntityDataValue::BlockState(state)) = entity.metadata.get(&BLOCK_INDEX)
        && *state > 0
    {
        return Some(Cow::Owned(format!("{STATE_PREFIX}{state}")));
    }
    let short = kind.strip_prefix("minecraft:").unwrap_or(kind);
    Some(Cow::Borrowed(match short {
        "furnace_minecart" => {
            if matches!(
                entity.metadata.get(&FUEL_INDEX),
                Some(EntityDataValue::Boolean(true))
            ) {
                FURNACE_ON
            } else {
                FURNACE
            }
        }
        "hopper_minecart" => HOPPER,
        "tnt_minecart" => TNT,
        "spawner_minecart" => SPAWNER,
        "command_block_minecart" => COMMAND_BLOCK,
        _ => return None,
    }))
}

/// The key of a block named by its state id.
pub const STATE_PREFIX: &str = "state:";

/// How far down a minecart carries its block, in sixteenths: the entity data's own value, else
/// the type's default (measured with the real client: 8 for the chest, 1 for the hopper, 6 for
/// every other cart).
pub fn display_offset(kind: &str, entity: &Entity) -> f32 {
    if let Some(EntityDataValue::Int(offset)) = entity.metadata.get(&OFFSET_INDEX) {
        return *offset as f32;
    }
    match kind.strip_prefix("minecraft:").unwrap_or(kind) {
        "chest_minecart" => 8.0,
        "hopper_minecart" => 1.0,
        _ => 6.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity() -> Entity {
        use mako_protocol::v774::entities::{LpVec3, clientbound::SpawnEntity};
        let mut store = mako_world_v774::EntityStore::new();
        store.spawn(&SpawnEntity {
            entity_id: 1,
            uuid: 1,
            kind: 0,
            position: [0.0; 3],
            velocity: LpVec3([0.0; 3]),
            pitch: 0,
            yaw: 0,
            head_yaw: 0,
            data: 0,
        });
        store.get(1).unwrap().clone()
    }

    #[test]
    fn the_default_offsets_are_the_measured_ones() {
        let entity = entity();
        assert_eq!(display_offset("minecraft:chest_minecart", &entity), 8.0);
        assert_eq!(display_offset("minecraft:hopper_minecart", &entity), 1.0);
        assert_eq!(display_offset("minecraft:tnt_minecart", &entity), 6.0);
    }

    #[test]
    fn each_block_cart_names_its_model() {
        let entity = entity();
        assert_eq!(
            content("minecraft:tnt_minecart", &entity).as_deref(),
            Some(TNT)
        );
        assert_eq!(content("minecraft:minecart", &entity), None);
        assert_eq!(content("minecraft:chest_minecart", &entity), None);
        assert_eq!(
            content("minecraft:furnace_minecart", &entity).as_deref(),
            Some(FURNACE)
        );
    }
}
