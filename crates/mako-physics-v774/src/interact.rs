use mako_protocol::v774::entities::serverbound::{
    Interact, InteractKind, PlayerAction, UseItem, UseItemOn,
};
use mako_protocol::v774::play::BlockPos;
use mako_protocol::v774::play::serverbound::{SetHeldSlot, SwingArm};

use crate::combat::{AttackCooldown, EntityHit};
use crate::dig::DESTROY_DELAY_TICKS;
use crate::entity_use::EntityUse;
use crate::raycast::{BlockHit, Direction};

pub const MAIN_HAND: i32 = 0;
pub const OFF_HAND: i32 = 1;
pub const HOTBAR_SLOTS: i16 = 9;

const ACTION_START_DESTROY: i32 = 0;
const ACTION_CANCEL_DESTROY: i32 = 1;
const ACTION_STOP_DESTROY: i32 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InteractionPacket {
    Attack(Interact),
    Swing(SwingArm),
    Action(PlayerAction),
    UseItemOn(UseItemOn),
    UseItem(UseItem),
    HeldSlot(SetHeldSlot),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Dig {
    pos: BlockPos,
    face: Direction,
    progress: f32,
    /// Looking away from the block suspends digging without an abort packet. It does not
    /// resume, even when the same block is targeted again, until the attack key is released
    /// (`retarget_air_abort` and `suspend_resume_same` oracle traces).
    suspended: bool,
    /// Whether the real client's `isDestroying` is set. A dig that picks up a block the
    /// client just broke (the server refused it, or put another block there) adds progress
    /// and can finish, but was never started with a packet and is not aborted either.
    active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interactor {
    sequence: i32,
    digging: Option<Dig>,
    /// The block the last finished dig broke. The real client keeps it as its destroy target
    /// after the break, and a held attack key that finds a block there again once the delay
    /// is over goes on digging it without a Start Destroy Block
    /// (`refuse_break_bedrock` oracle trace).
    broke: Option<BlockPos>,
    destroy_delay: u8,
    selected_slot: i16,
    cooldown: AttackCooldown,
    /// Attacks and misses so far; the first-person hand restarts its charge on each.
    attacks: u32,
}

impl Default for Interactor {
    fn default() -> Self {
        Self::new()
    }
}

impl Interactor {
    pub fn new() -> Self {
        Self::with_sequence(0)
    }

    /// Starts with the interaction-sequence counter carried over from earlier scenarios in
    /// the same oracle recording. New game sessions use [`Interactor::new`] instead.
    pub fn with_sequence(sequence: i32) -> Self {
        Self {
            sequence,
            digging: None,
            broke: None,
            destroy_delay: 0,
            selected_slot: 0,
            cooldown: AttackCooldown::default(),
            attacks: 0,
        }
    }

    /// Advances the attack charge by one tick. Called once per player tick.
    pub fn tick_attack(&mut self) {
        self.cooldown.tick();
    }

    /// Restarts the attack charge. The player tick calls this when the held stack changed
    /// (another slot, another item, or a different count), after `tick_attack`.
    pub fn reset_attack(&mut self) {
        self.cooldown.reset();
    }

    /// Sets the attack speed the charge uses from the next tick on. Vanilla applies the
    /// held item's attack speed one tick after a slot change.
    pub fn set_attack_speed(&mut self, attack_speed: f64) {
        self.cooldown.attack_speed = attack_speed;
    }

    /// How many attacks and misses the attack key has made.
    pub fn attacks(&self) -> u32 {
        self.attacks
    }

    /// The attack charge from 0 to 1, as the attack indicator and the server see it.
    pub fn attack_strength(&self, partial_ticks: f32) -> f32 {
        self.cooldown.strength_scale(partial_ticks)
    }

    /// Ticks a full attack charge takes with the current attack speed.
    pub fn attack_period(&self) -> f32 {
        self.cooldown.period_ticks()
    }

    pub fn selected_slot(&self) -> i16 {
        self.selected_slot
    }

    pub fn digging(&self) -> Option<BlockPos> {
        self.digging.map(|dig| dig.pos)
    }

    /// The block being dug and its break progress from 0 to 1.
    pub fn dig_progress(&self) -> Option<(BlockPos, f32)> {
        self.digging.map(|dig| (dig.pos, dig.progress.min(1.0)))
    }

    /// Whether a dig was started with a packet and is still going (the real client's
    /// `isDestroying`), as opposed to one that picked up the block just broken.
    pub fn is_destroying(&self) -> bool {
        self.digging.is_some_and(|dig| dig.active)
    }

    /// Ticks left before a finished or creative break lets the next block start.
    pub fn destroy_delay(&self) -> u8 {
        self.destroy_delay
    }

    fn next_sequence(&mut self) -> i32 {
        self.sequence += 1;
        self.sequence
    }

    fn swing(&self) -> InteractionPacket {
        self.swing_in(MAIN_HAND)
    }

    /// A swing in an explicitly chosen hand. Placement and block actions swing the hand
    /// that consumed the click; placement `offhand_stone` and empty-door traces pin this.
    pub fn swing_in(&self, hand: i32) -> InteractionPacket {
        InteractionPacket::Swing(SwingArm { hand })
    }

    fn action(&mut self, status: i32, pos: BlockPos, face: Direction) -> InteractionPacket {
        let sequence = self.next_sequence();
        InteractionPacket::Action(PlayerAction {
            status,
            location: pos,
            face: face.id() as i8,
            sequence,
        })
    }

    /// Aborts use sequence zero, not the next interaction sequence. Releasing the key uses
    /// the down face; a direct block-to-block retarget uses the face currently under the
    /// crosshair (1.21.11 digging oracle traces).
    fn cancel_action(pos: BlockPos, face: Direction) -> InteractionPacket {
        InteractionPacket::Action(PlayerAction {
            status: ACTION_CANCEL_DESTROY,
            location: pos,
            face: face.id() as i8,
            sequence: 0,
        })
    }

    fn abort(&mut self, face: Direction) -> Option<InteractionPacket> {
        let dig = self.digging.take()?;
        dig.active.then(|| Self::cancel_action(dig.pos, face))
    }

    /// Starts breaking a block. START goes before the swing. A block whose first progress
    /// step is 1 or more finishes immediately without STOP; creative breaking also only
    /// sends START and starts the destroy delay (1.21.11 `instant_slime` and
    /// `creative_stone_chain` oracle traces).
    fn start_break(
        &mut self,
        hit: &BlockHit,
        instabuild: bool,
        progress: f32,
        out: &mut Vec<InteractionPacket>,
    ) {
        let pos = block_pos(hit);
        let start = self.action(ACTION_START_DESTROY, pos, hit.face);
        if instabuild {
            self.digging = None;
            self.destroy_delay = DESTROY_DELAY_TICKS;
        } else if progress < 1.0 {
            self.digging = Some(Dig {
                pos,
                face: hit.face,
                progress: 0.0,
                suspended: false,
                active: true,
            });
            self.broke = None;
        }
        out.push(start);
        out.push(self.swing());
    }

    /// A click of the attack key. An entity under the crosshair is attacked (Interact then
    /// Swing, like vanilla), a block starts digging, and a miss only swings. Attacks and misses
    /// reset the attack charge.
    pub fn press_attack(
        &mut self,
        entity: Option<EntityHit>,
        hit: Option<&BlockHit>,
        sneaking: bool,
        instabuild: bool,
        progress: f32,
        out: &mut Vec<InteractionPacket>,
    ) {
        if let Some(entity) = entity {
            self.cooldown.reset();
            self.attacks = self.attacks.wrapping_add(1);
            out.push(InteractionPacket::Attack(Interact {
                target: entity.id,
                kind: InteractKind::Attack,
                sneaking,
            }));
            out.push(self.swing());
            return;
        }
        match hit {
            None => {
                self.cooldown.reset();
                self.attacks = self.attacks.wrapping_add(1);
                out.push(self.swing());
            }
            Some(hit) => {
                let pos = block_pos(hit);
                match self.digging {
                    // Once a dig was suspended by looking at air, clicks do not restart it
                    // (`retarget_air_abort`); the release abort is what ends it.
                    Some(dig) if dig.suspended => {}
                    // A repeated click on the same in-progress block swings but does not
                    // restart its progress (`jump_click_hand_dirt` tick 1).
                    Some(dig) if dig.active && dig.pos == pos => out.push(self.swing()),
                    Some(_) => {
                        if let Some(packet) = self.abort(hit.face) {
                            out.push(packet);
                        }
                        self.start_break(hit, instabuild, progress, out);
                    }
                    None => self.start_break(hit, instabuild, progress, out),
                }
            }
        }
    }

    pub fn continue_attack(
        &mut self,
        hit: Option<&BlockHit>,
        instabuild: bool,
        progress: f32,
        out: &mut Vec<InteractionPacket>,
    ) {
        let Some(hit) = hit else {
            // Looking at air freezes the current dig without aborting it. The abort is sent
            // only when the attack key is released (`retarget_air_abort`).
            if let Some(dig) = &mut self.digging {
                dig.suspended = true;
            }
            return;
        };
        if self.digging.is_some_and(|dig| dig.suspended) {
            return;
        }
        // The delay counts down only while a block is under the crosshair. The hand keeps
        // swinging on those ticks (`finish_delay_hand_dirt`), but not over air
        // (`tool_shovel_dirt`).
        if self.destroy_delay > 0 {
            self.destroy_delay -= 1;
            out.push(self.swing());
            return;
        }
        let pos = block_pos(hit);
        if instabuild {
            self.start_break(hit, true, progress, out);
            return;
        }
        match self.digging {
            None if self.broke == Some(pos) => {
                self.digging = Some(Dig {
                    pos,
                    face: hit.face,
                    progress: 0.0,
                    suspended: false,
                    active: false,
                });
            }
            None => {
                // An automatic start after the delay does not add progress until the next
                // tick (`finish_delay_hand_dirt` tick 20).
                self.start_break(hit, false, progress, out);
                return;
            }
            Some(dig) if dig.pos != pos => {
                if let Some(packet) = self.abort(hit.face) {
                    out.push(packet);
                }
                self.start_break(hit, false, progress, out);
            }
            _ => {}
        }
        let Some(dig) = self.digging.as_mut() else {
            return;
        };
        dig.progress += progress;
        if dig.progress >= 1.0 {
            let face = dig.face;
            self.digging = None;
            self.broke = Some(pos);
            self.destroy_delay = DESTROY_DELAY_TICKS;
            // STOP goes before the swing on the finishing tick (`finish_delay_hand_dirt`
            // tick 14); every unfinished digging tick only swings.
            out.push(self.action(ACTION_STOP_DESTROY, pos, face));
        }
        out.push(self.swing());
    }

    /// A right click on an entity with `hand`: Interact At with the hit point relative to the
    /// position the server sends (feet for ordinary entities, center for hanging entities),
    /// then Interact unless that consumed the click, then a swing for entities that swing.
    /// The bool is true when the click was consumed and the item is not used.
    pub fn use_on_entity(
        &self,
        hand: i32,
        target: i32,
        location: [f32; 3],
        sneaking: bool,
        kind: EntityUse,
    ) -> (Vec<InteractionPacket>, bool) {
        let mut packets = vec![InteractionPacket::Attack(Interact {
            target,
            kind: InteractKind::InteractAt {
                x: location[0],
                y: location[1],
                z: location[2],
                hand,
            },
            sneaking,
        })];
        if kind == EntityUse::ConsumeAt {
            return (packets, true);
        }
        packets.push(InteractionPacket::Attack(Interact {
            target,
            kind: InteractKind::Interact { hand },
            sneaking,
        }));
        if kind == EntityUse::ConsumeSwing {
            packets.push(InteractionPacket::Swing(SwingArm { hand }));
        }
        (packets, kind != EntityUse::Pass)
    }

    pub fn release_attack(&mut self) -> Vec<InteractionPacket> {
        self.abort(Direction::Down).into_iter().collect()
    }

    /// Forgets the block being dug without a packet.
    pub fn clear_digging(&mut self) {
        self.digging = None;
    }

    pub fn press_use(
        &mut self,
        hit: Option<&BlockHit>,
        yaw: f32,
        pitch: f32,
    ) -> Vec<InteractionPacket> {
        match hit {
            Some(hit) => vec![self.use_item_on_in(MAIN_HAND, hit)],
            None => vec![self.use_item_in(MAIN_HAND, yaw, pitch)],
        }
    }

    /// Use Item On the block under the crosshair with `hand`.
    pub fn use_item_on_in(&mut self, hand: i32, hit: &BlockHit) -> InteractionPacket {
        InteractionPacket::UseItemOn(UseItemOn {
            hand,
            location: block_pos(hit),
            direction: hit.face.id(),
            cursor: hit.cursor(),
            inside_block: hit.inside,
            world_border_hit: false,
            sequence: self.next_sequence(),
        })
    }

    /// Use Item for `hand` with nothing under the crosshair.
    pub fn use_item_in(&mut self, hand: i32, yaw: f32, pitch: f32) -> InteractionPacket {
        InteractionPacket::UseItem(UseItem {
            hand,
            sequence: self.next_sequence(),
            yaw,
            pitch,
        })
    }

    pub fn select_slot(&mut self, slot: i16) -> Option<InteractionPacket> {
        if !(0..HOTBAR_SLOTS).contains(&slot) || slot == self.selected_slot {
            return None;
        }
        self.selected_slot = slot;
        Some(InteractionPacket::HeldSlot(SetHeldSlot { slot }))
    }

    pub fn server_slot(&mut self, slot: i32) {
        if let Ok(slot) = i16::try_from(slot)
            && (0..HOTBAR_SLOTS).contains(&slot)
        {
            self.selected_slot = slot;
        }
    }
}

fn block_pos(hit: &BlockHit) -> BlockPos {
    BlockPos {
        x: hit.pos[0],
        y: hit.pos[1],
        z: hit.pos[2],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aabb::Aabb;

    fn hit(x: i32, y: i32, z: i32, face: Direction) -> BlockHit {
        BlockHit {
            pos: [x, y, z],
            face,
            hit: [f64::from(x) + 0.5, f64::from(y) + 1.0, f64::from(z) + 0.5],
            inside: false,
        }
    }

    fn press_packets(
        interactor: &mut Interactor,
        entity: Option<EntityHit>,
        hit: Option<&BlockHit>,
        sneaking: bool,
        instabuild: bool,
        progress: f32,
    ) -> Vec<InteractionPacket> {
        let mut out = Vec::new();
        interactor.press_attack(entity, hit, sneaking, instabuild, progress, &mut out);
        out
    }

    fn continue_packets(
        interactor: &mut Interactor,
        hit: Option<&BlockHit>,
        instabuild: bool,
        progress: f32,
    ) -> Vec<InteractionPacket> {
        let mut out = Vec::new();
        interactor.continue_attack(hit, instabuild, progress, &mut out);
        out
    }

    fn kinds(packets: &[InteractionPacket]) -> Vec<&'static str> {
        packets
            .iter()
            .map(|packet| match packet {
                InteractionPacket::Attack(_) => "attack",
                InteractionPacket::Swing(_) => "swing",
                InteractionPacket::Action(_) => "action",
                InteractionPacket::UseItemOn(_) => "use-on",
                InteractionPacket::UseItem(_) => "use",
                InteractionPacket::HeldSlot(_) => "held",
            })
            .collect()
    }

    fn status(packet: &InteractionPacket) -> i32 {
        match packet {
            InteractionPacket::Action(action) => action.status,
            other => panic!("expected an action, got {other:?}"),
        }
    }

    fn statuses(packets: &[InteractionPacket]) -> Vec<i32> {
        packets
            .iter()
            .filter(|packet| matches!(packet, InteractionPacket::Action(_)))
            .map(status)
            .collect()
    }

    #[test]
    fn creative_press_starts_then_swings_and_never_stops() {
        let mut interactor = Interactor::new();
        let packets = press_packets(
            &mut interactor,
            None,
            Some(&hit(1, -61, 1, Direction::Up)),
            false,
            true,
            0.0,
        );
        assert_eq!(kinds(&packets), ["action", "swing"]);
        let InteractionPacket::Action(start) = packets[0] else {
            panic!("expected an action");
        };
        assert_eq!(start.status, ACTION_START_DESTROY);
        assert_eq!(start.location, BlockPos { x: 1, y: -61, z: 1 });
        assert_eq!(start.face, 1);
        assert_eq!(start.sequence, 1);
        assert_eq!(interactor.digging(), None);
        assert_eq!(interactor.destroy_delay(), DESTROY_DELAY_TICKS);
    }

    #[test]
    fn survival_press_starts_and_release_cancels_without_a_sequence() {
        let mut interactor = Interactor::new();
        let packets = press_packets(
            &mut interactor,
            None,
            Some(&hit(1, -61, 1, Direction::Up)),
            false,
            false,
            0.1,
        );
        assert_eq!(kinds(&packets), ["action", "swing"]);
        assert_eq!(interactor.digging(), Some(BlockPos { x: 1, y: -61, z: 1 }));
        let packets = interactor.release_attack();
        assert_eq!(kinds(&packets), ["action"]);
        let InteractionPacket::Action(cancel) = packets[0] else {
            panic!("expected an action");
        };
        assert_eq!(cancel.status, ACTION_CANCEL_DESTROY);
        assert_eq!(cancel.location, BlockPos { x: 1, y: -61, z: 1 });
        assert_eq!(cancel.face, 0);
        assert_eq!(cancel.sequence, 0);
        assert_eq!(interactor.digging(), None);
        assert!(interactor.release_attack().is_empty());
    }

    #[test]
    fn attacking_air_only_swings() {
        let mut interactor = Interactor::new();
        let packets = press_packets(&mut interactor, None, None, false, false, 0.0);
        assert_eq!(kinds(&packets), ["swing"]);
        let packets = press_packets(&mut interactor, None, None, false, true, 0.0);
        assert_eq!(kinds(&packets), ["swing"]);
    }

    #[test]
    fn clicking_the_same_dig_again_only_swings() {
        let mut interactor = Interactor::new();
        let target = hit(1, -61, 1, Direction::Up);
        press_packets(&mut interactor, None, Some(&target), false, false, 0.1);
        continue_packets(&mut interactor, Some(&target), false, 0.1);
        let before = interactor.dig_progress();
        let packets = press_packets(&mut interactor, None, Some(&target), false, false, 0.1);
        assert_eq!(kinds(&packets), ["swing"]);
        assert_eq!(interactor.dig_progress(), before);
    }

    #[test]
    fn retargeting_aborts_the_old_block_before_starting_the_new_one() {
        let mut interactor = Interactor::new();
        let target = hit(1, -61, 1, Direction::Up);
        let other = hit(2, -61, 1, Direction::Up);
        let packets = continue_packets(&mut interactor, Some(&target), false, 0.1);
        assert_eq!(kinds(&packets), ["action", "swing"]);
        assert_eq!(interactor.digging(), Some(BlockPos { x: 1, y: -61, z: 1 }));
        assert_eq!(
            interactor.dig_progress(),
            Some((BlockPos { x: 1, y: -61, z: 1 }, 0.0))
        );
        assert_eq!(
            kinds(&continue_packets(
                &mut interactor,
                Some(&target),
                false,
                0.1
            )),
            ["swing"]
        );
        let packets = continue_packets(&mut interactor, Some(&other), false, 0.1);
        assert_eq!(kinds(&packets), ["action", "action", "swing", "swing"]);
        let InteractionPacket::Action(abort) = packets[0] else {
            panic!("expected an action");
        };
        assert_eq!(abort.status, ACTION_CANCEL_DESTROY);
        assert_eq!(abort.location, BlockPos { x: 1, y: -61, z: 1 });
        assert_eq!(abort.face, 1);
        assert_eq!(abort.sequence, 0);
        assert_eq!(status(&packets[1]), ACTION_START_DESTROY);
        assert_eq!(interactor.digging(), Some(BlockPos { x: 2, y: -61, z: 1 }));
        assert_eq!(
            interactor.dig_progress(),
            Some((BlockPos { x: 2, y: -61, z: 1 }, 0.1))
        );
    }

    #[test]
    fn looking_at_air_suspends_the_dig_until_release() {
        let mut interactor = Interactor::new();
        let target = hit(1, -61, 1, Direction::Up);
        press_packets(&mut interactor, None, Some(&target), false, false, 0.1);
        assert!(continue_packets(&mut interactor, None, false, 0.0).is_empty());
        assert_eq!(interactor.digging(), Some(BlockPos { x: 1, y: -61, z: 1 }));
        assert!(continue_packets(&mut interactor, Some(&target), false, 0.1).is_empty());
        let packets = interactor.release_attack();
        assert_eq!(statuses(&packets), [ACTION_CANCEL_DESTROY]);
        assert_eq!(interactor.digging(), None);
    }

    #[test]
    fn survival_digging_stops_once_progress_reaches_one() {
        let mut interactor = Interactor::new();
        let target = hit(1, -61, 1, Direction::Up);
        let per_tick = 0.25;
        let packets = press_packets(&mut interactor, None, Some(&target), false, false, per_tick);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);
        for tick in 1..4 {
            let packets = continue_packets(&mut interactor, Some(&target), false, per_tick);
            assert_eq!(kinds(&packets), ["swing"], "tick {tick}");
            let (_, progress) = interactor.dig_progress().unwrap();
            assert!((progress - per_tick * tick as f32).abs() < 1e-6);
        }
        let packets = continue_packets(&mut interactor, Some(&target), false, per_tick);
        assert_eq!(kinds(&packets), ["action", "swing"]);
        let InteractionPacket::Action(stop) = packets[0] else {
            panic!("expected an action");
        };
        assert_eq!(stop.status, ACTION_STOP_DESTROY);
        assert_eq!(stop.location, BlockPos { x: 1, y: -61, z: 1 });
        assert_eq!(stop.sequence, 2);
        assert_eq!(interactor.dig_progress(), None);
        assert!(interactor.release_attack().is_empty());
    }

    #[test]
    fn a_block_that_is_still_there_after_the_delay_is_dug_again_without_a_start() {
        // The server refused the break: the same block is under the crosshair again.
        let target = hit(1, -61, 1, Direction::Up);
        let mut interactor = Interactor::new();
        press_packets(&mut interactor, None, Some(&target), false, false, 0.5);
        continue_packets(&mut interactor, Some(&target), false, 0.5);
        let packets = continue_packets(&mut interactor, Some(&target), false, 0.5);
        assert_eq!(statuses(&packets), [ACTION_STOP_DESTROY]);
        for _ in 0..DESTROY_DELAY_TICKS {
            let packets = continue_packets(&mut interactor, Some(&target), false, 0.5);
            assert_eq!(kinds(&packets), ["swing"]);
        }
        // No Start Destroy Block, and the dig is not "destroying", but it adds progress.
        let packets = continue_packets(&mut interactor, Some(&target), false, 0.25);
        assert_eq!(kinds(&packets), ["swing"]);
        assert!(!interactor.is_destroying());
        assert_eq!(interactor.dig_progress().map(|(_, p)| p), Some(0.25));
        // Letting go sends no abort for a dig that was never started.
        assert!(interactor.release_attack().is_empty());
        // A new click starts normally.
        let packets = press_packets(&mut interactor, None, Some(&target), false, false, 0.25);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);
        assert!(interactor.is_destroying());
    }

    #[test]
    fn a_broken_block_swings_through_five_delay_ticks_before_the_next_dig() {
        let target = hit(1, -61, 1, Direction::Up);
        let next = hit(1, -62, 1, Direction::Up);
        let mut survival = Interactor::new();
        press_packets(&mut survival, None, Some(&target), false, false, 0.5);
        continue_packets(&mut survival, Some(&target), false, 0.5);
        let packets = continue_packets(&mut survival, Some(&target), false, 0.5);
        assert_eq!(statuses(&packets), [ACTION_STOP_DESTROY]);
        for left in (0..DESTROY_DELAY_TICKS).rev() {
            assert_eq!(survival.destroy_delay(), left + 1);
            assert_eq!(
                kinds(&continue_packets(&mut survival, Some(&next), false, 0.5)),
                ["swing"]
            );
        }
        assert_eq!(survival.destroy_delay(), 0);
        let packets = continue_packets(&mut survival, Some(&next), false, 0.5);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);
        assert_eq!(interactor_progress(&survival), 0.0);

        let other = hit(2, -61, 1, Direction::Up);
        let mut creative = Interactor::new();
        press_packets(&mut creative, None, Some(&target), false, true, 0.0);
        for _ in 0..DESTROY_DELAY_TICKS {
            assert_eq!(
                kinds(&continue_packets(&mut creative, Some(&other), true, 0.0)),
                ["swing"]
            );
        }
        let packets = continue_packets(&mut creative, Some(&other), true, 0.0);
        assert_eq!(kinds(&packets), ["action", "swing"]);
    }

    fn interactor_progress(interactor: &Interactor) -> f32 {
        interactor
            .dig_progress()
            .map(|(_, progress)| progress)
            .unwrap_or(-1.0)
    }

    #[test]
    fn instant_blocks_only_send_start_and_need_no_delay() {
        let mut interactor = Interactor::new();
        let plant = hit(1, -60, 1, Direction::Up);
        let packets = press_packets(
            &mut interactor,
            None,
            Some(&plant),
            false,
            false,
            f32::INFINITY,
        );
        assert_eq!(kinds(&packets), ["action", "swing"]);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);
        assert_eq!(interactor.digging(), None);
        assert_eq!(interactor.destroy_delay(), 0);
        let next = hit(2, -60, 1, Direction::Up);
        let packets = continue_packets(&mut interactor, Some(&next), false, 1.0);
        assert_eq!(statuses(&packets), [ACTION_START_DESTROY]);
    }

    #[test]
    fn an_unbreakable_block_is_dug_forever() {
        let mut interactor = Interactor::new();
        let bedrock = hit(0, -64, 0, Direction::Up);
        press_packets(&mut interactor, None, Some(&bedrock), false, false, 0.0);
        for _ in 0..1000 {
            let packets = continue_packets(&mut interactor, Some(&bedrock), false, 0.0);
            assert_eq!(kinds(&packets), ["swing"]);
        }
        assert_eq!(
            interactor.dig_progress(),
            Some((BlockPos { x: 0, y: -64, z: 0 }, 0.0))
        );
    }

    #[test]
    fn use_on_a_block_carries_target_face_cursor_and_sequence() {
        let mut interactor = Interactor::new();
        let packets = interactor.press_use(Some(&hit(3, -62, 0, Direction::Up)), 15.0, 60.0);
        let [InteractionPacket::UseItemOn(packet)] = packets[..] else {
            panic!("expected a use-on packet");
        };
        assert_eq!(packet.hand, MAIN_HAND);
        assert_eq!(packet.location, BlockPos { x: 3, y: -62, z: 0 });
        assert_eq!(packet.direction, 1);
        assert_eq!(packet.cursor, [0.5, 1.0, 0.5]);
        assert!(!packet.inside_block);
        assert!(!packet.world_border_hit);
        assert_eq!(packet.sequence, 1);
    }

    #[test]
    fn use_without_a_target_sends_use_item_with_the_look_angles() {
        let mut interactor = Interactor::new();
        let packets = interactor.press_use(None, 15.0, 60.0);
        let [InteractionPacket::UseItem(packet)] = packets[..] else {
            panic!("expected a use packet");
        };
        assert_eq!(packet.hand, MAIN_HAND);
        assert_eq!(packet.yaw, 15.0);
        assert_eq!(packet.pitch, 60.0);
        assert_eq!(packet.sequence, 1);
    }

    #[test]
    fn slot_selection_is_sent_once() {
        let mut interactor = Interactor::new();
        assert!(interactor.select_slot(0).is_none());
        let packet = interactor.select_slot(4).unwrap();
        assert_eq!(packet, InteractionPacket::HeldSlot(SetHeldSlot { slot: 4 }));
        assert!(interactor.select_slot(4).is_none());
        assert!(interactor.select_slot(9).is_none());
        assert!(interactor.select_slot(-1).is_none());
        assert_eq!(interactor.selected_slot(), 4);
        interactor.server_slot(2);
        assert_eq!(interactor.selected_slot(), 2);
        assert!(interactor.select_slot(2).is_none());
        interactor.server_slot(11);
        assert_eq!(interactor.selected_slot(), 2);
    }

    #[test]
    fn attacking_an_entity_sends_interact_then_swing_and_resets_the_charge() {
        let mut interactor = Interactor::new();
        assert_eq!(interactor.attack_strength(0.5), 1.0);
        let target = EntityHit {
            id: 1000,
            distance_sq: 4.0,
            bounds: Aabb::from_feet(0.5, 4.0, 2.5, 0.6, 1.95),
        };
        let packets = press_packets(&mut interactor, Some(target), None, true, false, 0.0);
        assert!(matches!(
            packets[..],
            [
                InteractionPacket::Attack(Interact {
                    target: 1000,
                    kind: InteractKind::Attack,
                    sneaking: true,
                }),
                InteractionPacket::Swing(_)
            ]
        ));
        interactor.tick_attack();
        // Bare hand: 4 attacks a second, a 5 tick period. Traces show 0.3 on the attack tick.
        assert!((interactor.attack_strength(0.5) - 0.3).abs() < 1.0e-6);
    }

    #[test]
    fn a_miss_and_a_held_item_change_reset_the_charge_but_holding_does_not_attack_again() {
        let mut interactor = Interactor::new();
        let packets = press_packets(&mut interactor, None, None, false, false, 0.0);
        assert!(matches!(packets[..], [InteractionPacket::Swing(_)]));
        for _ in 0..5 {
            interactor.tick_attack();
        }
        assert_eq!(interactor.attack_strength(0.5), 1.0);
        assert!(interactor.select_slot(1).is_some());
        interactor.tick_attack();
        interactor.reset_attack();
        assert_eq!(interactor.attack_strength(0.0), 0.0);
        assert!(continue_packets(&mut interactor, None, false, 0.0).is_empty());
    }

    #[test]
    fn the_sword_charge_takes_twelve_and_a_half_ticks() {
        let mut interactor = Interactor::new();
        interactor.set_attack_speed(1.6);
        press_packets(&mut interactor, None, None, false, false, 0.0);
        interactor.tick_attack();
        assert!((interactor.attack_strength(0.5) - 0.12).abs() < 1.0e-6);
    }
}
