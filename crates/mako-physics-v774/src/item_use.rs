//! Using an item over several ticks: eating, drinking, drawing a bow or
//! crossbow, raising a shield, looking through a spyglass.
//!
//! Matches the recorded 1.21.11 client traces (`scenarios/1.21.11-use`):
//!
//! - A use click, or the use key held while nothing is in use, tries to use
//!   the held item and then waits [`USE_REPEAT_DELAY`] ticks before the held
//!   key tries again. An item that cannot start (food at full hunger, a bow
//!   without arrows) sends a Use Item packet every 4 ticks and nothing else.
//! - The client never finishes a use by itself: food and drinks end when the
//!   server clears the "hand active" flag in the player's entity data, and
//!   the held key then starts the next bite on the next tick.
//! - Releasing the key while using stops the use and sends Player Action
//!   `RELEASE_USE_ITEM` (bows and crossbows fire on it).
//! - While using, movement input is scaled by the item's `use_effects` speed
//!   (0.2 by default) and a sprint cannot start unless `can_sprint`; a sprint
//!   that was already running keeps going.
//! - A shield blocks once it has been held for its `blocks_attacks` block
//!   delay (5 ticks). An axe hit makes the server end the use and put the
//!   shield on cooldown; the held key keeps retrying every 4 ticks and the
//!   shield rises again on the first retry after the cooldown ran out
//!   (`scenarios/1.21.11-shield`).

use mako_protocol::v774::entities::serverbound::PlayerAction;
use mako_protocol::v774::play::BlockPos;

/// Ticks between two use attempts while the key is held, pinned by the use and shield traces.
pub const USE_REPEAT_DELAY: u8 = 4;

/// Ticks a trident must be held before releasing it throws it or launches the player.
pub const TRIDENT_MIN_HOLD_TICKS: u32 = 10;

/// Player Action id for releasing the use key.
pub const ACTION_RELEASE_USE_ITEM: i32 = 5;

/// The `minecraft:use_effects` component, with its defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UseEffects {
    pub can_sprint: bool,
    pub speed_multiplier: f32,
}

impl UseEffects {
    pub const DEFAULT: Self = Self {
        can_sprint: false,
        speed_multiplier: 0.2,
    };
}

impl Default for UseEffects {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What a use of the held item does, from its item id and components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UseAction {
    /// Nothing to hold (blocks, tools, empty hand).
    #[default]
    None,
    /// `minecraft:consumable`. Food (`minecraft:food`) needs hunger unless it
    /// can always be eaten; anything else (potions, milk) always starts.
    Consume { food: bool, can_always_eat: bool },
    /// Bow: needs ammunition unless in creative.
    Bow,
    /// Crossbow: loads when not charged and there is ammunition; a charged
    /// crossbow fires at once and is not held.
    Crossbow { charged: bool },
    /// Firework rocket: used in the air it only swings the hand, and only while gliding (the
    /// server launches it and the rocket entity does the pushing).
    Rocket,
    /// Shield, spyglass, goat horn, brush, spear: always held.
    Hold,
    /// Trident: held unless it has one durability point left; a Riptide one (`riptide` is its
    /// level) also needs water or rain around the player.
    Trident { riptide: u8, last_point: bool },
}

/// The player state a use start depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UseContext {
    pub food_level: i32,
    /// Creative or otherwise invulnerable: may always eat, needs no arrows.
    pub instabuild: bool,
    /// An arrow (or firework for a crossbow) in the inventory or off hand.
    pub has_ammo: bool,
    /// The player is in water or in the rain.
    pub wet: bool,
}

impl UseAction {
    /// Whether a use click starts holding the item.
    pub fn starts(self, ctx: UseContext) -> bool {
        match self {
            Self::None => false,
            Self::Consume {
                food,
                can_always_eat,
            } => !food || can_always_eat || ctx.instabuild || ctx.food_level < 20,
            Self::Bow => ctx.has_ammo || ctx.instabuild,
            Self::Crossbow { charged } => !charged && (ctx.has_ammo || ctx.instabuild),
            Self::Rocket => false,
            Self::Hold => true,
            Self::Trident {
                riptide,
                last_point,
            } => !last_point && (riptide == 0 || ctx.wet),
        }
    }

    /// The Riptide level when releasing the key launches the player: held for at least
    /// [`TRIDENT_MIN_HOLD_TICKS`] and still wet.
    pub fn riptide_launch(self, held_ticks: u32, ctx: UseContext) -> Option<u8> {
        match self {
            Self::Trident {
                riptide,
                last_point,
            } if riptide > 0 && !last_point && ctx.wet && held_ticks >= TRIDENT_MIN_HOLD_TICKS => {
                Some(riptide)
            }
            _ => None,
        }
    }
}

/// What the key handling of one tick asks the caller to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseKey {
    Nothing,
    /// Try to use the held item: send the use packets, then call
    /// [`ItemUser::start`] if the item starts.
    Use,
    /// The key was released while using: send the returned packet.
    Release(PlayerAction),
}

/// The use key and the item in use, ticked like the client.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ItemUser {
    delay: u8,
    using: Option<UseEffects>,
    ticks: u32,
    block_delay: Option<u32>,
}

impl ItemUser {
    pub fn new() -> Self {
        Self::default()
    }

    /// The effects of the item in use, if one is.
    pub fn using(&self) -> Option<UseEffects> {
        self.using
    }

    pub fn is_using(&self) -> bool {
        self.using.is_some()
    }

    /// Key handling at the start of a client tick. `down` is the use key's
    /// state, `clicked` a press since the last tick.
    pub fn key(&mut self, down: bool, clicked: bool) -> UseKey {
        self.delay = self.delay.saturating_sub(1);
        if self.using.is_some() {
            if down {
                return UseKey::Nothing;
            }
            self.using = None;
            return UseKey::Release(release_packet());
        }
        if clicked || (down && self.delay == 0) {
            self.delay = USE_REPEAT_DELAY;
            return UseKey::Use;
        }
        UseKey::Nothing
    }

    /// A press of the use key between ticks, handled at once. Vanilla
    /// consumes the click in the next tick after counting the delay down, so
    /// the retry delay starts one tick higher here.
    pub fn click(&mut self) -> UseKey {
        if self.using.is_some() {
            return UseKey::Nothing;
        }
        self.delay = USE_REPEAT_DELAY + 1;
        UseKey::Use
    }

    /// The held item started: it is in use until the key is released or the
    /// server says the hand is no longer active.
    pub fn start(&mut self, effects: UseEffects) {
        self.start_blocking(effects, None);
    }

    /// Like [`Self::start`] for an item that blocks attacks after `block_delay` ticks of use.
    pub fn start_blocking(&mut self, effects: UseEffects, block_delay: Option<u32>) {
        self.using = Some(effects);
        self.ticks = 0;
        self.block_delay = block_delay;
    }

    /// Ticks the current use has run; counted after the player tick.
    pub fn use_ticks(&self) -> u32 {
        if self.using.is_some() { self.ticks } else { 0 }
    }

    /// A raised shield that has been held for its block delay.
    pub fn blocking(&self) -> bool {
        self.using.is_some() && self.block_delay.is_some_and(|delay| self.ticks >= delay)
    }

    /// Once per client tick, after the player moved.
    pub fn tick(&mut self) {
        if self.using.is_some() {
            self.ticks = self.ticks.saturating_add(1);
        }
    }

    /// Stops a use without a packet: the held item changed, the player died
    /// or a screen opened.
    pub fn stop(&mut self) {
        self.using = None;
    }

    /// The server's "hand active" flag for this player. The server starts a
    /// use the client did not predict with `effects`, and ends one (a finished
    /// meal) by clearing the flag.
    pub fn server_flag(&mut self, active: bool, effects: UseEffects) {
        match (active, self.using.is_some()) {
            (true, false) => self.start(effects),
            (false, true) => self.using = None,
            _ => {}
        }
    }
}

/// Item cooldowns from the server's Cooldown packets, by cooldown group
/// (the item id unless the item has a `use_cooldown` group).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemCooldowns {
    /// Group, ticks left, ticks it started with.
    groups: Vec<(String, u32, u32)>,
}

impl ItemCooldowns {
    pub fn new() -> Self {
        Self::default()
    }

    /// A Cooldown packet; 0 ticks clears the group.
    pub fn set(&mut self, group: &str, ticks: i32) {
        self.groups.retain(|(name, ..)| name != group);
        if let Ok(ticks) = u32::try_from(ticks)
            && ticks > 0
        {
            self.groups.push((group.to_string(), ticks, ticks));
        }
    }

    pub fn is_cooling(&self, group: &str) -> bool {
        self.groups.iter().any(|(name, ..)| name == group)
    }

    /// How much of the group's cooldown is left, from 1 to 0, `partial` of a
    /// tick after the last tick.
    pub fn fraction(&self, group: &str, partial: f32) -> f32 {
        self.groups
            .iter()
            .find(|(name, ..)| name == group)
            .map_or(0.0, |&(_, left, total)| {
                ((left as f32 - partial) / total as f32).clamp(0.0, 1.0)
            })
    }

    /// Once per client tick: a cooldown of n ticks covers the n - 1 tick ends after it arrived.
    pub fn tick(&mut self) {
        for (_, ticks, _) in &mut self.groups {
            *ticks -= 1;
        }
        self.groups.retain(|(_, ticks, _)| *ticks > 0);
    }
}

fn release_packet() -> PlayerAction {
    PlayerAction {
        status: ACTION_RELEASE_USE_ITEM,
        location: BlockPos { x: 0, y: 0, z: 0 },
        face: 0,
        sequence: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUNGRY: UseContext = UseContext {
        food_level: 10,
        instabuild: false,
        has_ammo: false,
        wet: false,
    };

    #[test]
    fn food_needs_hunger_unless_it_can_always_be_eaten() {
        let beef = UseAction::Consume {
            food: true,
            can_always_eat: false,
        };
        let full = UseContext {
            food_level: 20,
            ..HUNGRY
        };
        assert!(beef.starts(HUNGRY));
        assert!(!beef.starts(full));
        let apple = UseAction::Consume {
            food: true,
            can_always_eat: true,
        };
        assert!(apple.starts(full));
        let potion = UseAction::Consume {
            food: false,
            can_always_eat: false,
        };
        assert!(potion.starts(full));
        let creative = UseContext {
            instabuild: true,
            ..full
        };
        assert!(beef.starts(creative));
    }

    #[test]
    fn a_riptide_trident_needs_water_or_rain_and_a_whole_hold() {
        let plain = UseAction::Trident {
            riptide: 0,
            last_point: false,
        };
        let riptide = UseAction::Trident {
            riptide: 2,
            last_point: false,
        };
        let wet = UseContext {
            wet: true,
            ..HUNGRY
        };
        assert!(plain.starts(HUNGRY));
        assert!(!riptide.starts(HUNGRY));
        assert!(riptide.starts(wet));
        assert_eq!(riptide.riptide_launch(10, wet), Some(2));
        assert_eq!(riptide.riptide_launch(9, wet), None);
        assert_eq!(riptide.riptide_launch(10, HUNGRY), None);
        assert_eq!(plain.riptide_launch(30, wet), None);
        let worn = UseAction::Trident {
            riptide: 2,
            last_point: true,
        };
        assert!(!worn.starts(wet));
        assert_eq!(worn.riptide_launch(30, wet), None);
    }

    #[test]
    fn bows_need_arrows() {
        assert!(!UseAction::Bow.starts(HUNGRY));
        let armed = UseContext {
            has_ammo: true,
            ..HUNGRY
        };
        assert!(UseAction::Bow.starts(armed));
        assert!(UseAction::Crossbow { charged: false }.starts(armed));
        assert!(!UseAction::Crossbow { charged: true }.starts(armed));
    }

    #[test]
    fn held_key_retries_every_four_ticks() {
        let mut user = ItemUser::new();
        let mut uses = Vec::new();
        for tick in 0..13 {
            if user.key(true, tick == 0) == UseKey::Use {
                uses.push(tick);
            }
        }
        assert_eq!(uses, [0, 4, 8, 12]);
    }

    #[test]
    fn a_click_between_ticks_retries_on_the_same_tick_as_vanilla() {
        let mut user = ItemUser::new();
        assert_eq!(user.click(), UseKey::Use);
        let retries: Vec<_> = (0..5).map(|_| user.key(true, false)).collect();
        assert_eq!(retries[..4], [UseKey::Nothing; 4]);
        assert_eq!(retries[4], UseKey::Use);
    }

    #[test]
    fn release_while_using_sends_release_use_item() {
        let mut user = ItemUser::new();
        assert_eq!(user.key(true, true), UseKey::Use);
        user.start(UseEffects::DEFAULT);
        assert_eq!(user.key(true, false), UseKey::Nothing);
        let UseKey::Release(packet) = user.key(false, false) else {
            panic!("expected a release");
        };
        assert_eq!(packet.status, ACTION_RELEASE_USE_ITEM);
        assert!(!user.is_using());
    }

    #[test]
    fn a_shield_blocks_after_its_delay() {
        let mut user = ItemUser::new();
        user.start_blocking(UseEffects::DEFAULT, Some(5));
        for _ in 0..4 {
            user.tick();
        }
        assert!(!user.blocking());
        user.tick();
        assert!(user.blocking());
        assert_eq!(user.use_ticks(), 5);
        user.stop();
        assert!(!user.blocking());
        assert_eq!(user.use_ticks(), 0);
    }

    #[test]
    fn a_cooldown_lasts_its_ticks_minus_one_tick_end() {
        let mut cooldowns = ItemCooldowns::new();
        cooldowns.set("minecraft:shield", 100);
        let mut cooling = 0;
        while cooldowns.is_cooling("minecraft:shield") {
            cooldowns.tick();
            cooling += 1;
        }
        assert_eq!(cooling, 100);
        cooldowns.set("minecraft:shield", 20);
        cooldowns.set("minecraft:shield", 0);
        assert!(!cooldowns.is_cooling("minecraft:shield"));
    }

    #[test]
    fn server_end_lets_the_held_key_start_again_next_tick() {
        let mut user = ItemUser::new();
        assert_eq!(user.key(true, true), UseKey::Use);
        user.start(UseEffects::DEFAULT);
        for _ in 0..31 {
            assert_eq!(user.key(true, false), UseKey::Nothing);
        }
        user.server_flag(false, UseEffects::DEFAULT);
        assert_eq!(user.key(true, false), UseKey::Use);
    }
}
