//! Armour trims: a pattern texture of the player's jar recoloured with a material's palette, as
//! the jar's `atlases/armor_trims.json` describes (paletted permutations). A combination is baked
//! into a texture cell the first time somebody near wears it.

use mako_assets::{Image, decode_png};
use mako_protocol::v774::slot::{DataComponent, RegistryHolder, Slot};
use mako_world_v774::RegistryLookups;

pub const TRIM_SLOTS: usize = 32;

/// The first cell of the trim ring, above the passive mobs' region and below the dragon.
pub fn trim_start() -> u16 {
    320
}

const PALETTES: &str = "assets/minecraft/textures/trims/color_palettes";
const PALETTE_KEY: &str = "trim_palette";
/// Materials that have a darker palette for armour of their own material.
const DARKER: [&str; 5] = ["copper", "diamond", "gold", "iron", "netherite"];

/// One baked combination, borrowed from the stack and the registries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrimLook<'a> {
    /// The pattern's asset id, `namespace:name` or `name`.
    pub pattern: &'a str,
    pub palette: &'a str,
    pub darker: bool,
    pub leggings: bool,
}

/// The trim of an armour stack made of `armour` (its texture's name), if it has one.
pub fn trim_of<'a>(
    stack: &'a Slot,
    registries: &'a RegistryLookups,
    armour: &str,
    leggings: bool,
) -> Option<TrimLook<'a>> {
    let trim = stack.added.iter().find_map(|component| match component {
        DataComponent::Trim(trim) => Some(trim),
        _ => None,
    })?;
    let pattern = match &trim.pattern {
        RegistryHolder::Registry(id) => registries.name("minecraft:trim_pattern", *id)?,
        RegistryHolder::Direct(data) => &data.asset_id,
    };
    let (mut palette, mut darker) = match &trim.material {
        RegistryHolder::Registry(id) => {
            let name = registries.name("minecraft:trim_material", *id)?;
            (name.strip_prefix("minecraft:").unwrap_or(name), false)
        }
        RegistryHolder::Direct(data) => (data.asset_base.as_str(), false),
    };
    let own = match &trim.material {
        RegistryHolder::Direct(data) => data
            .override_armor_assets
            .iter()
            .find(|(asset, _)| asset.strip_prefix("minecraft:").unwrap_or(asset) == armour),
        RegistryHolder::Registry(_) => None,
    };
    if let Some((_, other)) = own {
        palette = other;
    } else if palette == armour && DARKER.contains(&palette) {
        darker = true;
    }
    Some(TrimLook {
        pattern,
        palette,
        darker,
        leggings,
    })
}

#[derive(Debug)]
struct Entry {
    pattern: String,
    palette: String,
    darker: bool,
    leggings: bool,
    /// Whether the jar had both textures; a miss is kept so it is not read again every frame.
    drawn: bool,
    used: u64,
}

impl Entry {
    fn is(&self, look: TrimLook<'_>) -> bool {
        self.leggings == look.leggings
            && self.darker == look.darker
            && self.pattern == look.pattern
            && self.palette == look.palette
    }
}

#[derive(Debug, Default)]
pub struct Trims {
    ring: Vec<Entry>,
    frame: u64,
    uploads: Vec<(u16, Image)>,
}

impl Trims {
    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    /// Bakes `look` if it has no cell yet. `read` returns a file of the player's jar.
    pub fn ensure(&mut self, look: TrimLook<'_>, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) {
        if let Some(entry) = self.ring.iter_mut().find(|entry| entry.is(look)) {
            entry.used = self.frame;
            return;
        }
        let index = if self.ring.len() < TRIM_SLOTS {
            self.ring.len()
        } else {
            let oldest = self.ring.iter().enumerate().min_by_key(|(_, e)| e.used);
            match oldest {
                // Every cell is on screen this frame: leave the newcomer without a trim.
                Some((index, entry)) if entry.used < self.frame => index,
                _ => return,
            }
        };
        let image = bake(look, read);
        let entry = Entry {
            pattern: look.pattern.to_string(),
            palette: look.palette.to_string(),
            darker: look.darker,
            leggings: look.leggings,
            drawn: image.is_some(),
            used: self.frame,
        };
        if index == self.ring.len() {
            self.ring.push(entry);
        } else {
            self.ring[index] = entry;
        }
        if let Some(image) = image {
            self.uploads.push((trim_start() + index as u16, image));
        }
    }

    pub fn cell(&self, look: TrimLook<'_>) -> Option<u16> {
        let index = self.ring.iter().position(|entry| entry.is(look))?;
        self.ring[index].drawn.then(|| trim_start() + index as u16)
    }

    pub fn drain_uploads(&mut self) -> std::vec::Drain<'_, (u16, Image)> {
        self.uploads.drain(..)
    }
}

fn bake(look: TrimLook<'_>, read: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Option<Image> {
    let (namespace, name) = look
        .pattern
        .split_once(':')
        .unwrap_or(("minecraft", look.pattern));
    let layer = if look.leggings {
        "humanoid_leggings"
    } else {
        "humanoid"
    };
    let mut load = |path: String| read(&path).and_then(|bytes| decode_png(&bytes).ok());
    let mut image = load(format!(
        "assets/{namespace}/textures/trims/entity/{layer}/{name}.png"
    ))?;
    let key = load(format!("{PALETTES}/{PALETTE_KEY}.png"))?;
    let suffix = if look.darker { "_darker" } else { "" };
    let palette = load(format!("{PALETTES}/{}{suffix}.png", look.palette))?;
    recolour(&mut image, &key, &palette);
    Some(image)
}

/// Every texel whose colour is one of the key palette's takes the material palette's colour at
/// the same place.
fn recolour(image: &mut Image, key: &Image, palette: &Image) {
    for texel in image.rgba.as_chunks_mut::<4>().0 {
        if texel[3] == 0 {
            continue;
        }
        let found = key
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(palette.rgba.as_chunks::<4>().0)
            .find(|(from, _)| from[..3] == texel[..3]);
        if let Some((_, to)) = found {
            texel[..3].copy_from_slice(&to[..3]);
            texel[3] = ((u16::from(texel[3]) * u16::from(to[3])) / 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use mako_protocol::v774::nbt::Nbt;
    use mako_protocol::v774::slot::{ArmorTrim, TrimMaterialData, TrimPatternData};

    use super::*;

    fn stack(material: &str, overrides: &[(&str, &str)]) -> Slot {
        Slot {
            count: 1,
            item_id: 1,
            added: vec![DataComponent::Trim(Box::new(ArmorTrim {
                material: RegistryHolder::Direct(Box::new(TrimMaterialData {
                    asset_base: material.to_string(),
                    override_armor_assets: overrides
                        .iter()
                        .map(|(a, b)| (a.to_string(), b.to_string()))
                        .collect(),
                    description: Nbt::String(String::new()),
                })),
                pattern: RegistryHolder::Direct(Box::new(TrimPatternData {
                    asset_id: "minecraft:wild".to_string(),
                    description: Nbt::String(String::new()),
                    decal: false,
                })),
            }))],
            removed: Vec::new(),
        }
    }

    #[test]
    fn armour_of_the_trim_material_takes_the_darker_palette() {
        let registries = RegistryLookups::default();
        let gold = stack("gold", &[]);
        let on_gold = trim_of(&gold, &registries, "gold", false).unwrap();
        assert_eq!((on_gold.palette, on_gold.darker), ("gold", true));
        assert!(!trim_of(&gold, &registries, "iron", false).unwrap().darker);
        let resin = stack("resin", &[]);
        assert!(!trim_of(&resin, &registries, "resin", false).unwrap().darker);
        let named = stack("gold", &[("minecraft:iron", "gold_darker")]);
        let look = trim_of(&named, &registries, "iron", false).unwrap();
        assert_eq!((look.palette, look.darker), ("gold_darker", false));
    }

    fn image(texels: &[[u8; 4]]) -> Image {
        Image {
            width: texels.len() as u32,
            height: 1,
            rgba: texels.concat(),
        }
    }

    #[test]
    fn a_trim_takes_the_materials_colours_and_keeps_its_holes() {
        let mut trim = image(&[[10, 10, 10, 255], [20, 20, 20, 255], [20, 20, 20, 0]]);
        let key = image(&[[10, 10, 10, 255], [20, 20, 20, 255]]);
        let palette = image(&[[200, 0, 0, 255], [0, 200, 0, 255]]);
        recolour(&mut trim, &key, &palette);
        assert_eq!(trim.rgba, [200, 0, 0, 255, 0, 200, 0, 255, 20, 20, 20, 0]);
    }
}
