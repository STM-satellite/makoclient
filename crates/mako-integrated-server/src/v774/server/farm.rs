//! Use clicks on animals: shears, food, buckets and dyes.

use mako_protocol::v774::entities::serverbound::{Interact, InteractKind};

use super::super::items::{BLOCK_PICKUP_DELAY, ItemDrop};
use super::super::mobs::{ItemUse, MobOutput};
use super::super::session::{Output, Phase};
use super::State;

const SHEARS_DURABILITY: i32 = 238;
const USE_REACH: f64 = 6.0;

impl State {
    /// A use click on a mob with what the player holds. Returns true when it was about a mob.
    pub(super) fn use_on_mob(&mut self, id: u64, interact: &Interact) -> bool {
        let InteractKind::Interact { hand } = interact.kind else {
            return false;
        };
        let Some(mob) = self.mobs.get(interact.target).map(|mob| mob.position) else {
            return false;
        };
        let Some(peer) = self.peers.get_mut(&id) else {
            return true;
        };
        let at = peer.session.position();
        let near = (0..3)
            .map(|axis| (mob[axis] - at[axis]).powi(2))
            .sum::<f64>()
            <= USE_REACH * USE_REACH;
        if peer.session.phase() != Phase::Play || peer.session.vitals().dead || !near {
            return true;
        }
        let Some(item) = peer.session.hand_item_name(hand) else {
            return true;
        };
        let mut out = MobOutput::default();
        let used = self.mobs.use_item(interact.target, &item, &mut out);
        let mut reply = Output::default();
        let spent = match used {
            ItemUse::Nothing => Ok(()),
            ItemUse::Eaten => peer.session.spend_held(hand, &mut reply),
            ItemUse::Wore => peer.session.wear_held(hand, SHEARS_DURABILITY, &mut reply),
            ItemUse::Milked => peer
                .session
                .fill_held(hand, "minecraft:milk_bucket", &mut reply)
                .map(|rest| {
                    if let Some(stack) = rest {
                        out.drops.push(ItemDrop {
                            stack,
                            position: [at[0], at[1] + 0.5, at[2]],
                            velocity: [0.0, 0.1, 0.0],
                            pickup_delay: BLOCK_PICKUP_DELAY,
                        });
                    }
                }),
        };
        if spent.is_ok() {
            for payload in reply.own {
                let _ = peer.tx.send(payload);
            }
        }
        self.apply_mob_output(out);
        true
    }
}
