//! The hashes of data components that a click packet carries for the stacks
//! it describes: CRC-32C over a typed encoding of the component's value.
//!
//! The encoding was found by matching recorded 1.21.11 click packets
//! (`mako-difftest`, `1.21.11-inventory`): each value starts with a type tag
//! byte (empty 1, map start 2, map end 3, list start 4, list end 5, byte 6,
//! short 7, int 8, long 9, float 10, double 11, string 12, boolean 13), ints
//! are little endian, a string is its length in UTF-16 units (little endian
//! int) followed by the UTF-16 little endian code units, and a map hashes its
//! entries as key hash then value hash, between the map tags. Components this
//! module cannot encode are left out of the packet; the server then resends
//! the slot, as it does for any slot it disagrees about.

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::slot::{DataComponent, Slot};

use crate::registry::RegistryLookups;

const TAG_EMPTY: u8 = 1;
const TAG_MAP_START: u8 = 2;
const TAG_MAP_END: u8 = 3;
const TAG_LIST_START: u8 = 4;
const TAG_LIST_END: u8 = 5;
const TAG_BYTE: u8 = 6;
const TAG_SHORT: u8 = 7;
const TAG_INT: u8 = 8;
const TAG_LONG: u8 = 9;
const TAG_FLOAT: u8 = 10;
const TAG_DOUBLE: u8 = 11;
const TAG_STRING: u8 = 12;
const TAG_BOOLEAN: u8 = 13;

const fn table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 == 1 {
                (c >> 1) ^ 0x82F6_3B78
            } else {
                c >> 1
            };
            bit += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static TABLE: [u32; 256] = table();

pub fn crc32c(bytes: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in bytes {
        c = TABLE[((c ^ u32::from(b)) & 0xFF) as usize] ^ (c >> 8);
    }
    !c
}

fn int(value: i32) -> u32 {
    let mut b = [TAG_INT, 0, 0, 0, 0];
    b[1..].copy_from_slice(&value.to_le_bytes());
    crc32c(&b)
}

fn string(value: &str) -> u32 {
    let units: Vec<u16> = value.encode_utf16().collect();
    let mut b = Vec::with_capacity(5 + units.len() * 2);
    b.push(TAG_STRING);
    b.extend_from_slice(&(units.len() as i32).to_le_bytes());
    for unit in units {
        b.extend_from_slice(&unit.to_le_bytes());
    }
    crc32c(&b)
}

fn boolean(value: bool) -> u32 {
    crc32c(&[TAG_BOOLEAN, u8::from(value)])
}

fn map(mut entries: Vec<(u32, u32)>) -> u32 {
    entries.sort_unstable();
    let mut b = Vec::with_capacity(2 + entries.len() * 8);
    b.push(TAG_MAP_START);
    for (k, v) in entries {
        b.extend_from_slice(&k.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.push(TAG_MAP_END);
    crc32c(&b)
}

fn list(items: &[u32]) -> u32 {
    let mut b = Vec::with_capacity(2 + items.len() * 4);
    b.push(TAG_LIST_START);
    for item in items {
        b.extend_from_slice(&item.to_le_bytes());
    }
    b.push(TAG_LIST_END);
    crc32c(&b)
}

fn nbt(value: &Nbt) -> u32 {
    match value {
        Nbt::Byte(v) => crc32c(&[TAG_BYTE, *v as u8]),
        Nbt::Short(v) => {
            let mut b = vec![TAG_SHORT];
            b.extend_from_slice(&v.to_le_bytes());
            crc32c(&b)
        }
        Nbt::Int(v) => int(*v),
        Nbt::Long(v) => {
            let mut b = vec![TAG_LONG];
            b.extend_from_slice(&v.to_le_bytes());
            crc32c(&b)
        }
        Nbt::Float(v) => {
            let mut b = vec![TAG_FLOAT];
            b.extend_from_slice(&v.to_bits().to_le_bytes());
            crc32c(&b)
        }
        Nbt::Double(v) => {
            let mut b = vec![TAG_DOUBLE];
            b.extend_from_slice(&v.to_bits().to_le_bytes());
            crc32c(&b)
        }
        Nbt::String(v) => string(v),
        Nbt::List(items) => list(&items.iter().map(nbt).collect::<Vec<_>>()),
        Nbt::Compound(entries) => map(entries.iter().map(|(k, v)| (string(k), nbt(v))).collect()),
        Nbt::ByteArray(_) | Nbt::IntArray(_) | Nbt::LongArray(_) => crc32c(&[TAG_EMPTY]),
    }
}

fn enchantments(entries: &[(i32, i32)], lookups: &RegistryLookups) -> Option<u32> {
    let mut hashed = Vec::with_capacity(entries.len());
    for &(id, level) in entries {
        let name = lookups.name("minecraft:enchantment", id)?;
        hashed.push((string(name), int(level)));
    }
    Some(map(hashed))
}

/// The names of the components [`component_hash`] encodes.
fn component_name(component: &DataComponent) -> Option<&'static str> {
    Some(match component {
        DataComponent::Damage(_) => "minecraft:damage",
        DataComponent::MaxDamage(_) => "minecraft:max_damage",
        DataComponent::MaxStackSize(_) => "minecraft:max_stack_size",
        DataComponent::RepairCost(_) => "minecraft:repair_cost",
        DataComponent::Unbreakable => "minecraft:unbreakable",
        DataComponent::CustomName(_) => "minecraft:custom_name",
        DataComponent::ItemName(_) => "minecraft:item_name",
        DataComponent::CustomData(_) => "minecraft:custom_data",
        DataComponent::Lore(_) => "minecraft:lore",
        DataComponent::ItemModel(_) => "minecraft:item_model",
        DataComponent::EnchantmentGlintOverride(_) => "minecraft:enchantment_glint_override",
        DataComponent::Enchantments(_) => "minecraft:enchantments",
        DataComponent::StoredEnchantments(_) => "minecraft:stored_enchantments",
        DataComponent::BundleContents(_) => "minecraft:bundle_contents",
        _ => return None,
    })
}

/// The hash of one component's value, `None` for components not encoded here.
pub fn component_hash(component: &DataComponent, lookups: &RegistryLookups) -> Option<i32> {
    let hash = match component {
        DataComponent::Damage(v)
        | DataComponent::MaxDamage(v)
        | DataComponent::MaxStackSize(v)
        | DataComponent::RepairCost(v) => int(*v),
        DataComponent::Unbreakable | DataComponent::CreativeSlotLock | DataComponent::Glider => {
            map(Vec::new())
        }
        DataComponent::CustomName(text) | DataComponent::ItemName(text) => nbt(text),
        DataComponent::CustomData(data) => nbt(data),
        DataComponent::Lore(lines) => list(&lines.iter().map(nbt).collect::<Vec<_>>()),
        DataComponent::ItemModel(name) => string(name),
        DataComponent::EnchantmentGlintOverride(v) => boolean(*v),
        DataComponent::Enchantments(entries) | DataComponent::StoredEnchantments(entries) => {
            enchantments(entries, lookups)?
        }
        DataComponent::BundleContents(stacks) => {
            let mut hashed = Vec::with_capacity(stacks.len());
            for stack in stacks {
                let mut entries = vec![
                    (string("id"), string(lookups.item_name(stack.item_id)?)),
                    (string("count"), int(stack.count)),
                ];
                if !stack.added.is_empty() {
                    let mut components = Vec::with_capacity(stack.added.len());
                    for component in &stack.added {
                        let name = component_name(component)?;
                        components.push((string(name), component_hash(component, lookups)? as u32));
                    }
                    entries.push((string("components"), map(components)));
                }
                hashed.push(map(entries));
            }
            list(&hashed)
        }
        _ => return None,
    };
    Some(hash as i32)
}

/// The hashed components of `slot`, ordered by component id, for a click packet.
pub fn slot_components(slot: &Slot, lookups: &RegistryLookups) -> Vec<(i32, i32)> {
    let mut out: Vec<(i32, i32)> = slot
        .added
        .iter()
        .filter_map(|c| Some((c.id(), component_hash(c, lookups)?)))
        .collect();
    out.sort_unstable_by_key(|&(id, _)| id);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32c_matches_the_standard_check_value() {
        assert_eq!(crc32c(b"123456789"), 0xE306_9283);
    }

    #[test]
    fn a_single_enchantment_matches_a_recorded_click() {
        // Sharpness 5 in a recorded 1.21.11 click packet.
        let entry = map(vec![(string("minecraft:sharpness"), int(5))]);
        assert_eq!(entry, 1_722_377_199);
    }
}
