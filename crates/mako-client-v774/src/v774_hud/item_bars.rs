//! What 1.21.11 draws over an item icon: the durability bar, the bundle
//! fullness bar and the cooldown overlay.

use mako_protocol::v774::slot::{DataComponent, Slot};
use mako_render::{Ui, rgb};
use mako_world_v774::{ItemRegistry, RegistryLookups};

use super::SlotIcon;

const WIDTH: i32 = 13;
const ICON: f32 = 16.0;
/// Data component ids of `max_damage` and `damage`.
const MAX_DAMAGE_ID: i32 = 2;
const DAMAGE_ID: i32 = 3;
const BUNDLE_PARTIAL: u32 = 0x7087ff;
const BUNDLE_FULL: u32 = 0xff5454;
/// A bundle's weight units: a bundle holds this many.
const BUNDLE_UNITS: u64 = 6336;
const MAX_NESTING: u8 = 8;
const COOLDOWN_ALPHA: f32 = 127.0 / 255.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemBar {
    /// Filled pixels of the 13.
    pub width: u8,
    pub color: u32,
}

pub fn bar(slot: &Slot, items: &ItemRegistry) -> Option<ItemBar> {
    if let Some(contents) = slot.added.iter().find_map(|c| match c {
        DataComponent::BundleContents(contents) => Some(contents),
        _ => None,
    }) {
        return bundle_bar(weight(contents, items, 0));
    }
    durability_bar(slot, items)
}

fn durability_bar(slot: &Slot, items: &ItemRegistry) -> Option<ItemBar> {
    if slot
        .removed
        .iter()
        .any(|&id| id == MAX_DAMAGE_ID || id == DAMAGE_ID)
    {
        return None;
    }
    let mut max = u16::try_from(slot.item_id)
        .ok()
        .and_then(|id| items.item(id))
        .map_or(0, |entry| entry.max_damage);
    let mut damage = 0;
    for component in &slot.added {
        match component {
            DataComponent::MaxDamage(value) => max = *value,
            DataComponent::Damage(value) => damage = *value,
            DataComponent::Unbreakable => return None,
            _ => {}
        }
    }
    if max <= 0 || damage <= 0 {
        return None;
    }
    let damage = damage.min(max);
    let width = (WIDTH as f32 - damage as f32 * WIDTH as f32 / max as f32).round();
    let left = (max - damage) as f32 / max as f32;
    Some(ItemBar {
        width: width.clamp(0.0, WIDTH as f32) as u8,
        color: health_color(left),
    })
}

/// Red through yellow to green: the hue `left / 3` at full saturation.
fn health_color(left: f32) -> u32 {
    let sector = left.clamp(0.0, 1.0) * 2.0;
    let (red, green) = if sector < 1.0 {
        (1.0, sector)
    } else {
        (2.0 - sector, 1.0)
    };
    (((red * 255.0) as u32) << 16) | (((green * 255.0) as u32) << 8)
}

fn weight(contents: &[Slot], items: &ItemRegistry, depth: u8) -> u64 {
    contents
        .iter()
        .filter(|stack| !stack.is_empty())
        .map(|stack| {
            let count = u64::try_from(stack.count).unwrap_or(0);
            let mut max = mako_world_v774::inventory::max_stack_size(items, stack.item_id);
            let mut inner = None;
            for component in &stack.added {
                match component {
                    DataComponent::MaxStackSize(value) => max = *value,
                    DataComponent::BundleContents(held) if depth < MAX_NESTING => {
                        inner = Some(BUNDLE_UNITS / 16 + weight(held, items, depth + 1));
                    }
                    DataComponent::Bees(bees) if !bees.is_empty() => inner = Some(BUNDLE_UNITS),
                    _ => {}
                }
            }
            let one = inner.unwrap_or(BUNDLE_UNITS / u64::try_from(max).unwrap_or(1).max(1));
            one.saturating_mul(count)
        })
        .fold(0, u64::saturating_add)
}

fn bundle_bar(weight: u64) -> Option<ItemBar> {
    if weight == 0 {
        return None;
    }
    let width = 1 + weight.saturating_mul(12) / BUNDLE_UNITS;
    Some(ItemBar {
        width: width.min(WIDTH as u64) as u8,
        color: if weight >= BUNDLE_UNITS {
            BUNDLE_FULL
        } else {
            BUNDLE_PARTIAL
        },
    })
}

/// The stack's `use_cooldown` group, else its item id.
pub fn cooldown_group<'a>(
    slot: &'a Slot,
    lookups: &'a RegistryLookups,
    items: &'a ItemRegistry,
) -> Option<&'a str> {
    slot.added
        .iter()
        .find_map(|c| match c {
            DataComponent::UseCooldown(cooldown) => cooldown.cooldown_group.as_deref(),
            _ => None,
        })
        .or_else(|| lookups.item_name(slot.item_id))
        .or_else(|| {
            u16::try_from(slot.item_id)
                .ok()
                .and_then(|id| items.name(id))
        })
}

pub fn cooldown_rows(left: f32) -> u8 {
    (left.clamp(0.0, 1.0) * ICON).ceil() as u8
}

/// Draws over the icon at `x`, `y`; the count goes on top of this.
pub fn draw(ui: &mut Ui, x: f32, y: f32, icon: &SlotIcon) {
    if let Some(bar) = icon.bar {
        ui.rect(x + 2.0, y + 13.0, WIDTH as f32, 2.0, rgb(0), 0.0);
        if bar.width > 0 {
            ui.rect(
                x + 2.0,
                y + 13.0,
                f32::from(bar.width),
                1.0,
                rgb(bar.color),
                0.0,
            );
        }
    }
    if icon.cooldown > 0 {
        let rows = f32::from(icon.cooldown);
        let mut white = rgb(0xffffff);
        white[3] = COOLDOWN_ALPHA;
        ui.rect(x, y + ICON - rows, ICON, rows, white, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> ItemRegistry {
        ItemRegistry::from_items_report(
            br#"{"minecraft:pick":{"components":{"minecraft:max_damage":1561,"minecraft:max_stack_size":1}},
                "minecraft:stone":{"components":{"minecraft:max_stack_size":64}}}"#,
        )
        .expect("items")
    }

    fn stack(name: &str, count: i32, added: Vec<DataComponent>) -> Slot {
        Slot {
            count,
            item_id: i32::from(items().index(name).expect("known")),
            added,
            removed: Vec::new(),
        }
    }

    fn pick(damage: i32) -> Slot {
        stack("minecraft:pick", 1, vec![DataComponent::Damage(damage)])
    }

    #[test]
    fn only_a_damaged_breakable_item_has_a_bar() {
        let items = items();
        assert_eq!(bar(&pick(0), &items), None);
        let mut unbreakable = pick(500);
        unbreakable.added.push(DataComponent::Unbreakable);
        assert_eq!(bar(&unbreakable, &items), None);
        assert_eq!(bar(&stack("minecraft:stone", 3, Vec::new()), &items), None);
        let half = bar(&pick(780), &items).expect("bar");
        assert_eq!((half.width, half.color), (7, 0xfeff00));
        assert_eq!(
            bar(&pick(1560), &items),
            Some(ItemBar {
                width: 0,
                color: 0xff0000
            })
        );
    }

    #[test]
    fn a_bundle_bar_grows_with_its_weight() {
        let items = items();
        let holding = |count| {
            let inner = vec![stack("minecraft:stone", count, Vec::new())];
            bar(
                &stack(
                    "minecraft:stone",
                    1,
                    vec![DataComponent::BundleContents(inner)],
                ),
                &items,
            )
        };
        assert_eq!(holding(16).map(|b| b.width), Some(4));
        assert_eq!(holding(32).map(|b| b.width), Some(7));
        assert_eq!(
            holding(64),
            Some(ItemBar {
                width: 13,
                color: BUNDLE_FULL
            })
        );
        assert_eq!(bundle_bar(0), None);
    }
}
