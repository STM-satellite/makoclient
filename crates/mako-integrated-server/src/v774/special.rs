//! The special crafting recipes of 1.21.11: decorated pots, tool repair, armor dyeing and
//! firework rockets. They have no fixed pattern, so they match on the grid contents and build
//! the result from the stacks' components. They are not in the recipe book (the real server
//! sends no entries for them: oracle run 50479325517).
//!
//! Constants: dye colors, the 5 % repair bonus, the pot slot order and the rocket limits
//! are the Minecraft Wiki's (Dye, Anvil mechanics / Crafting, Decorated Pot, Firework Rocket).

use std::sync::Arc;

use mako_protocol::v774::slot::{DataComponent, FireworkExplosion, Fireworks, Slot};
use mako_world_v774::ItemRegistry;

/// Dye item and the color it adds to leather (Wiki: Dye).
const DYES: [(&str, i32); 16] = [
    ("white_dye", 0xf9fffe),
    ("orange_dye", 0xf9801d),
    ("magenta_dye", 0xc74ebd),
    ("light_blue_dye", 0x3ab3da),
    ("yellow_dye", 0xfed83d),
    ("lime_dye", 0x80c71f),
    ("pink_dye", 0xf38baa),
    ("gray_dye", 0x474f52),
    ("light_gray_dye", 0x9d9d97),
    ("cyan_dye", 0x169c9c),
    ("purple_dye", 0x8932b8),
    ("blue_dye", 0x3c44aa),
    ("brown_dye", 0x835432),
    ("green_dye", 0x5e7c16),
    ("red_dye", 0xb02e26),
    ("black_dye", 0x1d1d21),
];

/// The colours a dye gives a firework star (Wiki: Dye, firework colour).
const FIREWORK_COLOURS: [i32; 16] = [
    0xf0f0f0, 0xeb8844, 0xc354cd, 0x6689d3, 0xdecf2a, 0x41cd34, 0xd88198, 0x434343, 0xababab,
    0x287697, 0x7b2fbe, 0x253192, 0x51301a, 0x3b511a, 0xb3312c, 0x1e1b1b,
];
/// The star shapes the extra ingredients pick (Wiki: Firework Star): large ball, star,
/// creeper face and burst.
const STAR_SHAPES: [(&str, i32); 3] = [("fire_charge", 1), ("gold_nugget", 2), ("feather", 4)];
const STAR_HEADS: [&str; 7] = [
    "skeleton_skull",
    "wither_skeleton_skull",
    "creeper_head",
    "player_head",
    "dragon_head",
    "zombie_head",
    "piglin_head",
];
const MAX_GUNPOWDER: i32 = 3;
const MAX_STARS: usize = 7;
const ROCKETS_PER_CRAFT: i32 = 3;
const POT_GRID_WIDTH: usize = 3;
/// Grid cells of the pot's four sides, in the order of the `pot_decorations` component:
/// back (top), left, right, front (bottom) (Wiki: Decorated Pot).
const POT_CELLS: [usize; 4] = [1, 3, 5, 7];
/// Percent of an item's durability added by repairing (Wiki: Crafting, repairing).
const REPAIR_BONUS_PERCENT: i32 = 5;

/// Item ids and the (id, value) pairs a recipe looks up.
type Pairs = Vec<(i32, i32)>;

/// Which special recipes the data pack holds, and the ids they need.
#[derive(Debug, Clone, Default)]
pub struct Specials {
    repair: Option<Pairs>,
    dye: Option<(Arc<[i32]>, Pairs)>,
    rocket: Option<[i32; 4]>,
    pot: Option<(Arc<[i32]>, i32)>,
    /// Arrow, lingering potion, tipped arrow.
    tipped: Option<[i32; 3]>,
    /// Shield, then the banner item ids with the dye index of each.
    shield: Option<(i32, Pairs)>,
    star: Option<StarIds>,
    /// The data pack has the fade recipe (a star and dyes).
    fade: bool,
    /// The banner item ids.
    banners: Option<Arc<[i32]>>,
    /// Written book, writable book.
    books: Option<[i32; 2]>,
    /// Filled map, empty map, paper.
    maps: Option<[i32; 3]>,
    cloning_maps: bool,
    extending_maps: bool,
}

/// Registry ids of the curses (binding, vanishing) in the real client's enchantment list
/// (oracle `enchantments.json`: 2 and 41).
const CURSES: [i32; 2] = [2, 41];

/// The item ids of a firework star recipe.
#[derive(Debug, Clone)]
struct StarIds {
    star: i32,
    powder: i32,
    dyes: Pairs,
    shapes: Pairs,
    trail: i32,
    twinkle: i32,
}

/// The data pack types of the supported special recipes.
pub const REPAIR: &str = "minecraft:crafting_special_repairitem";
pub const ARMOR_DYE: &str = "minecraft:crafting_special_armordye";
pub const ROCKET: &str = "minecraft:crafting_special_firework_rocket";
pub const POT: &str = "minecraft:crafting_decorated_pot";
pub const TIPPED_ARROW: &str = "minecraft:crafting_special_tippedarrow";
pub const SHIELD_DECORATION: &str = "minecraft:crafting_special_shielddecoration";
pub const FIREWORK_STAR: &str = "minecraft:crafting_special_firework_star";
pub const FIREWORK_STAR_FADE: &str = "minecraft:crafting_special_firework_star_fade";
pub const BANNER_DUPLICATE: &str = "minecraft:crafting_special_bannerduplicate";
pub const BOOK_CLONING: &str = "minecraft:crafting_special_bookcloning";
pub const MAP_CLONING: &str = "minecraft:crafting_special_mapcloning";
pub const MAP_EXTENDING: &str = "minecraft:crafting_special_mapextending";

pub fn is_special(kind: &str) -> bool {
    [
        REPAIR,
        ARMOR_DYE,
        ROCKET,
        POT,
        TIPPED_ARROW,
        SHIELD_DECORATION,
        FIREWORK_STAR,
        FIREWORK_STAR_FADE,
        BANNER_DUPLICATE,
        BOOK_CLONING,
        MAP_CLONING,
        MAP_EXTENDING,
    ]
    .contains(&kind)
}

impl Specials {
    /// `kinds` are the types of the recipe files; `dyeable` and `pot_items` are the item ids
    /// of the tags `minecraft:dyeable` and `minecraft:decorated_pot_ingredients`.
    pub fn new(
        items: &ItemRegistry,
        kinds: &[&str],
        dyeable: Arc<[i32]>,
        pot_items: Arc<[i32]>,
    ) -> Self {
        let has = |kind: &str| kinds.contains(&kind);
        let id = |name: &str| items.index(name).map(i32::from);
        let mut specials = Self::default();
        if has(REPAIR) {
            let damageable: Pairs = (0..items.item_count())
                .filter_map(|index| {
                    let entry = items.item(u16::try_from(index).ok()?)?;
                    (entry.is_damageable && entry.max_damage > 0)
                        .then_some((i32::try_from(index).ok()?, entry.max_damage))
                })
                .collect();
            specials.repair = Some(damageable);
        }
        if has(ARMOR_DYE) && !dyeable.is_empty() {
            let dyes = DYES
                .iter()
                .filter_map(|(name, rgb)| Some((id(&format!("minecraft:{name}"))?, *rgb)))
                .collect();
            specials.dye = Some((dyeable, dyes));
        }
        if has(ROCKET)
            && let (Some(paper), Some(powder), Some(star), Some(rocket)) = (
                id("minecraft:paper"),
                id("minecraft:gunpowder"),
                id("minecraft:firework_star"),
                id("minecraft:firework_rocket"),
            )
        {
            specials.rocket = Some([paper, powder, star, rocket]);
        }
        if has(POT)
            && !pot_items.is_empty()
            && let Some(pot) = id("minecraft:decorated_pot")
        {
            specials.pot = Some((pot_items, pot));
        }
        if has(TIPPED_ARROW)
            && let (Some(arrow), Some(potion), Some(tipped)) = (
                id("minecraft:arrow"),
                id("minecraft:lingering_potion"),
                id("minecraft:tipped_arrow"),
            )
        {
            specials.tipped = Some([arrow, potion, tipped]);
        }
        if has(SHIELD_DECORATION)
            && let Some(shield) = id("minecraft:shield")
        {
            let banners: Pairs = DYES
                .iter()
                .enumerate()
                .filter_map(|(index, (name, _))| {
                    let colour = name.strip_suffix("_dye")?;
                    Some((id(&format!("minecraft:{colour}_banner"))?, index as i32))
                })
                .collect();
            specials.shield = Some((shield, banners));
        }
        if (has(FIREWORK_STAR) || has(FIREWORK_STAR_FADE))
            && let (Some(star), Some(powder), Some(trail), Some(twinkle)) = (
                id("minecraft:firework_star"),
                id("minecraft:gunpowder"),
                id("minecraft:diamond"),
                id("minecraft:glowstone_dust"),
            )
        {
            let dyes: Pairs = DYES
                .iter()
                .enumerate()
                .filter_map(|(index, (name, _))| {
                    Some((id(&format!("minecraft:{name}"))?, FIREWORK_COLOURS[index]))
                })
                .collect();
            let mut shapes: Pairs = STAR_SHAPES
                .iter()
                .filter_map(|(name, shape)| Some((id(&format!("minecraft:{name}"))?, *shape)))
                .collect();
            shapes.extend(
                STAR_HEADS
                    .iter()
                    .filter_map(|name| Some((id(&format!("minecraft:{name}"))?, 3))),
            );
            specials.star = Some(StarIds {
                star,
                powder,
                dyes,
                shapes,
                trail,
                twinkle,
            });
            specials.fade = has(FIREWORK_STAR_FADE);
        }
        if has(BANNER_DUPLICATE) {
            let ids: Vec<i32> = DYES
                .iter()
                .filter_map(|(name, _)| {
                    id(&format!("minecraft:{}_banner", name.strip_suffix("_dye")?))
                })
                .collect();
            specials.banners = Some(ids.into());
        }
        if has(BOOK_CLONING)
            && let (Some(written), Some(writable)) =
                (id("minecraft:written_book"), id("minecraft:writable_book"))
        {
            specials.books = Some([written, writable]);
        }
        if (has(MAP_CLONING) || has(MAP_EXTENDING))
            && let (Some(filled), Some(empty), Some(paper)) = (
                id("minecraft:filled_map"),
                id("minecraft:map"),
                id("minecraft:paper"),
            )
        {
            specials.maps = Some([filled, empty, paper]);
            specials.cloning_maps = has(MAP_CLONING);
            specials.extending_maps = has(MAP_EXTENDING);
        }
        specials
    }

    /// The grid cell whose one item the recipe hands back when the result is taken (the
    /// original banner, book or map of a copy; real server, oracle scenarios c12 to c14).
    pub fn kept(&self, grid: &[&Slot], width: usize) -> Option<usize> {
        let present: Vec<&Slot> = grid.iter().copied().filter(|s| !s.is_empty()).collect();
        let (source, _) = self
            .banner_duplicate(&present)
            .or_else(|| self.book_clone(&present))?;
        let _ = width;
        grid.iter().position(|s| std::ptr::eq(*s, source))
    }

    /// The result of the grid (row-major, `width` per row) when a special recipe fits.
    pub fn craft(&self, grid: &[&Slot], width: usize) -> Option<Slot> {
        let present: Vec<&Slot> = grid.iter().copied().filter(|s| !s.is_empty()).collect();
        if present.is_empty() {
            return None;
        }
        self.pot(grid, width)
            .or_else(|| self.repair(&present))
            .or_else(|| self.dye(&present))
            .or_else(|| self.rocket(&present))
            .or_else(|| self.tipped_arrow(grid, width))
            .or_else(|| self.shield_decoration(&present))
            .or_else(|| self.firework_star(&present))
            .or_else(|| self.firework_star_fade(&present))
            .or_else(|| self.banner_duplicate(&present).map(|(_, made)| made))
            .or_else(|| self.book_clone(&present).map(|(_, made)| made))
            .or_else(|| self.map_clone(&present).map(|(_, made)| made))
            .or_else(|| self.map_extend(grid, width))
    }

    /// A banner with patterns and a plain banner of the same colour: a copy of the first.
    fn banner_duplicate<'a>(&self, present: &[&'a Slot]) -> Option<(&'a Slot, Slot)> {
        let banners = self.banners.as_ref()?;
        let [first, second] = present else {
            return None;
        };
        let layers = |s: &Slot| {
            s.added.iter().find_map(|c| match c {
                DataComponent::BannerPatterns(l) => Some(l.len()),
                _ => None,
            })
        };
        if first.item_id != second.item_id
            || !banners.contains(&first.item_id)
            || first.count != 1
            || second.count != 1
        {
            return None;
        }
        let (patterned, plain) = match (layers(first).unwrap_or(0), layers(second).unwrap_or(0)) {
            (a, 0) if a > 0 => (*first, *second),
            (0, b) if b > 0 => (*second, *first),
            _ => return None,
        };
        let _ = plain;
        Some((
            patterned,
            Slot {
                count: 1,
                ..patterned.clone()
            },
        ))
    }

    /// A written book (an original or a copy of one) with writable books: one copy of the
    /// book, one generation further, for each writable book.
    fn book_clone<'a>(&self, present: &[&'a Slot]) -> Option<(&'a Slot, Slot)> {
        let [written, writable] = self.books?;
        let mut source = None;
        let mut blank = 0;
        for stack in present {
            if stack.item_id == written && stack.count == 1 && source.is_none() {
                source = Some(*stack);
            } else if stack.item_id == writable && stack.count == 1 {
                blank += 1;
            } else {
                return None;
            }
        }
        let source = source?;
        if blank == 0 {
            return None;
        }
        let mut made = Slot {
            count: blank,
            ..source.clone()
        };
        for component in &mut made.added {
            if let DataComponent::WrittenBookContent(content) = component {
                // Generations: 0 original, 1 copy of the original; a copy of a copy is not allowed.
                if content.generation >= 2 {
                    return None;
                }
                content.generation += 1;
            }
        }
        Some((source, made))
    }

    /// A filled map with empty maps: the map and one more copy for each empty map.
    fn map_clone<'a>(&self, present: &[&'a Slot]) -> Option<(&'a Slot, Slot)> {
        if !self.cloning_maps {
            return None;
        }
        let [filled, empty, _] = self.maps?;
        let mut source = None;
        let mut blank = 0;
        for stack in present {
            if stack.item_id == filled && stack.count == 1 && source.is_none() {
                source = Some(*stack);
            } else if stack.item_id == empty && stack.count == 1 {
                blank += 1;
            } else {
                return None;
            }
        }
        let source = source?;
        if blank == 0 {
            return None;
        }
        Some((
            source,
            Slot {
                count: blank + 1,
                ..source.clone()
            },
        ))
    }

    /// A filled map in the middle of eight paper. The real result is a new map one scale
    /// larger; the new id is made when it is taken (`Menu::taken`).
    fn map_extend(&self, grid: &[&Slot], width: usize) -> Option<Slot> {
        if !self.extending_maps {
            return None;
        }
        let [filled, _, paper] = self.maps?;
        if width != 3 || grid.len() != 9 || grid[4].item_id != filled || grid[4].is_empty() {
            return None;
        }
        let ring = grid
            .iter()
            .enumerate()
            .all(|(cell, s)| cell == 4 || (!s.is_empty() && s.item_id == paper));
        // The real server's preview carries `map_post_processing` 1 (scale), oracle c15.
        ring.then(|| {
            let mut result = Slot {
                count: 1,
                ..grid[4].clone()
            };
            result
                .added
                .retain(|c| !matches!(c, DataComponent::MapPostProcessing(_)));
            result.added.push(DataComponent::MapPostProcessing(1));
            result
        })
    }

    /// Eight arrows around a lingering potion give eight tipped arrows with its effects.
    fn tipped_arrow(&self, grid: &[&Slot], width: usize) -> Option<Slot> {
        let [arrow, potion, tipped] = self.tipped?;
        if width != 3 || grid.len() != 9 {
            return None;
        }
        let centre = grid[4];
        if centre.item_id != potion || centre.is_empty() {
            return None;
        }
        if grid
            .iter()
            .enumerate()
            .any(|(cell, s)| cell != 4 && (s.is_empty() || s.item_id != arrow))
        {
            return None;
        }
        let contents = centre
            .added
            .iter()
            .find(|c| matches!(c, DataComponent::PotionContents(_)))?
            .clone();
        Some(Slot {
            count: 8,
            item_id: tipped,
            added: vec![contents],
            removed: Vec::new(),
        })
    }

    /// A shield without a design and a banner give the shield with the banner's patterns and
    /// base colour.
    fn shield_decoration(&self, present: &[&Slot]) -> Option<Slot> {
        let (shield_id, banners) = self.shield.as_ref()?;
        let [first, second] = present else {
            return None;
        };
        let (shield, banner) = if first.item_id == *shield_id {
            (*first, *second)
        } else {
            (*second, *first)
        };
        if shield.item_id != *shield_id || shield.count != 1 || banner.count != 1 {
            return None;
        }
        let (_, colour) = banners.iter().find(|(id, _)| *id == banner.item_id)?;
        let decorated = |c: &DataComponent| {
            matches!(
                c,
                DataComponent::BannerPatterns(_) | DataComponent::BaseColor(_)
            )
        };
        if shield.added.iter().any(decorated) {
            return None;
        }
        let mut added = shield.added.clone();
        if let Some(patterns) = banner
            .added
            .iter()
            .find(|c| matches!(c, DataComponent::BannerPatterns(_)))
        {
            added.push(patterns.clone());
        }
        added.push(DataComponent::BaseColor(*colour));
        Some(Slot {
            count: 1,
            item_id: *shield_id,
            added,
            removed: Vec::new(),
        })
    }

    /// Gunpowder, at least one dye and at most one shape, trail and twinkle ingredient make a
    /// firework star; its colours are the dyes in grid order.
    fn firework_star(&self, present: &[&Slot]) -> Option<Slot> {
        let ids = self.star.as_ref()?;
        let (mut powders, mut shape, mut trail, mut twinkle) = (0, None, false, false);
        let mut colours = Vec::new();
        for stack in present {
            if stack.count != 1 {
                return None;
            }
            let id = stack.item_id;
            if id == ids.powder {
                powders += 1;
            } else if let Some((_, rgb)) = ids.dyes.iter().find(|(d, _)| *d == id) {
                colours.push(*rgb);
            } else if let Some((_, kind)) = ids.shapes.iter().find(|(d, _)| *d == id) {
                if shape.replace(*kind).is_some() {
                    return None;
                }
            } else if id == ids.trail && !trail {
                trail = true;
            } else if id == ids.twinkle && !twinkle {
                twinkle = true;
            } else {
                return None;
            }
        }
        if powders != 1 || colours.is_empty() {
            return None;
        }
        Some(Slot {
            count: 1,
            item_id: ids.star,
            added: vec![DataComponent::FireworkExplosion(Box::new(
                FireworkExplosion {
                    shape: shape.unwrap_or(0),
                    colors: colours,
                    fade_colors: Vec::new(),
                    has_trail: trail,
                    has_twinkle: twinkle,
                },
            ))],
            removed: Vec::new(),
        })
    }

    /// A firework star and dyes make a copy of the star whose fade colours are the dyes in grid
    /// order (real server, oracle scenario c20: one star, two dyes, fade list of two).
    fn firework_star_fade(&self, present: &[&Slot]) -> Option<Slot> {
        let ids = self.star.as_ref().filter(|_| self.fade)?;
        let mut star = None;
        let mut fades = Vec::new();
        for stack in present {
            if stack.count != 1 {
                return None;
            }
            if stack.item_id == ids.star {
                if star.replace(*stack).is_some() {
                    return None;
                }
            } else if let Some((_, rgb)) = ids.dyes.iter().find(|(d, _)| *d == stack.item_id) {
                fades.push(*rgb);
            } else {
                return None;
            }
        }
        let star = star?;
        if fades.is_empty() {
            return None;
        }
        let mut made = Slot {
            count: 1,
            ..(*star).clone()
        };
        let mut explosion = None;
        for component in &mut made.added {
            if let DataComponent::FireworkExplosion(e) = component {
                e.fade_colors = fades.clone();
                explosion = Some(());
            }
        }
        if explosion.is_none() {
            made.added.push(DataComponent::FireworkExplosion(Box::new(
                FireworkExplosion {
                    shape: 0,
                    colors: Vec::new(),
                    fade_colors: fades,
                    has_trail: false,
                    has_twinkle: false,
                },
            )));
        }
        Some(made)
    }

    fn pot(&self, grid: &[&Slot], width: usize) -> Option<Slot> {
        let (ingredients, pot) = self.pot.as_ref()?;
        if width != POT_GRID_WIDTH || grid.len() != POT_GRID_WIDTH * POT_GRID_WIDTH {
            return None;
        }
        let sides = POT_CELLS.map(|cell| grid[cell]);
        let all_sides = sides
            .iter()
            .all(|s| !s.is_empty() && ingredients.binary_search(&s.item_id).is_ok());
        let corners_empty = grid
            .iter()
            .enumerate()
            .all(|(cell, s)| POT_CELLS.contains(&cell) || s.is_empty());
        (all_sides && corners_empty).then(|| Slot {
            count: 1,
            item_id: *pot,
            added: vec![DataComponent::PotDecorations(
                sides.iter().map(|s| s.item_id).collect(),
            )],
            removed: Vec::new(),
        })
    }

    fn repair(&self, present: &[&Slot]) -> Option<Slot> {
        let damageable = self.repair.as_ref()?;
        let [a, b] = present else {
            return None;
        };
        if a.item_id != b.item_id || a.count != 1 || b.count != 1 {
            return None;
        }
        let max = damageable
            .iter()
            .find(|(id, _)| *id == a.item_id)
            .map(|(_, max)| *max)?;
        let left = |s: &Slot| max - damage_of(s).min(max);
        let bonus = max * REPAIR_BONUS_PERCENT / 100;
        let damage = (max - (left(a) + left(b) + bonus)).max(0);
        let mut added = Vec::new();
        if damage > 0 {
            added.push(DataComponent::Damage(damage));
        }
        // Real server (oracle c24): joining two tools in the grid drops every enchantment but
        // the curses.
        let mut curses: Vec<(i32, i32)> = Vec::new();
        for stack in [a, b] {
            for component in &stack.added {
                let DataComponent::Enchantments(list) = component else {
                    continue;
                };
                for &(id, level) in list.iter().filter(|(id, _)| CURSES.contains(id)) {
                    match curses.iter_mut().find(|(known, _)| *known == id) {
                        Some(entry) => entry.1 = entry.1.max(level),
                        None => curses.push((id, level)),
                    }
                }
            }
        }
        if !curses.is_empty() {
            added.push(DataComponent::Enchantments(curses));
        }
        Some(Slot {
            count: 1,
            item_id: a.item_id,
            added,
            removed: Vec::new(),
        })
    }

    fn dye(&self, present: &[&Slot]) -> Option<Slot> {
        let (dyeable, dyes) = self.dye.as_ref()?;
        let mut armor = None;
        let (mut sum, mut max_sum, mut count) = ([0i32; 3], 0i32, 0i32);
        let mut add = |rgb: i32| {
            let channels = [(rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff];
            for (total, c) in sum.iter_mut().zip(channels) {
                *total += c;
            }
            max_sum += channels.into_iter().max().unwrap_or(0);
            count += 1;
        };
        for stack in present {
            if dyeable.binary_search(&stack.item_id).is_ok() {
                if armor.is_some() || stack.count != 1 {
                    return None;
                }
                armor = Some(*stack);
                if let Some(color) = dyed_color(stack) {
                    add(color);
                }
            } else {
                let (_, rgb) = dyes.iter().find(|(id, _)| *id == stack.item_id)?;
                add(*rgb);
            }
        }
        let armor = armor?;
        if count == 0 || (present.len() as i32 - 1) <= 0 {
            return None;
        }
        let average = sum.map(|c| c / count);
        let average_max = max_sum / count;
        let highest = average.into_iter().max().unwrap_or(0).max(1);
        let [r, g, b] = average.map(|c| (c * average_max / highest).min(0xff));
        let mut added: Vec<DataComponent> = armor
            .added
            .iter()
            .filter(|c| !matches!(c, DataComponent::DyedColor(_)))
            .cloned()
            .collect();
        added.push(DataComponent::DyedColor((r << 16) | (g << 8) | b));
        Some(Slot {
            count: 1,
            item_id: armor.item_id,
            added,
            removed: Vec::new(),
        })
    }

    fn rocket(&self, present: &[&Slot]) -> Option<Slot> {
        let [paper, powder, star, rocket] = self.rocket?;
        let (mut papers, mut powders) = (0, 0);
        let mut explosions = Vec::new();
        for stack in present {
            if stack.count != 1 {
                return None;
            }
            if stack.item_id == paper {
                papers += 1;
            } else if stack.item_id == powder {
                powders += 1;
            } else if stack.item_id == star {
                let explosion = stack.added.iter().find_map(|c| match c {
                    DataComponent::FireworkExplosion(e) => Some((**e).clone()),
                    _ => None,
                });
                explosions.push(explosion?);
            } else {
                return None;
            }
        }
        if papers != 1 || !(1..=MAX_GUNPOWDER).contains(&powders) || explosions.len() > MAX_STARS {
            return None;
        }
        Some(Slot {
            count: ROCKETS_PER_CRAFT,
            item_id: rocket,
            added: vec![DataComponent::Fireworks(Box::new(Fireworks {
                flight_duration: powders,
                explosions,
            }))],
            removed: Vec::new(),
        })
    }
}

fn damage_of(stack: &Slot) -> i32 {
    stack
        .added
        .iter()
        .find_map(|c| match c {
            DataComponent::Damage(d) => Some(*d),
            _ => None,
        })
        .unwrap_or(0)
        .max(0)
}

fn dyed_color(stack: &Slot) -> Option<i32> {
    stack.added.iter().find_map(|c| match c {
        DataComponent::DyedColor(rgb) => Some(*rgb),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> ItemRegistry {
        let names = [
            ("minecraft:air", 64, None),
            ("minecraft:iron_pickaxe", 1, Some(250)),
            ("minecraft:leather_helmet", 1, None),
            ("minecraft:red_dye", 64, None),
            ("minecraft:blue_dye", 64, None),
            ("minecraft:green_dye", 64, None),
            ("minecraft:white_dye", 64, None),
            ("minecraft:paper", 64, None),
            ("minecraft:gunpowder", 64, None),
            ("minecraft:firework_star", 64, None),
            ("minecraft:firework_rocket", 64, None),
            ("minecraft:brick", 64, None),
            ("minecraft:heart_pottery_sherd", 64, None),
            ("minecraft:decorated_pot", 64, None),
            ("minecraft:arrow", 64, None),
            ("minecraft:lingering_potion", 1, None),
            ("minecraft:tipped_arrow", 64, None),
            ("minecraft:shield", 1, Some(336)),
            ("minecraft:red_banner", 16, None),
            ("minecraft:fire_charge", 64, None),
            ("minecraft:diamond", 64, None),
            ("minecraft:glowstone_dust", 64, None),
        ];
        ItemRegistry::from_listing(names.map(|(name, max, durability)| {
            let mut components = serde_json::Map::new();
            if let Some(d) = durability {
                components.insert("minecraft:max_damage".into(), d.into());
            }
            (name.to_string(), max, components)
        }))
    }

    fn id(items: &ItemRegistry, name: &str) -> i32 {
        i32::from(items.index(&format!("minecraft:{name}")).unwrap())
    }

    fn stack(items: &ItemRegistry, name: &str, added: Vec<DataComponent>) -> Slot {
        Slot {
            count: 1,
            item_id: id(items, name),
            added,
            removed: Vec::new(),
        }
    }

    fn specials(items: &ItemRegistry) -> Specials {
        let sorted = |names: &[&str]| -> Arc<[i32]> {
            let mut ids: Vec<i32> = names.iter().map(|n| id(items, n)).collect();
            ids.sort_unstable();
            ids.into()
        };
        Specials::new(
            items,
            &[
                REPAIR,
                ARMOR_DYE,
                ROCKET,
                POT,
                TIPPED_ARROW,
                SHIELD_DECORATION,
                FIREWORK_STAR,
                FIREWORK_STAR_FADE,
            ],
            sorted(&["leather_helmet"]),
            sorted(&["brick", "heart_pottery_sherd"]),
        )
    }

    fn grid(cells: Vec<(usize, Slot)>, size: usize) -> Vec<Slot> {
        let mut grid = vec![Slot::empty(); size];
        for (cell, slot) in cells {
            grid[cell] = slot;
        }
        grid
    }

    fn craft(specials: &Specials, grid: &[Slot], width: usize) -> Option<Slot> {
        let refs: Vec<&Slot> = grid.iter().collect();
        specials.craft(&refs, width)
    }

    #[test]
    fn eight_arrows_around_a_lingering_potion_make_eight_tipped_arrows() {
        use mako_protocol::v774::slot::PotionContents;
        let items = items();
        let s = specials(&items);
        let contents = DataComponent::PotionContents(Box::new(PotionContents {
            potion_id: Some(5),
            custom_color: None,
            custom_effects: Vec::new(),
            custom_name: None,
        }));
        let mut cells: Vec<(usize, Slot)> = (0..9)
            .filter(|&c| c != 4)
            .map(|c| (c, stack(&items, "arrow", vec![])))
            .collect();
        cells.push((4, stack(&items, "lingering_potion", vec![contents.clone()])));
        let made = craft(&s, &grid(cells.clone(), 9), 3).unwrap();
        assert_eq!((made.item_id, made.count), (id(&items, "tipped_arrow"), 8));
        assert_eq!(made.added, vec![contents]);
        // A missing arrow, or the potion off centre, makes nothing.
        cells.remove(0);
        assert!(craft(&s, &grid(cells, 9), 3).is_none());
    }

    #[test]
    fn a_banner_decorates_a_plain_shield_once() {
        use mako_protocol::v774::slot::{BannerPatternLayer, RegistryHolder};
        let items = items();
        let s = specials(&items);
        let layers = vec![BannerPatternLayer {
            pattern: RegistryHolder::Registry(3),
            color: 11,
        }];
        let banner = stack(
            &items,
            "red_banner",
            vec![DataComponent::BannerPatterns(layers.clone())],
        );
        let shield = stack(&items, "shield", vec![]);
        let made = craft(&s, &grid(vec![(1, banner.clone()), (4, shield)], 9), 3).unwrap();
        assert_eq!(made.item_id, id(&items, "shield"));
        // Red is the 15th dye (index 14).
        assert_eq!(
            made.added,
            vec![
                DataComponent::BannerPatterns(layers),
                DataComponent::BaseColor(14)
            ]
        );
        let done = stack(&items, "shield", vec![DataComponent::BaseColor(2)]);
        assert!(craft(&s, &grid(vec![(0, banner), (1, done)], 4), 2).is_none());
    }

    #[test]
    fn a_firework_star_takes_gunpowder_dyes_and_one_of_each_extra() {
        let items = items();
        let s = specials(&items);
        let cells = vec![
            (0, stack(&items, "gunpowder", vec![])),
            (1, stack(&items, "red_dye", vec![])),
            (2, stack(&items, "blue_dye", vec![])),
            (3, stack(&items, "fire_charge", vec![])),
            (4, stack(&items, "diamond", vec![])),
        ];
        let made = craft(&s, &grid(cells, 9), 3).unwrap();
        let Some(DataComponent::FireworkExplosion(star)) = made.added.first() else {
            panic!("no explosion component");
        };
        assert_eq!(
            (star.shape, star.has_trail, star.has_twinkle),
            (1, true, false)
        );
        assert_eq!(star.colors, vec![0xb3312c, 0x253192]);
        // No dye, or two shape items, make nothing.
        let none = vec![(0, stack(&items, "gunpowder", vec![]))];
        assert!(craft(&s, &grid(none, 9), 3).is_none());
        let two = vec![
            (0, stack(&items, "gunpowder", vec![])),
            (1, stack(&items, "red_dye", vec![])),
            (2, stack(&items, "fire_charge", vec![])),
            (3, stack(&items, "fire_charge", vec![])),
        ];
        assert!(craft(&s, &grid(two, 9), 3).is_none());
    }

    #[test]
    fn dyes_added_to_a_firework_star_become_its_fade_colours() {
        let items = items();
        let s = specials(&items);
        let star = stack(
            &items,
            "firework_star",
            vec![DataComponent::FireworkExplosion(Box::new(
                FireworkExplosion {
                    shape: 0,
                    colors: vec![0xb3312c],
                    fade_colors: Vec::new(),
                    has_trail: false,
                    has_twinkle: false,
                },
            ))],
        );
        let cells = vec![
            (0, star),
            (1, stack(&items, "blue_dye", vec![])),
            (2, stack(&items, "green_dye", vec![])),
        ];
        let made = craft(&s, &grid(cells, 9), 3).unwrap();
        let Some(DataComponent::FireworkExplosion(e)) = made.added.first() else {
            panic!("no explosion component");
        };
        assert_eq!(e.colors, vec![0xb3312c]);
        assert_eq!(e.fade_colors, vec![0x253192, 0x3b511a]);
        // A star alone, or with a non-dye, makes nothing new.
        let alone = vec![(0, stack(&items, "firework_star", vec![]))];
        assert!(craft(&s, &grid(alone, 9), 3).is_none());
    }

    #[test]
    fn two_worn_tools_make_one_with_the_durability_and_five_percent() {
        let items = items();
        let s = specials(&items);
        let tool = |damage| stack(&items, "iron_pickaxe", vec![DataComponent::Damage(damage)]);
        // 250 - 100 + 250 - 200 + 12 = 212 left, so 38 damage.
        let g = grid(vec![(0, tool(100)), (1, tool(200))], 4);
        let made = craft(&s, &g, 2).unwrap();
        assert_eq!(made.added, vec![DataComponent::Damage(38)]);
        // Two nearly new tools cannot go past full.
        let g = grid(vec![(0, tool(10)), (4, tool(5))], 9);
        assert_eq!(craft(&s, &g, 3).unwrap().added, Vec::new());
        // Different items, one item and stacks do not repair.
        let helmet = stack(&items, "leather_helmet", vec![]);
        assert!(craft(&s, &grid(vec![(0, tool(1)), (1, helmet)], 4), 2).is_none());
        assert!(craft(&s, &grid(vec![(0, tool(1))], 4), 2).is_none());
    }

    #[test]
    fn dyes_average_into_the_armor_color() {
        let items = items();
        let s = specials(&items);
        let helmet = stack(&items, "leather_helmet", vec![]);
        let dye = |name| stack(&items, name, vec![]);
        let red = craft(
            &s,
            &grid(vec![(0, helmet.clone()), (1, dye("red_dye"))], 4),
            2,
        )
        .unwrap();
        assert_eq!(red.added, vec![DataComponent::DyedColor(0xb02e26)]);
        // Red and blue: channels average, then scale back to the mean of the brightest channels.
        let mixed = craft(
            &s,
            &grid(
                vec![
                    (0, helmet.clone()),
                    (1, dye("red_dye")),
                    (2, dye("blue_dye")),
                ],
                9,
            ),
            3,
        )
        .unwrap();
        let (r, g, b) = ((0xb0 + 0x3c) / 2, (0x2e + 0x44) / 2, (0x26 + 0xaa) / 2);
        let max = (0xb0 + 0xaa) / 2;
        let top = r.max(g).max(b);
        let want = ((r * max / top) << 16) | ((g * max / top) << 8) | (b * max / top);
        assert_eq!(mixed.added, vec![DataComponent::DyedColor(want)]);
        // An already dyed piece counts as one more color; no dye changes nothing.
        let dyed = stack(
            &items,
            "leather_helmet",
            vec![DataComponent::DyedColor(0xffffff)],
        );
        let again = craft(&s, &grid(vec![(0, dyed), (1, dye("red_dye"))], 4), 2).unwrap();
        assert_eq!(again.added.len(), 1);
        assert!(craft(&s, &grid(vec![(0, helmet)], 4), 2).is_none());
    }

    #[test]
    fn rockets_take_one_paper_up_to_three_powder_and_stars() {
        let items = items();
        let s = specials(&items);
        let paper = stack(&items, "paper", vec![]);
        let powder = stack(&items, "gunpowder", vec![]);
        let g = grid(
            vec![(0, paper.clone()), (1, powder.clone()), (2, powder.clone())],
            9,
        );
        let made = craft(&s, &g, 3).unwrap();
        assert_eq!(
            (made.count, made.item_id),
            (3, id(&items, "firework_rocket"))
        );
        let [DataComponent::Fireworks(f)] = made.added.as_slice() else {
            panic!("no fireworks component");
        };
        assert_eq!(f.flight_duration, 2);
        let four = grid(
            vec![
                (0, paper.clone()),
                (1, powder.clone()),
                (2, powder.clone()),
                (3, powder.clone()),
                (4, powder.clone()),
            ],
            9,
        );
        assert!(craft(&s, &four, 3).is_none());
        assert!(craft(&s, &grid(vec![(0, powder)], 9), 3).is_none());
        assert!(craft(&s, &grid(vec![(0, paper)], 9), 3).is_none());
    }

    #[test]
    fn a_pot_needs_four_sides_in_a_diamond_and_keeps_the_sherds() {
        let items = items();
        let s = specials(&items);
        let brick = stack(&items, "brick", vec![]);
        let sherd = stack(&items, "heart_pottery_sherd", vec![]);
        let g = grid(
            vec![
                (1, brick.clone()),
                (3, sherd.clone()),
                (5, brick.clone()),
                (7, brick.clone()),
            ],
            9,
        );
        let made = craft(&s, &g, 3).unwrap();
        assert_eq!(made.item_id, id(&items, "decorated_pot"));
        assert_eq!(
            made.added,
            vec![DataComponent::PotDecorations(vec![
                id(&items, "brick"),
                id(&items, "heart_pottery_sherd"),
                id(&items, "brick"),
                id(&items, "brick"),
            ])]
        );
        let corner = grid(
            vec![
                (0, brick.clone()),
                (3, brick.clone()),
                (5, brick.clone()),
                (7, brick),
            ],
            9,
        );
        assert!(craft(&s, &corner, 3).is_none());
        assert!(craft(&s, &grid(vec![], 9), 3).is_none());
    }
}
