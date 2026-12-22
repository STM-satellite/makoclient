use mako_protocol::v774::metadata::EntityDataValue;
use mako_world_v774::Entity;

use crate::aabb::Aabb;
use crate::math::{cos, sin};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponKind {
    Unarmed,
    Sword,
    Axe,
    Mace,
    Spear,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttackCooldown {
    pub ticks_since_attack: u32,
    pub attack_speed: f64,
}

impl Default for AttackCooldown {
    fn default() -> Self {
        Self {
            ticks_since_attack: 100,
            attack_speed: 4.0,
        }
    }
}

impl AttackCooldown {
    pub fn tick(&mut self) {
        self.ticks_since_attack = self.ticks_since_attack.saturating_add(1);
    }

    pub fn reset(&mut self) {
        self.ticks_since_attack = 0;
    }

    pub fn period_ticks(&self) -> f32 {
        (1.0 / self.attack_speed.max(0.05) * 20.0) as f32
    }

    pub fn strength_scale(&self, partial_ticks: f32) -> f32 {
        ((self.ticks_since_attack as f32 + partial_ticks) / self.period_ticks()).clamp(0.0, 1.0)
    }

    pub fn damage_multiplier(scale: f32) -> f32 {
        0.2 + scale * scale * 0.8
    }

    pub fn is_full_charge(scale: f32) -> bool {
        scale > 0.9
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttackInput {
    pub weapon: WeaponKind,
    pub base_damage: f32,
    pub enchant_damage: f32,
    pub sweeping_damage_ratio: f32,
    pub density_level: u8,
    pub strength_scale: f32,
    pub on_ground: bool,
    pub sprinting: bool,
    pub velocity_y: f64,
    pub horizontal_speed: f64,
    pub fall_distance: f32,
    pub fall_flying: bool,
    pub in_water: bool,
    pub on_climbable: bool,
    pub blind: bool,
    pub riding: bool,
    pub closing_speed: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AttackOutcome {
    pub base_damage: f32,
    pub final_damage: f32,
    pub critical: bool,
    pub sprint_knockback: bool,
    pub sweep: bool,
    pub sweep_damage: f32,
    pub mace_smash: bool,
    pub spear_kinetic_bonus: f32,
    pub disables_shield: bool,
}

pub fn axe_disables_shield(weapon: WeaponKind) -> bool {
    weapon == WeaponKind::Axe
}

pub fn mace_smash_bonus(fall_distance: f32, density_level: u8, fall_flying: bool) -> f32 {
    if fall_flying || fall_distance <= 1.5 {
        return 0.0;
    }
    let tier1 = fall_distance.min(3.0);
    let tier2 = (fall_distance - 3.0).clamp(0.0, 5.0);
    let tier3 = (fall_distance - 8.0).max(0.0);
    let base = 4.0 * tier1 + 2.0 * tier2 + tier3;
    let density = 0.5 * f32::from(density_level) * fall_distance;
    base + density
}

pub fn spear_kinetic_bonus(weapon: WeaponKind, closing_speed: f64, scale: f32) -> f32 {
    if weapon != WeaponKind::Spear || !AttackCooldown::is_full_charge(scale) {
        return 0.0;
    }
    let excess = closing_speed - 0.15;
    if excess <= 0.0 {
        0.0
    } else {
        (excess * 6.0) as f32
    }
}

pub fn evaluate_attack(input: &AttackInput) -> AttackOutcome {
    let scale = input.strength_scale.clamp(0.0, 1.0);
    let full = AttackCooldown::is_full_charge(scale);

    let mace_bonus = if input.weapon == WeaponKind::Mace {
        mace_smash_bonus(input.fall_distance, input.density_level, input.fall_flying)
    } else {
        0.0
    };
    let mace_smash = mace_bonus > 0.0;
    let spear_bonus = spear_kinetic_bonus(input.weapon, input.closing_speed, scale);

    let sprint_knockback = input.sprinting && full;
    let critical = full
        && !sprint_knockback
        && input.velocity_y < 0.0
        && input.fall_distance > 0.0
        && !input.on_ground
        && !input.on_climbable
        && !input.in_water
        && !input.blind
        && !input.riding;

    let mut damage =
        (input.base_damage + mace_bonus + spear_bonus) * AttackCooldown::damage_multiplier(scale);
    if critical {
        damage *= 1.5;
    }
    damage += input.enchant_damage * scale;

    let sweep = input.weapon == WeaponKind::Sword
        && full
        && input.on_ground
        && !critical
        && !sprint_knockback
        && input.horizontal_speed < 0.1;
    let sweep_damage = if sweep {
        1.0 + input.sweeping_damage_ratio * input.base_damage
    } else {
        0.0
    };

    AttackOutcome {
        base_damage: input.base_damage,
        final_damage: damage,
        critical,
        sprint_knockback,
        sweep,
        sweep_damage,
        mace_smash,
        spear_kinetic_bonus: spear_bonus,
        disables_shield: axe_disables_shield(input.weapon),
    }
}

pub fn shield_blocks(
    defender_pos: [f64; 3],
    defender_yaw_deg: f32,
    attacker_pos: [f64; 3],
) -> bool {
    let rad = defender_yaw_deg * (std::f32::consts::PI / 180.0);
    let look_x = -f64::from(sin(rad));
    let look_z = f64::from(cos(rad));
    let dx = attacker_pos[0] - defender_pos[0];
    let dz = attacker_pos[2] - defender_pos[2];
    dx * look_x + dz * look_z > 0.0
}

pub fn entity_reach_distance(eye_pos: [f64; 3], target: &Aabb) -> f64 {
    target
        .distance_to_point_sq(eye_pos[0], eye_pos[1], eye_pos[2])
        .sqrt()
}

pub fn can_reach_entity(eye_pos: [f64; 3], target: &Aabb, range: f64) -> bool {
    target.distance_to_point_sq(eye_pos[0], eye_pos[1], eye_pos[2]) <= range * range
}

/// Whether a hit knocks the target back: the attack knockback attribute, or a sprinting hit at
/// more than 90 % charge. Such a hit also slows the attacker (see `Player::slow_after_hit`).
pub fn attack_knocks_back(attack_knockback: f64, sprinting: bool, strength: f32) -> bool {
    attack_knockback > 0.0 || (sprinting && AttackCooldown::is_full_charge(strength))
}

/// An entity the crosshair can target: its id and its box in the world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickTarget {
    pub id: i32,
    pub bounds: Aabb,
}

/// Whether the entity is a baby (or a small armor stand) by its metadata; its hitbox is
/// then [`mako_world_v774::sizes::baby_hitbox_scale`] of the adult one.
pub fn baby_metadata(name: &str, entity: &Entity) -> bool {
    if name.strip_prefix("minecraft:").unwrap_or(name) == "armor_stand" {
        // 1.21.11 protocol entity metadata: armor stand index 15 bit 0x01 is Is Small.
        matches!(
            entity.metadata.get(&15),
            Some(EntityDataValue::Byte(flags)) if flags & 0x01 != 0
        )
    } else {
        mako_world_v774::sizes::baby_metadata_index(name).is_some_and(|index| {
            matches!(
                entity.metadata.get(&index),
                Some(EntityDataValue::Boolean(true))
            )
        })
    }
}

impl PickTarget {
    /// The crosshair target for one client entity, resolving its metadata and scale attribute
    /// through the same network state the client received.
    pub fn from_entity(name: &str, entity: &Entity, scale_attribute: Option<i32>) -> Option<Self> {
        if !mako_world_v774::sizes::entity_size(name).is_some_and(|size| size.pickable) {
            return None;
        }
        let baby = baby_metadata(name, entity);
        let scale = scale_attribute
            .and_then(|id| entity.attributes.get(&id))
            .map(|attribute| attribute.value() as f32)
            .unwrap_or(1.0);
        let hanging_direction = match entity.metadata.get(&8) {
            Some(EntityDataValue::Direction(direction)) => Some(*direction),
            _ => None,
        };
        let bounds = if crate::pose::is_posed_player(name) {
            // A player's box follows the pose (entity data index 6) and the scale attribute.
            let size = crate::pose::remote_dimensions(entity, scale.clamp(0.0625, 16.0));
            let [x, y, z] = entity.position;
            Aabb::from_feet(x, y, z, size.width, size.height)
        } else {
            target_bounds(name, entity.position, baby, scale, hanging_direction)?
        };
        Some(Self {
            id: entity.id,
            bounds,
        })
    }
}

/// The entity under the crosshair and its squared distance from the eye.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EntityHit {
    pub id: i32,
    pub distance_sq: f64,
    pub bounds: Aabb,
}

/// The nearest entity on the look ray within `range` of the eye. An eye inside a box
/// hits that entity at distance 0. `block_distance` is the distance to the block under the
/// crosshair, if any: an entity behind that block is not picked.
pub fn pick_entity(
    eye: [f64; 3],
    look: [f64; 3],
    range: f64,
    block_distance: Option<f64>,
    targets: impl IntoIterator<Item = PickTarget>,
) -> Option<EntityHit> {
    let reach = block_distance.map_or(range, |block| block.min(range));
    let end = [
        eye[0] + look[0] * reach,
        eye[1] + look[1] * reach,
        eye[2] + look[2] * reach,
    ];
    let mut best: Option<EntityHit> = None;
    for target in targets {
        let distance_sq = if target.bounds.contains_point(eye[0], eye[1], eye[2]) {
            0.0
        } else {
            let Some(t) = target.bounds.clip(eye, end) else {
                continue;
            };
            let along = t * reach;
            along * along
        };
        if best.is_none_or(|hit| distance_sq < hit.distance_sq) {
            best = Some(EntityHit {
                id: target.id,
                distance_sq,
                bounds: target.bounds,
            });
        }
    }
    best.filter(|hit| hit.distance_sq <= range * range)
}

/// Where the look ray from `eye` meets `bounds`, with the ray as long as vanilla's pick:
/// the block under the crosshair's distance, else the larger of the block and entity ranges.
/// An eye inside the box hits at the eye.
pub fn entity_hit_point(eye: [f64; 3], look: [f64; 3], length: f64, bounds: &Aabb) -> [f64; 3] {
    if bounds.contains_point(eye[0], eye[1], eye[2]) {
        return eye;
    }
    let end = [
        eye[0] + look[0] * length,
        eye[1] + look[1] * length,
        eye[2] + look[2] * length,
    ];
    let t = bounds.clip(eye, end).unwrap_or(0.0);
    [
        eye[0] + t * (end[0] - eye[0]),
        eye[1] + t * (end[1] - eye[1]),
        eye[2] + t * (end[2] - eye[2]),
    ]
}

/// The bounding box the crosshair uses for a target. Most entities use their feet position
/// and the base size table; item frames use the center position sent for hanging entities and
/// a thin box in their facing direction. `baby` applies the type-specific factor pinned by
/// the `babyprobe_*` traces, and `scale` multiplies both dimensions (`scale` is the entity
/// attribute documented on minecraft.wiki).
pub fn target_bounds(
    name: &str,
    position: [f64; 3],
    baby: bool,
    scale: f32,
    hanging_direction: Option<i32>,
) -> Option<Aabb> {
    let short = name.strip_prefix("minecraft:").unwrap_or(name);
    let [x, y, z] = position;
    if matches!(short, "item_frame" | "glow_item_frame") {
        // The 1.21.11 protocol wiki gives item frames 0.75 x 0.75 with 0.0625 depth;
        // frame traces show the entity position at the center of that box.
        const PLANE: f64 = 0.75;
        const DEPTH: f64 = 0.0625;
        let (sx, sy, sz) = match hanging_direction.unwrap_or(3) {
            0 | 1 => (PLANE, DEPTH, PLANE),
            4 | 5 => (DEPTH, PLANE, PLANE),
            _ => (PLANE, PLANE, DEPTH),
        };
        return Some(Aabb::new(
            x - sx / 2.0,
            y - sy / 2.0,
            z - sz / 2.0,
            x + sx / 2.0,
            y + sy / 2.0,
            z + sz / 2.0,
        ));
    }
    let size = mako_world_v774::sizes::entity_size(name)?;
    // minecraft.wiki's Attribute page gives scale the range 0.0625..16. Scale 1.7 pins
    // float multiplication: the hit face is at 0.51000005 for a 0.6-wide zombie, not the
    // 0.51000002 that double arithmetic would give.
    let scale = scale.clamp(0.0625, 16.0);
    let baby_factor = mako_world_v774::sizes::baby_hitbox_scale(short);
    let factor = scale * if baby { baby_factor } else { 1.0 };
    let scaled = |base: f32| base * factor;
    Some(Aabb::from_feet(
        x,
        y,
        z,
        scaled(size.width),
        scaled(size.height),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hit_point_is_on_the_box_face() {
        let bounds = Aabb::from_feet(0.5, 4.0, 2.5, 0.6, 1.95);
        let eye = [0.5, 4.0 + f64::from(1.62f32), 0.5];
        let point = entity_hit_point(eye, NORTH_TO_SOUTH, 4.5, &bounds);
        assert_eq!((point[2] - 2.5) as f32, -0.3);
        assert_eq!((point[1] - 4.0) as f32, 1.62);
        let inside = [0.5, 5.0, 2.5];
        assert_eq!(
            entity_hit_point(inside, NORTH_TO_SOUTH, 4.5, &bounds),
            inside
        );
    }

    #[test]
    fn baby_and_scale_change_target_boxes() {
        let baby = target_bounds("minecraft:zombie", [0.5, 4.0, 2.2], true, 1.0, None).unwrap();
        assert_eq!(baby.max_x - baby.min_x, f64::from(0.6f32 * 0.5));
        assert_eq!(baby.max_y - baby.min_y, f64::from(1.95f32 * 0.5));

        let scaled = target_bounds("minecraft:zombie", [0.5, 4.0, 2.2], false, 1.7, None).unwrap();
        assert_eq!((scaled.min_z - 2.2) as f32, -0.51000005);

        let baby_scaled =
            target_bounds("minecraft:zombie", [0.5, 4.0, 2.2], true, 2.0, None).unwrap();
        assert_eq!((baby_scaled.min_z - 2.2) as f32, -0.3);

        let high = target_bounds("minecraft:zombie", [0.5, 4.0, 2.2], false, 20.0, None).unwrap();
        assert_eq!(high.max_x - high.min_x, f64::from(0.6f32 * 16.0));
        let low = target_bounds("minecraft:zombie", [0.5, 4.0, 2.2], false, 0.01, None).unwrap();
        assert_eq!(low.max_x - low.min_x, f64::from(0.6f32 * 0.0625));
    }

    #[test]
    fn item_frame_boxes_are_centered_and_directional() {
        let north = target_bounds(
            "minecraft:item_frame",
            [0.5, 5.5, 2.03125],
            false,
            1.0,
            Some(2),
        )
        .unwrap();
        assert_eq!(north.min_x, 0.125);
        assert_eq!(north.max_x, 0.875);
        assert_eq!(north.min_y, 5.125);
        assert_eq!(north.max_y, 5.875);
        assert_eq!(north.min_z, 2.0);
        assert_eq!(north.max_z, 2.0625);

        let east = target_bounds(
            "minecraft:item_frame",
            [2.03125, 5.5, 0.5],
            false,
            1.0,
            Some(5),
        )
        .unwrap();
        assert_eq!(east.min_x, 2.0);
        assert_eq!(east.max_x, 2.0625);
        assert_eq!(east.min_z, 0.125);
        assert_eq!(east.max_z, 0.875);
    }

    fn target(id: i32, z: f64) -> PickTarget {
        PickTarget {
            id,
            bounds: Aabb::from_feet(0.5, 4.0, z, 0.6, 1.8),
        }
    }

    const EYE: [f64; 3] = [0.5, 5.62, 0.5];
    const NORTH_TO_SOUTH: [f64; 3] = [0.0, 0.0, 1.0];

    #[test]
    fn picks_the_nearest_entity_in_reach() {
        let hit = pick_entity(
            EYE,
            NORTH_TO_SOUTH,
            3.0,
            None,
            [target(7, 3.0), target(8, 2.0)],
        );
        assert_eq!(hit.map(|h| h.id), Some(8));
        let distance = hit.unwrap().distance_sq.sqrt();
        // Entity widths are floats, so the box edge is 0.3f widened to a double.
        assert!((distance - 1.2).abs() < 1.0e-6, "{distance}");
    }

    #[test]
    fn an_entity_past_the_reach_or_behind_a_block_is_not_picked() {
        assert_eq!(
            pick_entity(EYE, NORTH_TO_SOUTH, 3.0, None, [target(1, 3.95)]),
            None
        );
        assert!(pick_entity(EYE, NORTH_TO_SOUTH, 3.0, None, [target(1, 3.75)]).is_some());
        assert_eq!(
            pick_entity(EYE, NORTH_TO_SOUTH, 3.0, Some(1.0), [target(1, 2.0)]),
            None
        );
    }

    #[test]
    fn an_eye_inside_the_box_hits_at_distance_zero() {
        let hit = pick_entity(EYE, NORTH_TO_SOUTH, 3.0, None, [target(3, 0.5)]).unwrap();
        assert_eq!((hit.id, hit.distance_sq), (3, 0.0));
    }

    fn base_input(weapon: WeaponKind) -> AttackInput {
        AttackInput {
            weapon,
            base_damage: 7.0,
            enchant_damage: 0.0,
            sweeping_damage_ratio: 0.5,
            density_level: 0,
            strength_scale: 1.0,
            on_ground: true,
            sprinting: false,
            velocity_y: 0.0,
            horizontal_speed: 0.0,
            fall_distance: 0.0,
            fall_flying: false,
            in_water: false,
            on_climbable: false,
            blind: false,
            riding: false,
            closing_speed: 0.0,
        }
    }

    #[test]
    fn attack_cooldown_curve_and_charge() {
        let mut cd = AttackCooldown {
            ticks_since_attack: 0,
            attack_speed: 4.0,
        };
        assert!((cd.period_ticks() - 5.0).abs() < 1e-6);
        assert_eq!(cd.strength_scale(0.0), 0.0);
        assert!(!AttackCooldown::is_full_charge(0.5));
        assert_eq!(AttackCooldown::damage_multiplier(0.0), 0.2);

        for _ in 0..5 {
            cd.tick();
        }
        let scale = cd.strength_scale(0.0);
        assert_eq!(scale, 1.0);
        assert!(AttackCooldown::is_full_charge(scale));
        assert_eq!(AttackCooldown::damage_multiplier(scale), 1.0);
    }

    #[test]
    fn crit_sprint_sweep_mace_and_spear_rules() {
        let mut crit = base_input(WeaponKind::Sword);
        crit.on_ground = false;
        crit.velocity_y = -0.2;
        crit.fall_distance = 1.0;
        let out_crit = evaluate_attack(&crit);
        assert!(out_crit.critical);
        assert!(!out_crit.sweep);
        assert!((out_crit.final_damage - 10.5).abs() < 1e-5);

        let mut sprint = crit;
        sprint.sprinting = true;
        let out_sprint = evaluate_attack(&sprint);
        assert!(out_sprint.sprint_knockback);
        assert!(!out_sprint.critical);

        let sweep = evaluate_attack(&base_input(WeaponKind::Sword));
        assert!(sweep.sweep);
        assert!((sweep.sweep_damage - 4.5).abs() < 1e-5);

        assert_eq!(mace_smash_bonus(1.0, 2, false), 0.0);
        assert!((mace_smash_bonus(2.0, 0, false) - 8.0).abs() < 1e-5);
        assert!((mace_smash_bonus(5.0, 0, false) - 16.0).abs() < 1e-5);
        assert!((mace_smash_bonus(12.0, 2, false) - 38.0).abs() < 1e-5);

        let mut spear = base_input(WeaponKind::Spear);
        spear.closing_speed = 0.65;
        let out_spear = evaluate_attack(&spear);
        assert!((out_spear.spear_kinetic_bonus - 3.0).abs() < 1e-5);
        assert!((out_spear.final_damage - 10.0).abs() < 1e-5);
    }

    #[test]
    fn shield_cone_axe_disable_and_reach_boundaries() {
        assert!(shield_blocks([0.0, 0.0, 0.0], 0.0, [0.0, 0.0, 2.0]));
        assert!(!shield_blocks([0.0, 0.0, 0.0], 0.0, [0.0, 0.0, -2.0]));
        assert!(axe_disables_shield(WeaponKind::Axe));
        assert!(!axe_disables_shield(WeaponKind::Sword));

        let target = Aabb::from_feet(0.0, 0.0, 3.3, 0.6, 1.8);
        let eye = [0.0, 1.62, 0.0];
        let half = f64::from(0.6f32) / 2.0;
        assert!((entity_reach_distance(eye, &target) - (3.3 - half)).abs() < 1e-9);
        assert!(can_reach_entity(eye, &target, 3.0));
        assert!(!can_reach_entity(eye, &target, 2.99));
    }
}
