//! Armour worn by other players and by humanoid mobs (Set Equipment slots 2 to 5).
//!
//! The piece and material come from the item name, and the textures from
//! `textures/entity/equipment/humanoid*/` in the player's jar. Not read yet: a
//! custom `equippable` component that points an item at other textures. Trims
//! are baked by `trims`.

use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_render::v774::ArmourPiece;

use super::dropped::ITEM_RING_SLOTS;
use super::dropped::item_ring_start;

/// Materials with a `humanoid` texture, in texture-cell order.
const MATERIALS: [&str; 8] = [
    "leather",
    "chainmail",
    "iron",
    "gold",
    "diamond",
    "netherite",
    "copper",
    "turtle_scute",
];
const LEATHER: usize = 0;
const TURTLE: usize = 7;
/// Leather that was never dyed (the `dyed_color` default).
const UNDYED_LEATHER: u32 = 0xa0_65_40;

/// Texture cells: the outer layer of each material, the leggings layer of each
/// material but turtle, then the two leather overlays.
const OUTER_CELLS: u16 = MATERIALS.len() as u16;
const LEGGINGS_CELLS: u16 = MATERIALS.len() as u16 - 1;
pub const ARMOUR_CELLS: u16 = OUTER_CELLS + LEGGINGS_CELLS + 2;

pub fn armour_start() -> u16 {
    item_ring_start() + ITEM_RING_SLOTS as u16
}

/// The jar paths of every armour texture and their cells, for the texture plan.
pub fn armour_textures() -> Vec<(u16, String)> {
    let start = armour_start();
    let mut out = Vec::with_capacity(usize::from(ARMOUR_CELLS));
    for (i, material) in MATERIALS.iter().enumerate() {
        out.push((
            start + i as u16,
            format!("assets/minecraft/textures/entity/equipment/humanoid/{material}.png"),
        ));
    }
    for (i, material) in MATERIALS.iter().take(TURTLE).enumerate() {
        out.push((
            start + OUTER_CELLS + i as u16,
            format!("assets/minecraft/textures/entity/equipment/humanoid_leggings/{material}.png"),
        ));
    }
    let overlay = start + OUTER_CELLS + LEGGINGS_CELLS;
    out.push((
        overlay,
        "assets/minecraft/textures/entity/equipment/humanoid/leather_overlay.png".into(),
    ));
    out.push((
        overlay + 1,
        "assets/minecraft/textures/entity/equipment/humanoid_leggings/leather_overlay.png".into(),
    ));
    out
}

/// The equipment slot of Set Equipment for a piece (2 feet .. 5 head).
pub const fn equipment_slot(piece: ArmourPiece) -> u8 {
    match piece {
        ArmourPiece::Feet => 2,
        ArmourPiece::Legs => 3,
        ArmourPiece::Chest => 4,
        ArmourPiece::Head => 5,
    }
}

/// What to draw for one worn piece.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Worn {
    pub cell: u16,
    pub tint: [f32; 3],
    /// The undyed leather overlay drawn over the tinted base.
    pub overlay: Option<u16>,
    /// The material's equipment asset name, which decides a trim's darker palette.
    pub asset: &'static str,
}

/// The material of an armour item worn in `piece`, by item name.
fn material(item: &str, piece: ArmourPiece) -> Option<usize> {
    let short = item.strip_prefix("minecraft:").unwrap_or(item);
    if short == "turtle_helmet" {
        return (piece == ArmourPiece::Head).then_some(TURTLE);
    }
    let suffix = match piece {
        ArmourPiece::Feet => "_boots",
        ArmourPiece::Legs => "_leggings",
        ArmourPiece::Chest => "_chestplate",
        ArmourPiece::Head => "_helmet",
    };
    let name = short.strip_suffix(suffix)?;
    let name = if name == "golden" { "gold" } else { name };
    MATERIALS.iter().take(TURTLE).position(|m| *m == name)
}

fn dye(slot: &Slot) -> u32 {
    slot.added
        .iter()
        .find_map(|component| match component {
            DataComponent::DyedColor(rgb) => Some(*rgb as u32 & 0xff_ffff),
            _ => None,
        })
        .unwrap_or(UNDYED_LEATHER)
}

pub fn worn(item: &str, stack: &Slot, piece: ArmourPiece) -> Option<Worn> {
    let index = material(item, piece)?;
    let start = armour_start();
    let cell = if piece.leggings_layer() {
        start + OUTER_CELLS + index as u16
    } else {
        start + index as u16
    };
    if index != LEATHER {
        return Some(Worn {
            cell,
            tint: [1.0; 3],
            overlay: None,
            asset: MATERIALS[index],
        });
    }
    let rgb = dye(stack);
    let channel = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
    let overlay = start + OUTER_CELLS + LEGGINGS_CELLS + u16::from(piece.leggings_layer());
    Some(Worn {
        cell,
        tint: [channel(16), channel(8), channel(0)],
        overlay: Some(overlay),
        asset: MATERIALS[index],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(added: Vec<DataComponent>) -> Slot {
        Slot {
            count: 1,
            item_id: 1,
            added,
            removed: Vec::new(),
        }
    }

    #[test]
    fn pieces_and_materials_come_from_the_item_name() {
        let plain = stack(Vec::new());
        let start = armour_start();
        let iron = worn("minecraft:iron_chestplate", &plain, ArmourPiece::Chest).unwrap();
        assert_eq!(iron.cell, start + 2);
        assert_eq!(iron.overlay, None);
        let gold = worn("minecraft:golden_helmet", &plain, ArmourPiece::Head).unwrap();
        assert_eq!(gold.cell, start + 3);
        let legs = worn("minecraft:diamond_leggings", &plain, ArmourPiece::Legs).unwrap();
        assert_eq!(legs.cell, start + OUTER_CELLS + 4);
        assert_eq!(
            worn("minecraft:turtle_helmet", &plain, ArmourPiece::Head)
                .unwrap()
                .cell,
            start + TURTLE as u16
        );
        assert!(worn("minecraft:iron_chestplate", &plain, ArmourPiece::Head).is_none());
        assert!(worn("minecraft:elytra", &plain, ArmourPiece::Chest).is_none());
        assert!(worn("minecraft:carved_pumpkin", &plain, ArmourPiece::Head).is_none());
    }

    #[test]
    fn leather_is_tinted_by_its_dye_and_gets_the_overlay() {
        let plain = worn(
            "minecraft:leather_boots",
            &stack(Vec::new()),
            ArmourPiece::Feet,
        )
        .unwrap();
        assert_eq!(plain.tint, [160.0 / 255.0, 101.0 / 255.0, 64.0 / 255.0]);
        assert_eq!(
            plain.overlay,
            Some(armour_start() + OUTER_CELLS + LEGGINGS_CELLS)
        );
        let red = stack(vec![DataComponent::DyedColor(0xff_00_00)]);
        let dyed = worn("minecraft:leather_leggings", &red, ArmourPiece::Legs).unwrap();
        assert_eq!(dyed.tint, [1.0, 0.0, 0.0]);
        assert_eq!(
            dyed.overlay,
            Some(armour_start() + OUTER_CELLS + LEGGINGS_CELLS + 1)
        );
    }

    #[test]
    fn every_armour_texture_has_its_own_cell() {
        let textures = armour_textures();
        assert_eq!(textures.len(), usize::from(ARMOUR_CELLS));
        let mut cells: Vec<u16> = textures.iter().map(|(cell, _)| *cell).collect();
        cells.dedup();
        assert_eq!(cells.len(), textures.len());
        assert!(
            usize::from(armour_start() + ARMOUR_CELLS)
                <= usize::from(mako_render::v774::SHEET_SLOTS)
        );
    }
}
