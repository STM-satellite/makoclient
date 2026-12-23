//! Entity hitbox sizes for 1.21.11 (protocol 774).
//!
//! Widths and heights come from PrismarineJS minecraft-data `pc/1.21.11/entities.json`
//! (MIT License, see THIRD_PARTY_NOTICES.md). `pickable` says whether the crosshair can
//! target the entity; items, orbs, most projectiles, displays and markers cannot.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntitySize {
    pub width: f32,
    pub height: f32,
    pub pickable: bool,
}

const fn size(width: f32, height: f32, pickable: bool) -> EntitySize {
    EntitySize {
        width,
        height,
        pickable,
    }
}

/// Sorted by name for a binary search.
const SIZES: &[(&str, EntitySize)] = &[
    ("acacia_boat", size(1.375, 0.5625, true)),
    ("acacia_chest_boat", size(1.375, 0.5625, true)),
    ("allay", size(0.35, 0.6, true)),
    ("area_effect_cloud", size(6.0, 0.5, false)),
    ("armadillo", size(0.7, 0.65, true)),
    ("armor_stand", size(0.5, 1.975, true)),
    ("arrow", size(0.5, 0.5, false)),
    ("axolotl", size(0.75, 0.42, true)),
    ("bamboo_chest_raft", size(1.375, 0.5625, true)),
    ("bamboo_raft", size(1.375, 0.5625, true)),
    ("bat", size(0.5, 0.9, true)),
    ("bee", size(0.7, 0.6, true)),
    ("birch_boat", size(1.375, 0.5625, true)),
    ("birch_chest_boat", size(1.375, 0.5625, true)),
    ("blaze", size(0.6, 1.8, true)),
    ("block_display", size(0.0, 0.0, false)),
    ("bogged", size(0.6, 1.99, true)),
    ("breeze", size(0.6, 1.77, true)),
    ("breeze_wind_charge", size(0.3125, 0.3125, false)),
    ("camel", size(1.7, 2.375, true)),
    ("camel_husk", size(1.7, 2.375, true)),
    ("cat", size(0.6, 0.7, true)),
    ("cave_spider", size(0.7, 0.5, true)),
    ("cherry_boat", size(1.375, 0.5625, true)),
    ("cherry_chest_boat", size(1.375, 0.5625, true)),
    ("chest_minecart", size(0.98, 0.7, true)),
    ("chicken", size(0.4, 0.7, true)),
    ("cod", size(0.5, 0.3, true)),
    ("command_block_minecart", size(0.98, 0.7, true)),
    ("copper_golem", size(0.49, 0.98, true)),
    ("cow", size(0.9, 1.4, true)),
    ("creaking", size(0.9, 2.7, true)),
    ("creeper", size(0.6, 1.7, true)),
    ("dark_oak_boat", size(1.375, 0.5625, true)),
    ("dark_oak_chest_boat", size(1.375, 0.5625, true)),
    ("dolphin", size(0.9, 0.6, true)),
    ("donkey", size(1.3964844, 1.5, true)),
    ("dragon_fireball", size(1.0, 1.0, false)),
    ("drowned", size(0.6, 1.95, true)),
    ("egg", size(0.25, 0.25, false)),
    ("elder_guardian", size(1.9975, 1.9975, true)),
    ("end_crystal", size(2.0, 2.0, true)),
    ("ender_dragon", size(16.0, 8.0, true)),
    ("ender_pearl", size(0.25, 0.25, false)),
    ("enderman", size(0.6, 2.9, true)),
    ("endermite", size(0.4, 0.3, true)),
    ("evoker", size(0.6, 1.95, true)),
    ("evoker_fangs", size(0.5, 0.8, false)),
    ("experience_bottle", size(0.25, 0.25, false)),
    ("experience_orb", size(0.5, 0.5, false)),
    ("eye_of_ender", size(0.25, 0.25, false)),
    ("falling_block", size(0.98, 0.98, false)),
    ("fireball", size(1.0, 1.0, true)),
    ("firework_rocket", size(0.25, 0.25, false)),
    ("fishing_bobber", size(0.25, 0.25, false)),
    ("fox", size(0.6, 0.7, true)),
    ("frog", size(0.5, 0.5, true)),
    ("furnace_minecart", size(0.98, 0.7, true)),
    ("ghast", size(4.0, 4.0, true)),
    ("giant", size(3.6, 12.0, true)),
    ("glow_item_frame", size(0.5, 0.5, true)),
    ("glow_squid", size(0.8, 0.8, true)),
    ("goat", size(0.9, 1.3, true)),
    ("guardian", size(0.85, 0.85, true)),
    ("happy_ghast", size(4.0, 4.0, true)),
    ("hoglin", size(1.3964844, 1.4, true)),
    ("hopper_minecart", size(0.98, 0.7, true)),
    ("horse", size(1.3964844, 1.6, true)),
    ("husk", size(0.6, 1.95, true)),
    ("illusioner", size(0.6, 1.95, true)),
    ("interaction", size(0.0, 0.0, false)),
    ("iron_golem", size(1.4, 2.7, true)),
    ("item", size(0.25, 0.25, false)),
    ("item_display", size(0.0, 0.0, false)),
    ("item_frame", size(0.5, 0.5, true)),
    ("jungle_boat", size(1.375, 0.5625, true)),
    ("jungle_chest_boat", size(1.375, 0.5625, true)),
    ("leash_knot", size(0.375, 0.5, true)),
    ("lightning_bolt", size(0.0, 0.0, false)),
    ("lingering_potion", size(0.25, 0.25, false)),
    ("llama", size(0.9, 1.87, true)),
    ("llama_spit", size(0.25, 0.25, false)),
    ("magma_cube", size(0.52, 0.52, true)),
    ("mangrove_boat", size(1.375, 0.5625, true)),
    ("mangrove_chest_boat", size(1.375, 0.5625, true)),
    ("mannequin", size(0.6, 1.8, true)),
    ("marker", size(0.0, 0.0, false)),
    ("minecart", size(0.98, 0.7, true)),
    ("mooshroom", size(0.9, 1.4, true)),
    ("mule", size(1.3964844, 1.6, true)),
    ("nautilus", size(0.875, 0.95, true)),
    ("oak_boat", size(1.375, 0.5625, true)),
    ("oak_chest_boat", size(1.375, 0.5625, true)),
    ("ocelot", size(0.6, 0.7, true)),
    ("ominous_item_spawner", size(0.25, 0.25, false)),
    ("painting", size(0.5, 0.5, true)),
    ("pale_oak_boat", size(1.375, 0.5625, true)),
    ("pale_oak_chest_boat", size(1.375, 0.5625, true)),
    ("panda", size(1.3, 1.25, true)),
    ("parched", size(0.6, 1.99, true)),
    ("parrot", size(0.5, 0.9, true)),
    ("phantom", size(0.9, 0.5, true)),
    ("pig", size(0.9, 0.9, true)),
    ("piglin", size(0.6, 1.95, true)),
    ("piglin_brute", size(0.6, 1.95, true)),
    ("pillager", size(0.6, 1.95, true)),
    ("player", size(0.6, 1.8, true)),
    ("polar_bear", size(1.4, 1.4, true)),
    ("pufferfish", size(0.7, 0.7, true)),
    ("rabbit", size(0.4, 0.5, true)),
    ("ravager", size(1.95, 2.2, true)),
    ("salmon", size(0.7, 0.4, true)),
    ("sheep", size(0.9, 1.3, true)),
    ("shulker", size(1.0, 1.0, true)),
    ("shulker_bullet", size(0.3125, 0.3125, true)),
    ("silverfish", size(0.4, 0.3, true)),
    ("skeleton", size(0.6, 1.99, true)),
    ("skeleton_horse", size(1.3964844, 1.6, true)),
    ("slime", size(0.52, 0.52, true)),
    ("small_fireball", size(0.3125, 0.3125, false)),
    ("sniffer", size(1.9, 1.75, true)),
    ("snow_golem", size(0.7, 1.9, true)),
    ("snowball", size(0.25, 0.25, false)),
    ("spawner_minecart", size(0.98, 0.7, true)),
    ("spectral_arrow", size(0.5, 0.5, false)),
    ("spider", size(1.4, 0.9, true)),
    ("splash_potion", size(0.25, 0.25, false)),
    ("spruce_boat", size(1.375, 0.5625, true)),
    ("spruce_chest_boat", size(1.375, 0.5625, true)),
    ("squid", size(0.8, 0.8, true)),
    ("stray", size(0.6, 1.99, true)),
    ("strider", size(0.9, 1.7, true)),
    ("tadpole", size(0.4, 0.3, true)),
    ("text_display", size(0.0, 0.0, false)),
    ("tnt", size(0.98, 0.98, false)),
    ("tnt_minecart", size(0.98, 0.7, true)),
    ("trader_llama", size(0.9, 1.87, true)),
    ("trident", size(0.5, 0.5, false)),
    ("tropical_fish", size(0.5, 0.4, true)),
    ("turtle", size(1.2, 0.4, true)),
    ("vex", size(0.4, 0.8, true)),
    ("villager", size(0.6, 1.95, true)),
    ("vindicator", size(0.6, 1.95, true)),
    ("wandering_trader", size(0.6, 1.95, true)),
    ("warden", size(0.9, 2.9, true)),
    ("wind_charge", size(0.3125, 0.3125, false)),
    ("witch", size(0.6, 1.95, true)),
    ("wither", size(0.9, 3.5, true)),
    ("wither_skeleton", size(0.7, 2.4, true)),
    ("wither_skull", size(0.3125, 0.3125, false)),
    ("wolf", size(0.6, 0.85, true)),
    ("zoglin", size(1.3964844, 1.4, true)),
    ("zombie", size(0.6, 1.95, true)),
    ("zombie_horse", size(1.3964844, 1.6, true)),
    ("zombie_nautilus", size(0.875, 0.95, true)),
    ("zombie_villager", size(0.6, 1.95, true)),
    ("zombified_piglin", size(0.6, 1.95, true)),
];

/// The size of an entity type by its registry name, with or without the `minecraft:` prefix.
pub fn entity_size(name: &str) -> Option<EntitySize> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    SIZES
        .binary_search_by(|(key, _)| (*key).cmp(name))
        .ok()
        .map(|index| SIZES[index].1)
}

/// Width/height factor for a baby hitbox. The `babyprobe_*` center rays pin the
/// width factors, and the `babyheight_*_accept/reject` rays pin the same factors
/// vertically within 0.01 blocks: most babies use one half, armadillos 0.6,
/// camels 0.45, dolphins 0.65, turtles 0.3 and happy ghasts 0.2375. The frog,
/// parrot and zombie-nautilus probes keep adult dimensions for a baby target.
pub fn baby_hitbox_scale(name: &str) -> f32 {
    match name.strip_prefix("minecraft:").unwrap_or(name) {
        "armadillo" => 0.6,
        "camel" | "camel_husk" => 0.45,
        "dolphin" => 0.65,
        "happy_ghast" => 0.2375,
        "turtle" => 0.3,
        "frog" | "parrot" | "zombie_nautilus" => 1.0,
        _ => 0.5,
    }
}

/// The entity metadata index whose boolean marks a baby of this type, from the
/// 1.21.11 Java Edition protocol/Entity metadata page: Ageable Mob and Zombie/Zoglin
/// use index 16, while Piglin uses index 17. Types outside these families reuse those
/// indexes for unrelated state, so target hitboxes must not treat the boolean generically.
pub fn baby_metadata_index(name: &str) -> Option<u8> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if short == "piglin" {
        return Some(17);
    }
    matches!(
        short,
        "armadillo"
            | "axolotl"
            | "bee"
            | "camel"
            | "camel_husk"
            | "cat"
            | "chicken"
            | "cow"
            | "dolphin"
            | "donkey"
            | "drowned"
            | "fox"
            | "frog"
            | "glow_squid"
            | "goat"
            | "happy_ghast"
            | "hoglin"
            | "horse"
            | "husk"
            | "llama"
            | "mooshroom"
            | "mule"
            | "nautilus"
            | "ocelot"
            | "panda"
            | "parrot"
            | "pig"
            | "polar_bear"
            | "rabbit"
            | "sheep"
            | "skeleton_horse"
            | "sniffer"
            | "squid"
            | "strider"
            | "trader_llama"
            | "turtle"
            | "villager"
            | "wandering_trader"
            | "wolf"
            | "zoglin"
            | "zombie"
            | "zombie_horse"
            | "zombie_nautilus"
            | "zombie_villager"
            | "zombified_piglin"
    )
    .then_some(16)
}

/// Whether an entity of this type pushes the player when their boxes
/// overlap: mobs, players, boats and minecarts. Items, orbs, projectiles,
/// hanging entities and armour stands do not (armour stands checked in the
/// `1.21.11-push` recordings).
pub fn pushes_player(name: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    if matches!(
        short,
        "armor_stand"
            | "end_crystal"
            | "fireball"
            | "glow_item_frame"
            | "interaction"
            | "item_frame"
            | "leash_knot"
            | "painting"
            | "shulker_bullet"
    ) {
        return false;
    }
    entity_size(short).is_some_and(|size| size.pickable)
}

/// Whether an entity type is a living entity: players, mobs and armour stands, not vehicles,
/// hanging entities, projectiles or items.
pub fn is_living(name: &str) -> bool {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    short == "armor_stand"
        || (pushes_player(short)
            && !short.ends_with("boat")
            && !short.ends_with("raft")
            && !short.ends_with("minecart"))
}

/// Eye heights of the entity types whose eyes are not at 0.85 of their height, as the running
/// 1.21.11 client reports them (the oracle's `dump_eyes`). Sorted by name for a binary search.
const EYES: &[(&str, f32)] = &[
    ("acacia_boat", 0.5625),
    ("acacia_chest_boat", 0.5625),
    ("allay", 0.36),
    ("armadillo", 0.26),
    ("armor_stand", 1.7775),
    ("arrow", 0.13),
    ("axolotl", 0.2751),
    ("bamboo_chest_raft", 0.5625),
    ("bamboo_raft", 0.5625),
    ("bat", 0.45),
    ("bee", 0.3),
    ("birch_boat", 0.5625),
    ("birch_chest_boat", 0.5625),
    ("bogged", 1.74),
    ("breeze", 1.3452),
    ("breeze_wind_charge", 0.0),
    ("camel", 2.275),
    ("camel_husk", 2.275),
    ("cat", 0.35),
    ("cave_spider", 0.45),
    ("cherry_boat", 0.5625),
    ("cherry_chest_boat", 0.5625),
    ("chicken", 0.644),
    ("cod", 0.195),
    ("copper_golem", 0.8125),
    ("cow", 1.3),
    ("dark_oak_boat", 0.5625),
    ("dark_oak_chest_boat", 0.5625),
    ("dolphin", 0.3),
    ("donkey", 1.425),
    ("drowned", 1.74),
    ("elder_guardian", 0.99875),
    ("enderman", 2.55),
    ("endermite", 0.13),
    ("fox", 0.4),
    ("ghast", 2.6),
    ("giant", 10.44),
    ("glow_item_frame", 0.0),
    ("glow_squid", 0.4),
    ("guardian", 0.425),
    ("happy_ghast", 2.6),
    ("horse", 1.52),
    ("husk", 1.74),
    ("item_frame", 0.0),
    ("jungle_boat", 0.5625),
    ("jungle_chest_boat", 0.5625),
    ("leash_knot", 0.0625),
    ("llama", 1.7765),
    ("magma_cube", 0.325),
    ("mangrove_boat", 0.5625),
    ("mangrove_chest_boat", 0.5625),
    ("mannequin", 1.62),
    ("mooshroom", 1.3),
    ("mule", 1.52),
    ("nautilus", 0.2751),
    ("oak_boat", 0.5625),
    ("oak_chest_boat", 0.5625),
    ("pale_oak_boat", 0.5625),
    ("pale_oak_chest_boat", 0.5625),
    ("parched", 1.74),
    ("parrot", 0.54),
    ("phantom", 0.175),
    ("piglin", 1.79),
    ("piglin_brute", 1.79),
    ("player", 1.62),
    ("pufferfish", 0.455),
    ("salmon", 0.26),
    ("sheep", 1.235),
    ("shulker", 0.5),
    ("silverfish", 0.13),
    ("skeleton", 1.74),
    ("skeleton_horse", 1.52),
    ("slime", 0.325),
    ("sniffer", 1.05),
    ("snow_golem", 1.7),
    ("spectral_arrow", 0.13),
    ("spider", 0.65),
    ("spruce_boat", 0.5625),
    ("spruce_chest_boat", 0.5625),
    ("squid", 0.4),
    ("stray", 1.74),
    ("tadpole", 0.195),
    ("tnt", 0.15),
    ("trader_llama", 1.7765),
    ("trident", 0.13),
    ("tropical_fish", 0.26),
    ("vex", 0.51875),
    ("villager", 1.62),
    ("wandering_trader", 1.62),
    ("wind_charge", 0.0),
    ("witch", 1.62),
    ("wither_skeleton", 2.1),
    ("wolf", 0.68),
    ("zombie", 1.74),
    ("zombie_horse", 1.52),
    ("zombie_nautilus", 0.2751),
    ("zombie_villager", 1.74),
    ("zombified_piglin", 1.79),
];

/// How far up its hitbox an entity type's eyes are, as a part of its height.
pub fn eye_fraction(name: &str) -> f32 {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let eye = EYES.binary_search_by(|(key, _)| (*key).cmp(name)).ok();
    match (eye, entity_size(name)) {
        (Some(index), Some(size)) if size.height > 0.0 => EYES[index].1 / size.height,
        _ => 0.85,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eyes_follow_the_recorded_types() {
        assert!(EYES.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert_eq!(eye_fraction("minecraft:pig"), 0.85);
        assert!((eye_fraction("armor_stand") - 0.9).abs() < 1e-6);
        assert!((eye_fraction("oak_boat") - 1.0).abs() < 1e-6);
    }

    #[test]
    fn only_players_mobs_and_stands_are_living() {
        for name in ["minecraft:player", "pig", "armor_stand", "zombie"] {
            assert!(is_living(name), "{name}");
        }
        for name in [
            "oak_boat",
            "bamboo_raft",
            "chest_minecart",
            "item",
            "arrow",
            "painting",
        ] {
            assert!(!is_living(name), "{name}");
        }
    }

    #[test]
    fn mobs_players_and_vehicles_push_but_items_and_stands_do_not() {
        for name in [
            "minecraft:player",
            "zombie",
            "chicken",
            "oak_boat",
            "minecart",
        ] {
            assert!(pushes_player(name), "{name}");
        }
        for name in ["armor_stand", "item", "experience_orb", "arrow", "painting"] {
            assert!(!pushes_player(name), "{name}");
        }
    }

    #[test]
    fn table_is_sorted_for_the_binary_search() {
        assert!(SIZES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }

    #[test]
    fn baby_metadata_index_is_family_specific() {
        assert_eq!(baby_metadata_index("minecraft:zombie"), Some(16));
        assert_eq!(baby_metadata_index("chicken"), Some(16));
        assert_eq!(baby_metadata_index("piglin"), Some(17));
        assert_eq!(baby_metadata_index("ghast"), None);
        assert_eq!(baby_metadata_index("allay"), None);
    }

    #[test]
    fn players_mobs_and_objects() {
        assert_eq!(entity_size("minecraft:player"), Some(size(0.6, 1.8, true)));
        assert_eq!(entity_size("zombie"), Some(size(0.6, 1.95, true)));
        assert_eq!(
            entity_size("minecraft:item").map(|s| s.pickable),
            Some(false)
        );
        assert_eq!(entity_size("minecraft:not_an_entity"), None);
    }
}
