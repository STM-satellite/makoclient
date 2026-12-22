use mako_world_v774::BlockRegistry;

use super::save::SavedVitalsV774;

pub const MAX_HEALTH: f32 = 20.0;
pub const MAX_FOOD: i32 = 20;
pub const DEFAULT_SATURATION: f32 = 5.0;

const REGEN_TICKS: i64 = 80;
const BOOST_TICKS: i64 = 10;
const STARVATION_FLOOR_EASY: f32 = 10.0;
const STARVATION_FLOOR_NORMAL: f32 = 1.0;
const EXHAUSTION_CAP: f32 = 4.0;
const REGEN_EXHAUSTION: f32 = 6.0;
const SPRINT_EXHAUSTION_PER_METER: f32 = 0.1;
const BREAK_EXHAUSTION: f32 = 0.005;
const SAFE_FALL_DISTANCE: f32 = 3.0;
/// A hurt player takes no new damage for this long, except the part of a bigger hit that is
/// over the last one (the recordings: fire and lava hurt every ten ticks).
const HURT_COOLDOWN: i32 = 10;
pub const MAX_AIR: i32 = 300;
const DROWN_AIR: i32 = -20;
const AIR_REFILL: i32 = 4;
/// Ticks of contact with a fire block before the player is set on fire, and how long the fire
/// then lasts (`1.21.11-survival-loop` and `-survival-fire`).
const FIRE_CONTACT_TICKS: i32 = 20;
const FIRE_TICKS: i32 = 160;
const MAX_FIRE: i32 = 6000;
const LAVA_FIRE_TICKS: i32 = 300;
const BURN_INTERVAL: i32 = 20;
const SPRINT_MIN_PER_PACKET: f64 = 0.24;

const FALL_RESET_BLOCKS: &[&str] = &[
    "minecraft:water",
    "minecraft:cobweb",
    "minecraft:powder_snow",
    "minecraft:ladder",
    "minecraft:vine",
    "minecraft:twisting_vines",
    "minecraft:weeping_vines",
    "minecraft:scaffolding",
];

/// The motion the server sends right after it hurts a player: its own delta movement for a
/// player standing on the ground (no walking, one tick of gravity), recorded from the real
/// server in `1.21.11-fall`. It stops the client's walk dead and is the same for any damage.
pub const HURT_MOTION: [f64; 3] = [0.0, -0.0784, 0.0];

/// The same for a player standing in lava (recorded).
pub const LAVA_HURT_MOTION: [f64; 3] = [0.0, -0.02, 0.0];

/// How much of a fall a landing block lets through: slime none (the player bounces), hay
/// bales and honey a fifth, beds a half. Measured with the real 1.21.11 client for slime, hay
/// and honey (`1.21.11-fall`); beds are from the Minecraft Wiki's Damage page.
pub fn fall_damage_scale(name: &str) -> f32 {
    match name {
        "minecraft:slime_block" => 0.0,
        "minecraft:hay_block" | "minecraft:honey_block" => 0.2,
        _ if name.ends_with("_bed") => 0.5,
        _ => 1.0,
    }
}

/// Whether the block with this name (no properties) ends a fall when the feet are in it.
pub fn resets_fall(name: &str) -> bool {
    FALL_RESET_BLOCKS.contains(&name)
}

pub fn fall_reset_states(registry: &BlockRegistry) -> Vec<u32> {
    let mut out = Vec::new();
    for id in 0..registry.state_count() as u32 {
        if let Some(name) = registry.block_name(id)
            && resets_fall(name)
        {
            out.push(id);
        }
    }
    out.sort_unstable();
    out
}

/// What hurts a player, apart from mobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hazard {
    Fall,
    Drown,
    Lava,
    InFire,
    OnFire,
    Starve,
    Cactus,
    InWall,
    Void,
}

impl Hazard {
    /// The damage type's network id (the built-in `damage_type` registry).
    pub fn damage_type(self) -> i32 {
        match self {
            Self::Cactus => 2,
            Self::Drown => 6,
            Self::Fall => 10,
            Self::InFire => 21,
            Self::InWall => 22,
            Self::Lava => 24,
            Self::OnFire => 31,
            Self::Void => 32,
            Self::Starve => 40,
        }
    }

    fn exhaustion(self) -> f32 {
        match self {
            Self::Lava | Self::InFire | Self::Cactus => 0.1,
            _ => 0.0,
        }
    }

    /// Whether armour takes its share.
    pub fn armoured(self) -> bool {
        matches!(self, Self::Lava | Self::InFire | Self::Cactus)
    }
}

/// What a player's body is in, as the server finds it each tick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Surroundings {
    pub eyes_in_water: bool,
    pub in_water: bool,
    pub rained_on: bool,
    pub in_lava: bool,
    pub in_fire: bool,
    pub on_cactus: bool,
    pub in_wall: bool,
    pub below_world: bool,
}

/// What a tick in the surroundings did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnvironmentTick {
    pub damage: Option<(Hazard, VitalsChange)>,
    pub air_changed: bool,
    /// The player started or stopped burning.
    pub burning_changed: bool,
    /// Water or rain put a burning player out.
    pub extinguished: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VitalsChange {
    pub vitals_changed: bool,
    pub damaged: bool,
    pub died: bool,
}

impl VitalsChange {
    pub const NONE: Self = Self {
        vitals_changed: false,
        damaged: false,
        died: false,
    };
}

impl std::ops::BitOrAssign for VitalsChange {
    fn bitor_assign(&mut self, other: Self) {
        self.vitals_changed |= other.vitals_changed;
        self.damaged |= other.damaged;
        self.died |= other.died;
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vitals {
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
    pub exhaustion: f32,
    pub food_timer: i64,
    /// A double, like the real server's: summed in single precision a ten block fall comes
    /// out just under 10 and costs a hp too little.
    pub fall_distance: f64,
    pub dead: bool,
    /// Ticks of the hurt cooldown left, and the damage that started it.
    pub invulnerable: i32,
    pub last_damage: f32,
    pub air: i32,
    /// Ticks left burning, or minus the contact ticks still to go before catching fire.
    pub fire: i32,
    fire_step: bool,
}

impl Vitals {
    pub fn new() -> Self {
        Self {
            health: MAX_HEALTH,
            food: MAX_FOOD,
            saturation: DEFAULT_SATURATION,
            exhaustion: 0.0,
            food_timer: 0,
            fall_distance: 0.0,
            dead: false,
            invulnerable: 0,
            last_damage: 0.0,
            air: MAX_AIR,
            fire: -FIRE_CONTACT_TICKS,
            fire_step: false,
        }
    }

    pub fn from_saved(saved: &SavedVitalsV774, dead: bool) -> Self {
        Self {
            health: saved.health,
            food: saved.food as i32,
            saturation: saved.saturation,
            exhaustion: saved.exhaustion,
            food_timer: saved.food_timer,
            fall_distance: f64::from(saved.fall_distance),
            dead,
            invulnerable: 0,
            last_damage: 0.0,
            air: saved.air,
            fire: saved.fire,
            fire_step: false,
        }
    }

    pub fn to_saved(&self) -> SavedVitalsV774 {
        SavedVitalsV774 {
            health: self.health,
            food: i64::from(self.food),
            saturation: self.saturation,
            exhaustion: self.exhaustion,
            food_timer: self.food_timer,
            fall_distance: self.fall_distance as f32,
            air: self.air,
            fire: self.fire,
        }
    }

    pub fn respawn(&mut self) {
        *self = Self::new();
    }

    pub fn reset_fall(&mut self) {
        self.fall_distance = 0.0;
    }

    pub fn broke_block(&mut self) {
        self.add_exhaustion(BREAK_EXHAUSTION);
    }

    fn add_exhaustion(&mut self, amount: f32) {
        self.exhaustion += amount;
    }

    pub fn damage(&mut self, amount: f32) -> VitalsChange {
        if self.dead || amount <= 0.0 {
            return VitalsChange::NONE;
        }
        let dealt = if self.invulnerable > 0 {
            if amount <= self.last_damage {
                return VitalsChange::NONE;
            }
            amount - self.last_damage
        } else {
            self.invulnerable = HURT_COOLDOWN;
            amount
        };
        self.last_damage = amount;
        self.health = (self.health - dealt).max(0.0);
        self.dead = self.health == 0.0;
        VitalsChange {
            vitals_changed: true,
            damaged: true,
            died: self.dead,
        }
    }

    /// Hurts with a hazard's exhaustion; `amount` is what is left after armour.
    pub fn hazard(&mut self, hazard: Hazard, amount: f32) -> VitalsChange {
        let change = self.damage(amount);
        if change.damaged {
            self.add_exhaustion(hazard.exhaustion());
        }
        change
    }

    /// Hunger, health regeneration and starvation (the Minecraft Wiki's Hunger page; the order
    /// and the cost of the fast heal fit `1.21.11-survival-loop`). `difficulty` is 0 to 3.
    pub fn tick(&mut self, difficulty: u8) -> VitalsChange {
        let mut change = VitalsChange::NONE;
        if self.dead {
            return change;
        }
        self.invulnerable = (self.invulnerable - 1).max(0);
        if self.exhaustion > EXHAUSTION_CAP {
            self.exhaustion -= EXHAUSTION_CAP;
            if self.saturation > 0.0 {
                self.saturation = (self.saturation - 1.0).max(0.0);
            } else if self.food > 0 && difficulty > 0 {
                self.food -= 1;
            }
            change.vitals_changed = true;
        }
        let hurt = self.health < MAX_HEALTH;
        if hurt && self.food >= MAX_FOOD && self.saturation > 0.0 {
            self.food_timer += 1;
            if self.food_timer >= BOOST_TICKS {
                self.food_timer = 0;
                let cost = self.saturation.min(REGEN_EXHAUSTION);
                self.health = (self.health + cost / REGEN_EXHAUSTION).min(MAX_HEALTH);
                self.add_exhaustion(cost);
                change.vitals_changed = true;
            }
        } else if hurt && self.food >= 18 {
            self.food_timer += 1;
            if self.food_timer >= REGEN_TICKS {
                self.food_timer = 0;
                self.health = (self.health + 1.0).min(MAX_HEALTH);
                self.add_exhaustion(REGEN_EXHAUSTION);
                change.vitals_changed = true;
            }
        } else if self.food == 0 {
            self.food_timer += 1;
            if self.food_timer >= REGEN_TICKS {
                self.food_timer = 0;
                let floor = match difficulty {
                    0 | 1 => STARVATION_FLOOR_EASY,
                    2 => STARVATION_FLOOR_NORMAL,
                    _ => 0.0,
                };
                if self.health > floor {
                    change |= self.hazard(Hazard::Starve, 1.0);
                }
            }
        } else {
            self.food_timer = 0;
        }
        change
    }

    /// Air, fire and the blocks the body is in. `armour` turns a hazard's damage into what
    /// gets through.
    pub fn environment(
        &mut self,
        around: Surroundings,
        armour: impl Fn(Hazard, f32) -> f32,
    ) -> EnvironmentTick {
        let mut out = EnvironmentTick {
            damage: None,
            air_changed: false,
            burning_changed: false,
            extinguished: false,
        };
        if self.dead {
            return out;
        }
        let burning = self.fire > 0;
        let air = self.air;
        let mut hit = |vitals: &mut Self, hazard: Hazard, amount: f32| {
            let change = vitals.hazard(hazard, armour(hazard, amount));
            if change.damaged && out.damage.is_none() {
                out.damage = Some((hazard, change));
            }
        };
        if around.in_wall {
            hit(self, Hazard::InWall, 1.0);
        }
        if around.eyes_in_water {
            self.air -= 1;
            if self.air <= DROWN_AIR {
                self.air = 0;
                hit(self, Hazard::Drown, 2.0);
            }
        } else if self.air < MAX_AIR {
            self.air = (self.air + AIR_REFILL).min(MAX_AIR);
        }
        if self.fire > 0 {
            if self.fire % BURN_INTERVAL == 0 && !around.in_lava {
                hit(self, Hazard::OnFire, 1.0);
            }
            self.fire -= 1;
            if self.fire == 0 {
                self.fire = -FIRE_CONTACT_TICKS;
            }
        }
        if around.in_lava {
            self.fire = self.fire.max(LAVA_FIRE_TICKS);
            hit(self, Hazard::Lava, 4.0);
        }
        if around.below_world {
            hit(self, Hazard::Void, 4.0);
        }
        if around.in_fire {
            self.touch_fire();
            hit(self, Hazard::InFire, 1.0);
        } else if self.fire < 0 {
            self.fire = -FIRE_CONTACT_TICKS;
        }
        if around.on_cactus {
            hit(self, Hazard::Cactus, 1.0);
        }
        if (around.in_water || around.rained_on) && !around.in_lava && !around.in_fire {
            out.extinguished = self.fire > 0;
            self.fire = self.fire.min(-FIRE_CONTACT_TICKS);
        }
        out.air_changed = self.air != air;
        out.burning_changed = (self.fire > 0) != burning;
        out
    }

    fn touch_fire(&mut self) {
        if self.fire < 0 {
            self.fire += 1;
            if self.fire == 0 {
                self.fire = FIRE_TICKS;
            }
        } else {
            // Burning on in a fire adds to the time left; the real server's amount is random,
            // one or two ticks, here they take turns.
            self.fire_step = !self.fire_step;
            self.fire = (self.fire + 1 + i32::from(self.fire_step)).clamp(FIRE_TICKS, MAX_FIRE);
        }
    }

    pub fn on_move(
        &mut self,
        from: [f64; 3],
        to: [f64; 3],
        on_ground: bool,
        resets_fall: bool,
    ) -> VitalsChange {
        self.on_move_scaled(from, to, on_ground, resets_fall, 1.0)
    }

    /// `on_move` with the landing block's fall damage scale (see [`fall_damage_scale`]).
    ///
    /// The real client's trace shows the server counts every downward step, the one that
    /// lands included: a drop of exactly 4 blocks costs 1 hp, and a drop of 9.5 blocks onto a
    /// slab costs 6 (`floor(distance - 3)`).
    pub fn on_move_scaled(
        &mut self,
        from: [f64; 3],
        to: [f64; 3],
        on_ground: bool,
        resets_fall: bool,
        scale: f32,
    ) -> VitalsChange {
        let mut change = VitalsChange::NONE;
        if self.dead {
            return change;
        }
        if resets_fall {
            self.fall_distance = 0.0;
        } else {
            let dy = to[1] - from[1];
            if dy < 0.0 {
                self.fall_distance += -dy;
            }
        }
        if on_ground && self.fall_distance > 0.0 {
            let damage = ((self.fall_distance - f64::from(SAFE_FALL_DISTANCE)) * f64::from(scale))
                .floor()
                .max(0.0) as f32;
            self.fall_distance = 0.0;
            if damage > 0.0 {
                change |= self.damage(damage);
            }
        }
        if on_ground {
            let dx = to[0] - from[0];
            let dz = to[2] - from[2];
            let horizontal = (dx * dx + dz * dz).sqrt();
            if horizontal >= SPRINT_MIN_PER_PACKET {
                self.add_exhaustion((horizontal as f32) * SPRINT_EXHAUSTION_PER_METER);
            }
        }
        change
    }
}

impl Default for Vitals {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hurt(health: f32, food: i32, saturation: f32) -> Vitals {
        Vitals {
            health,
            food,
            saturation,
            ..Vitals::new()
        }
    }

    #[test]
    fn a_new_player_is_full() {
        let mut v = Vitals::new();
        assert_eq!(v.health, 20.0);
        assert_eq!(v.food, 20);
        assert_eq!(v.saturation, 5.0);
        assert!(!v.dead);
        assert_eq!(v.tick(2), VitalsChange::NONE);
    }

    #[test]
    fn full_hunger_boosts_health_every_half_second() {
        let mut v = hurt(10.0, 20, 5.0);
        for _ in 0..9 {
            assert_eq!(v.tick(2), VitalsChange::NONE);
        }
        let change = v.tick(2);
        assert!(change.vitals_changed);
        assert!(!change.damaged);
        assert!((v.health - (10.0 + 5.0 / 6.0)).abs() < 1.0e-6);
        assert_eq!(v.food_timer, 0);
        let mut v = hurt(19.5, 20, 5.0);
        for _ in 0..10 {
            v.tick(2);
        }
        assert!((v.health - 20.0).abs() < 1.0e-6, "healing caps at 20");
    }

    #[test]
    fn hunger_at_eighteen_regenerates_every_four_seconds() {
        let mut v = hurt(10.0, 18, 0.0);
        for _ in 0..79 {
            assert!(!v.tick(2).vitals_changed);
        }
        assert!(v.tick(2).vitals_changed);
        assert_eq!(v.health, 11.0);
        assert!((v.exhaustion - 6.0).abs() < 1.0e-6);
        for _ in 0..80 {
            v.tick(2);
        }
        assert_eq!(v.food, 17, "regeneration costs six exhaustion");
        assert_eq!(v.health, 11.0);
    }

    #[test]
    fn seventeen_hunger_does_not_regenerate() {
        let mut v = hurt(10.0, 17, 5.0);
        for _ in 0..400 {
            assert_eq!(v.tick(2), VitalsChange::NONE);
        }
        assert_eq!(v.health, 10.0);
    }

    #[test]
    fn regeneration_exhaustion_drains_saturation_then_food() {
        let mut v = hurt(10.0, 18, 0.5);
        v.tick(2);
        for _ in 0..79 {
            v.tick(2);
        }
        assert_eq!(v.health, 11.0);
        let change = v.tick(2);
        assert!(change.vitals_changed);
        assert_eq!(v.saturation, 0.0);
        assert_eq!(v.food, 18);
        let mut v = hurt(10.0, 18, 0.0);
        v.tick(2);
        for _ in 0..79 {
            v.tick(2);
        }
        v.tick(2);
        assert_eq!(v.food, 17);
    }

    #[test]
    fn starvation_stops_at_one_heart_on_normal() {
        let mut v = hurt(3.0, 0, 0.0);
        for _ in 0..79 {
            assert!(!v.tick(2).damaged);
        }
        let change = v.tick(2);
        assert!(change.damaged);
        assert!(!change.died);
        assert_eq!(v.health, 2.0);
        for _ in 0..79 {
            v.tick(2);
        }
        v.tick(2);
        assert_eq!(v.health, 1.0);
        for _ in 0..800 {
            assert!(!v.tick(2).damaged);
        }
        assert_eq!(v.health, 1.0);
        assert!(!v.dead);
    }

    #[test]
    fn short_falls_are_free_and_long_falls_cost_hearts() {
        let mut v = Vitals::new();
        let mut y = 0.0;
        for _ in 0..3 {
            let from = [0.0, y, 0.0];
            y -= 1.0;
            assert_eq!(
                v.on_move(from, [0.0, y, 0.0], false, false),
                VitalsChange::NONE
            );
        }
        assert_eq!(
            v.on_move([0.0, y, 0.0], [0.0, y, 0.0], true, false),
            VitalsChange::NONE
        );
        assert_eq!(v.health, 20.0);

        let mut v = Vitals::new();
        let mut y = 10.0;
        while y > 0.0 {
            let from = [0.0, y, 0.0];
            y -= 0.5;
            v.on_move(from, [0.0, y, 0.0], false, false);
        }
        let change = v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, false);
        assert!(change.damaged);
        assert_eq!(v.health, 13.0, "ten blocks cost seven hearts of damage");
        assert_eq!(v.fall_distance, 0.0);
    }

    #[test]
    fn fall_damage_rounds_down() {
        for (blocks, expected) in [(3.0f64, 20.0f32), (4.0, 19.0), (7.9, 16.0), (8.0, 15.0)] {
            let mut v = Vitals::new();
            let mut y = blocks;
            while y > 0.0 {
                let from = [0.0, y, 0.0];
                y -= 1.0f64.min(y);
                v.on_move(from, [0.0, y, 0.0], false, false);
            }
            v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, false);
            assert_eq!(v.health, expected, "fall of {blocks} blocks");
        }
    }

    #[test]
    fn water_resets_the_fall() {
        let mut v = Vitals::new();
        let mut y = 30.0;
        while y > 1.0 {
            let from = [0.0, y, 0.0];
            y -= 1.0;
            v.on_move(from, [0.0, y, 0.0], false, false);
        }
        let change = v.on_move([0.0, 1.0, 0.0], [0.0, 0.5, 0.0], false, true);
        assert_eq!(change, VitalsChange::NONE);
        let change = v.on_move([0.0, 0.5, 0.0], [0.0, 0.5, 0.0], true, true);
        assert_eq!(change, VitalsChange::NONE);
        assert_eq!(v.health, 20.0);
    }

    #[test]
    fn rising_does_not_count_as_falling() {
        let mut v = Vitals::new();
        let change = v.on_move([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], false, false);
        assert_eq!(change, VitalsChange::NONE);
        assert_eq!(v.fall_distance, 0.0);
        v.on_move([0.0, 1.0, 0.0], [0.0, 0.6, 0.0], false, false);
        let change = v.on_move([0.0, 0.6, 0.0], [0.0, 0.6, 0.0], true, false);
        assert_eq!(change, VitalsChange::NONE);
        assert_eq!(v.health, 20.0);
    }

    #[test]
    fn fatal_falls_kill() {
        let mut v = Vitals::new();
        let mut y = 30.0;
        while y > 0.0 {
            let from = [0.0, y, 0.0];
            y -= 1.5;
            v.on_move(from, [0.0, y, 0.0], false, false);
        }
        let change = v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], true, false);
        assert!(change.died);
        assert!(v.dead);
        assert_eq!(v.health, 0.0);
        assert_eq!(v.tick(2), VitalsChange::NONE);
        assert_eq!(
            v.on_move([0.0, 0.0, 0.0], [0.0, -5.0, 0.0], false, false),
            VitalsChange::NONE
        );
    }

    #[test]
    fn respawn_restores_full_vitals() {
        let mut v = hurt(0.0, 0, 0.0);
        v.dead = true;
        v.fall_distance = 12.0;
        v.respawn();
        assert_eq!(v, Vitals::new());
    }

    #[test]
    fn sprinting_drains_exhaustion_but_walking_does_not() {
        let mut v = Vitals::new();
        for _ in 0..200 {
            v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.28], true, false);
            v.on_move([0.0, 0.0, 0.28], [0.0, 0.0, 0.0], true, false);
        }
        assert!(v.exhaustion > 10.0);
        assert_eq!(v.food, 20);
        for _ in 0..3 {
            v.tick(2);
        }
        assert!(v.saturation < 5.0);
        let mut v = Vitals::new();
        for _ in 0..500 {
            v.on_move([0.0, 0.0, 0.0], [0.0, 0.0, 0.2], true, false);
            v.on_move([0.0, 0.0, 0.2], [0.0, 0.0, 0.0], true, false);
        }
        assert_eq!(v.exhaustion, 0.0, "walking does not exhaust");
    }

    #[test]
    fn breaking_blocks_exhausts() {
        let mut v = Vitals::new();
        for _ in 0..810 {
            v.broke_block();
        }
        assert!(v.exhaustion >= 4.0);
        v.tick(2);
        assert_eq!(v.saturation, 4.0);
        assert!(v.exhaustion < 4.0);
        v.tick(2);
        assert_eq!(v.saturation, 4.0);
    }

    #[test]
    fn saved_vitals_round_trip() {
        let mut v = Vitals::new();
        v.on_move([0.0, 10.0, 0.0], [0.0, 9.0, 0.0], false, false);
        let saved = v.to_saved();
        let loaded = Vitals::from_saved(&saved, false);
        assert_eq!(loaded, v);
        let dead = Vitals::from_saved(&saved, true);
        assert!(dead.dead);
    }
}
#[cfg(test)]
mod recorded {
    //! `Vitals::environment` against what the real server did to a player
    //! (`mako-difftest/traces/1.21.11-survival-loop`).

    use super::*;

    macro_rules! trace {
        ($name:literal) => {
            include_str!(concat!(
                "../../../mako-difftest/traces/1.21.11-survival-loop/",
                $name,
                ".json"
            ))
        };
    }

    /// The tick and damage type of every hit on the player, up to `until`.
    fn hits(trace: &str, until: u64) -> Vec<(u64, i32)> {
        let trace: serde_json::Value = serde_json::from_str(trace).unwrap();
        trace["traffic"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"].as_str().unwrap().ends_with("damage_event"))
            .filter_map(|p| {
                let wire = p["wire"].as_str().unwrap();
                let tick = p["tick"].as_u64().unwrap();
                let kind = i32::from_str_radix(&wire[2..4], 16).unwrap();
                (wire.starts_with("01") && tick <= until && kind != 18).then_some((tick, kind))
            })
            .collect()
    }

    fn run(until: u64, around: impl Fn(u64) -> Surroundings) -> Vec<(u64, i32)> {
        let mut vitals = Vitals::new();
        let mut out = Vec::new();
        for tick in 0..=until {
            // The player is kept alive: only the rhythm is compared.
            vitals.health = MAX_HEALTH;
            vitals.tick(2);
            if let Some((hazard, _)) = vitals.environment(around(tick), |_, amount| amount).damage {
                out.push((tick, hazard.damage_type()));
            }
        }
        out
    }

    #[test]
    fn drowning_hurts_when_the_recording_does() {
        let ours = run(564, |tick| Surroundings {
            eyes_in_water: tick >= 5,
            in_water: tick >= 5,
            ..Surroundings::default()
        });
        assert_eq!(ours, hits(trace!("01_drown"), 564));
    }

    #[test]
    fn lava_hurts_every_ten_ticks() {
        let ours = run(50, |tick| Surroundings {
            in_lava: tick >= 10,
            ..Surroundings::default()
        });
        assert_eq!(ours, hits(trace!("06_lava_death"), 50));
    }

    #[test]
    fn a_wall_around_the_head_hurts_when_it_appears() {
        let ours = run(10, |tick| Surroundings {
            in_wall: tick >= 10,
            ..Surroundings::default()
        });
        assert_eq!(ours, hits(trace!("09_in_wall"), 10));
    }

    #[test]
    fn the_void_and_a_cactus_hurt_every_ten_ticks() {
        let ours = run(45, |tick| Surroundings {
            below_world: tick >= 5,
            ..Surroundings::default()
        });
        assert_eq!(ours, hits(trace!("10_void"), 45));
        let ours = run(71, |tick| Surroundings {
            on_cactus: tick >= 11,
            ..Surroundings::default()
        });
        assert_eq!(ours, hits(trace!("08_cactus"), 71));
    }

    /// A fire block for `ticks` from tick 5: the hits while in it, and about when the player
    /// stops burning (the real server's fire grows by a random amount).
    fn fire(trace: &str, ticks: u64, recorded_out: u64) {
        let mut vitals = Vitals::new();
        let mut burning_until = 0;
        let mut ours = Vec::new();
        for tick in 0..600 {
            vitals.health = MAX_HEALTH;
            vitals.tick(2);
            let around = Surroundings {
                in_fire: (5..5 + ticks).contains(&tick),
                ..Surroundings::default()
            };
            if let Some((hazard, _)) = vitals.environment(around, |_, amount| amount).damage {
                ours.push((tick, hazard.damage_type()));
            }
            if vitals.fire > 0 {
                burning_until = tick + 1;
            }
        }
        let inside = |hits: &[(u64, i32)]| {
            hits.iter()
                .copied()
                .filter(|&(tick, _)| tick < 25)
                .collect::<Vec<_>>()
        };
        assert_eq!(inside(&ours), inside(&hits(trace, 600)));
        assert!(
            burning_until.abs_diff(recorded_out) <= 12,
            "{ticks}: out at {burning_until}, recorded {recorded_out}"
        );
    }

    #[test]
    fn fire_catches_after_a_second_and_lasts_as_recorded() {
        fire(trace!("fire_025"), 25, 193);
        fire(trace!("fire_040"), 40, 219);
        fire(trace!("fire_060"), 60, 248);
        fire(trace!("fire_100"), 100, 311);
    }
}
