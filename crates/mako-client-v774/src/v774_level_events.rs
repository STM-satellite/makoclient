//! Level Event packets: the sounds and the smoke, flames and bursts that come
//! with dispensers, anvils, portals, spawners and the like.
//! Block breaking (2001) and records (1010, 1011) are handled by their owners.

use mako_audio::Category;
use mako_particles::Rng;

use crate::v774_sounds::Sounds;

const DELAY_NEAR_SQUARED: f64 = 100.0;
const GLOBAL_DISTANCE: f64 = 2.0;
const EVENT_PORTAL_TRAVEL: i32 = 1032;
const PORTAL_VOLUME: f32 = 0.25;
const MAX_DELAYED: usize = 64;

/// How an event rolls its pitch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pitch {
    Fixed(f32),
    /// Triangular spread around 1 (0.8 to 1.2).
    Spread,
    /// Uniform between 0.9 and 1.0.
    Low,
    /// High fizz of fire and lava meeting water.
    Fizz,
    Splash,
    Wind,
    Growl,
    Gateway,
    Shriek,
}

impl Pitch {
    pub fn roll(self, rng: &mut Rng) -> f32 {
        let mut unit = || rng.unit() as f32;
        match self {
            Self::Fixed(pitch) => pitch,
            Self::Spread => (unit() - unit()) * 0.2 + 1.0,
            Self::Low => unit() * 0.1 + 0.9,
            Self::Fizz => 2.6 + (unit() - unit()) * 0.8,
            Self::Splash => 1.6 + (unit() - unit()) * 0.4,
            Self::Wind => 0.4 / (unit() * 0.4 + 0.8),
            Self::Growl => 0.8 + unit() * 0.3,
            Self::Gateway => (1.0 + (unit() - unit()) * 0.2) * 0.7,
            Self::Shriek => 0.6 + unit() * 0.4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventSound {
    pub event: &'static str,
    pub category: Category,
    pub volume: f32,
    pub pitch: Pitch,
    pub delayed: bool,
}

const fn quick(
    event: &'static str,
    category: Category,
    volume: f32,
    pitch: Pitch,
) -> Option<EventSound> {
    Some(EventSound {
        event,
        category,
        volume,
        pitch,
        delayed: false,
    })
}

const fn slow(event: &'static str, volume: f32) -> Option<EventSound> {
    Some(EventSound {
        event,
        category: Category::Block,
        volume,
        pitch: Pitch::Spread,
        delayed: true,
    })
}

/// The sound of a level event; `None` for events without one and for the
/// ids that do not exist for the client.
pub fn sound(id: i32, data: i32) -> Option<EventSound> {
    use Category::{Block, Hostile, Neutral};
    use Pitch::{Fixed, Low, Spread};
    match id {
        1000 => quick("block.dispenser.dispense", Block, 1.0, Fixed(1.0)),
        1001 => quick("block.dispenser.fail", Block, 1.0, Fixed(1.2)),
        1002 => quick("block.dispenser.launch", Block, 1.0, Fixed(1.2)),
        1004 => quick("entity.firework_rocket.shoot", Neutral, 1.0, Fixed(1.2)),
        1009 if data == 0 => quick("block.fire.extinguish", Block, 0.5, Pitch::Fizz),
        1009 => quick("entity.generic.extinguish_fire", Block, 0.7, Pitch::Splash),
        1015 => quick("entity.ghast.warn", Hostile, 10.0, Spread),
        1016 => quick("entity.ghast.shoot", Hostile, 10.0, Spread),
        1017 => quick("entity.ender_dragon.shoot", Hostile, 10.0, Spread),
        1018 => quick("entity.blaze.shoot", Hostile, 2.0, Spread),
        1019 => quick("entity.zombie.attack_wooden_door", Hostile, 2.0, Spread),
        1020 => quick("entity.zombie.attack_iron_door", Hostile, 2.0, Spread),
        1021 => quick("entity.zombie.break_wooden_door", Hostile, 2.0, Spread),
        1022 => quick("entity.wither.break_block", Hostile, 2.0, Spread),
        1024 => quick("entity.wither.shoot", Hostile, 2.0, Spread),
        1025 => quick("entity.bat.takeoff", Neutral, 0.05, Spread),
        1026 => quick("entity.zombie.infect", Hostile, 2.0, Spread),
        1027 => quick("entity.zombie_villager.converted", Hostile, 2.0, Spread),
        1029 => quick("block.anvil.destroy", Block, 1.0, Low),
        1030 => quick("block.anvil.use", Block, 1.0, Low),
        1031 => quick("block.anvil.land", Block, 0.3, Low),
        1033 => quick("block.chorus_flower.grow", Block, 1.0, Fixed(1.0)),
        1034 => quick("block.chorus_flower.death", Block, 1.0, Fixed(1.0)),
        1035 => quick("block.brewing_stand.brew", Block, 1.0, Fixed(1.0)),
        1039 => quick("entity.phantom.bite", Hostile, 0.3, Low),
        1040 => quick("entity.zombie.converted_to_drowned", Hostile, 2.0, Spread),
        1041 => quick("entity.husk.converted_to_zombie", Hostile, 2.0, Spread),
        1042 => quick("block.grindstone.use", Block, 1.0, Low),
        1043 => quick("item.book.page_turn", Block, 1.0, Low),
        1044 => quick("block.smithing_table.use", Block, 1.0, Low),
        1045 => quick("block.pointed_dripstone.land", Block, 2.0, Low),
        1046 => quick(
            "block.pointed_dripstone.drip_lava_into_cauldron",
            Block,
            2.0,
            Low,
        ),
        1047 => quick(
            "block.pointed_dripstone.drip_water_into_cauldron",
            Block,
            2.0,
            Low,
        ),
        1048 => quick("entity.skeleton.converted_to_stray", Hostile, 2.0, Spread),
        1049 => quick("block.crafter.craft", Block, 1.0, Fixed(1.0)),
        1050 => quick("block.crafter.fail", Block, 1.0, Fixed(1.0)),
        1051 => quick("entity.wind_charge.throw", Block, 0.5, Pitch::Wind),
        1500 if data > 0 => quick("block.composter.fill_success", Block, 1.0, Fixed(1.0)),
        1500 => quick("block.composter.fill", Block, 1.0, Fixed(1.0)),
        1501 => quick("block.lava.extinguish", Block, 0.5, Pitch::Fizz),
        1502 => quick("block.redstone_torch.burnout", Block, 0.5, Pitch::Fizz),
        1503 => quick("block.end_portal_frame.fill", Block, 1.0, Fixed(1.0)),
        1505 => quick("item.bone_meal.use", Block, 1.0, Fixed(1.0)),
        2002 | 2007 => quick("entity.splash_potion.break", Neutral, 1.0, Low),
        2006 if data == 1 => quick("entity.dragon_fireball.explode", Hostile, 1.0, Low),
        3000 => quick("block.end_gateway.spawn", Block, 10.0, Pitch::Gateway),
        3001 => quick("entity.ender_dragon.growl", Hostile, 64.0, Pitch::Growl),
        3003 => quick("item.honeycomb.wax_on", Block, 1.0, Fixed(1.0)),
        3007 => quick("block.sculk_shrieker.shriek", Block, 2.0, Pitch::Shriek),
        3012 => slow("block.trial_spawner.spawn_mob", 1.0),
        3013 | 3019 => slow("block.trial_spawner.detect_player", 1.0),
        3014 => slow("block.trial_spawner.eject_item", 1.0),
        3015 => slow("block.vault.activate", 1.0),
        3016 => slow("block.vault.deactivate", 1.0),
        3018 => slow("block.cobweb.place", 1.0),
        3020 => slow(
            "block.trial_spawner.ominous_activate",
            if data == 0 { 0.3 } else { 1.0 },
        ),
        3021 => slow("block.trial_spawner.spawn_item", 1.0),
        _ => None,
    }
}

/// The sound of a global event, played near the listener.
pub fn global_sound(id: i32) -> Option<EventSound> {
    match id {
        1023 => quick(
            "entity.wither.spawn",
            Category::Hostile,
            1.0,
            Pitch::Fixed(1.0),
        ),
        1028 => quick(
            "entity.ender_dragon.death",
            Category::Hostile,
            5.0,
            Pitch::Fixed(1.0),
        ),
        1038 => quick(
            "block.end_portal.spawn",
            Category::Hostile,
            1.0,
            Pitch::Fixed(1.0),
        ),
        _ => None,
    }
}

/// The particle types the world can draw for these events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dust {
    Smoke,
    LargeSmoke,
    Flame,
    Poof,
    Cloud,
    Explosion,
    ExplosionEmitter,
}

type Emit<'a> = &'a mut dyn FnMut(Dust, [f64; 3], [f64; 3]);

const FACES: [[f64; 3]; 6] = [
    [0.0, -1.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, -1.0],
    [0.0, 0.0, 1.0],
    [-1.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
];

/// The particles of a level event at block `at`.
pub fn particles(id: i32, data: i32, at: [i32; 3], rng: &mut Rng, emit: Emit<'_>) {
    let [x, y, z] = at.map(f64::from);
    let centre = [x + 0.5, y + 0.5, z + 0.5];
    match id {
        1501 => {
            for _ in 0..8 {
                emit(
                    Dust::LargeSmoke,
                    [x + rng.unit(), y + 1.2, z + rng.unit()],
                    [0.0; 3],
                );
            }
        }
        1502 => {
            for _ in 0..5 {
                let pos = [0, 1, 2].map(|axis| at[axis] as f64 + rng.unit() * 0.6 + 0.2);
                emit(Dust::Smoke, pos, [0.0; 3]);
            }
        }
        1503 => {
            for _ in 0..16 {
                let pos = [
                    x + (5.0 + rng.unit() * 6.0) / 16.0,
                    y + 0.8125,
                    z + (5.0 + rng.unit() * 6.0) / 16.0,
                ];
                emit(Dust::Smoke, pos, [0.0; 3]);
            }
        }
        2000 => {
            let normal = FACES[usize::try_from(data).unwrap_or(0).min(5)];
            for _ in 0..10 {
                let speed = rng.unit() * 0.2 + 0.01;
                let mut pos = centre;
                let mut velocity = [0.0; 3];
                for axis in 0..3 {
                    // Recorded: x spreads on the north and south faces, y on the top and bottom,
                    // z on the west and east ones.
                    let jitter = if normal[[2, 1, 0][axis]] == 0.0 {
                        0.0
                    } else {
                        (rng.unit() - 0.5) * 0.5
                    };
                    pos[axis] += normal[axis] * 0.61 + jitter;
                    velocity[axis] = normal[axis] * speed + rng.gaussian() * 0.01;
                }
                emit(Dust::Smoke, pos, velocity);
            }
        }
        2004 => {
            for _ in 0..20 {
                let pos = centre.map(|v| v + (rng.unit() - 0.5) * 2.0);
                emit(Dust::Smoke, pos, [0.0; 3]);
                emit(Dust::Flame, pos, [0.0; 3]);
            }
        }
        2008 => emit(Dust::Explosion, centre, [1.0, 0.0, 0.0]),
        2009 => {
            for _ in 0..8 {
                emit(
                    Dust::Cloud,
                    [x + rng.unit(), y + 1.2, z + rng.unit()],
                    [0.0; 3],
                );
            }
        }
        3000 => emit(Dust::ExplosionEmitter, centre, [0.0; 3]),
        3018 => {
            for _ in 0..10 {
                let pos = [x + rng.unit(), y + rng.unit(), z + rng.unit()];
                let velocity = [0, 1, 2].map(|_| rng.gaussian() * 0.02);
                emit(Dust::Poof, pos, velocity);
            }
        }
        _ => {}
    }
}

#[derive(Debug, Clone, Copy)]
struct Delayed {
    ticks: u32,
    sound: EventSound,
    pitch: f32,
    at: [f64; 3],
}

pub struct LevelEvents {
    rng: Rng,
    delayed: Vec<Delayed>,
}

/// Ticks before a delayed sound starts: a sound farther than ten blocks from
/// the camera is late by half a tick per block.
pub fn delay_ticks(distance_squared: f64) -> u32 {
    if distance_squared > DELAY_NEAR_SQUARED {
        (distance_squared.sqrt() / 2.0) as u32
    } else {
        0
    }
}

/// Where a global event is heard: two blocks from the camera toward the event.
pub fn global_position(camera: [f64; 3], event: [f64; 3]) -> [f64; 3] {
    let d = [0, 1, 2].map(|axis| event[axis] - camera[axis]);
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if length < 1e-9 {
        return camera;
    }
    [0, 1, 2].map(|axis| camera[axis] + d[axis] / length * GLOBAL_DISTANCE)
}

impl LevelEvents {
    pub fn new(seed: u64) -> Self {
        Self {
            rng: Rng::new(seed),
            delayed: Vec::with_capacity(MAX_DELAYED),
        }
    }

    pub fn clear(&mut self) {
        self.delayed.clear();
    }

    /// Handles a level event at block `at` seen from `camera` (`None` before
    /// the first position). `block_is_vault` tells whether a vault stands there.
    #[allow(clippy::too_many_arguments)]
    pub fn handle(
        &mut self,
        id: i32,
        data: i32,
        at: [i32; 3],
        global: bool,
        camera: Option<[f64; 3]>,
        block_is_vault: bool,
        sounds: &Sounds,
        emit: Emit<'_>,
    ) {
        let centre = at.map(|v| f64::from(v) + 0.5);
        if global {
            let (Some(camera), Some(sound)) = (camera, global_sound(id)) else {
                return;
            };
            let pitch = sound.pitch.roll(&mut self.rng);
            let place = global_position(camera, centre);
            sounds.play_event(
                sound.event,
                Some(place),
                sound.volume,
                pitch,
                sound.category,
            );
            return;
        }
        if id == EVENT_PORTAL_TRAVEL {
            let pitch = self.rng.unit() as f32 * 0.4 + 0.8;
            sounds.play_event(
                "block.portal.travel",
                None,
                PORTAL_VOLUME,
                pitch,
                Category::Ambient,
            );
            return;
        }
        particles(id, data, at, &mut self.rng, emit);
        let Some(sound) = sound(id, data) else {
            return;
        };
        if id == 3015 && !block_is_vault {
            return;
        }
        let pitch = sound.pitch.roll(&mut self.rng);
        let wait = match (sound.delayed, camera) {
            (true, Some(camera)) => {
                let d = [0, 1, 2].map(|axis| centre[axis] - camera[axis]);
                delay_ticks(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
            }
            _ => 0,
        };
        if wait == 0 || self.delayed.len() >= MAX_DELAYED {
            sounds.play_event(
                sound.event,
                Some(centre),
                sound.volume,
                pitch,
                sound.category,
            );
        } else {
            self.delayed.push(Delayed {
                ticks: wait,
                sound,
                pitch,
                at: centre,
            });
        }
    }

    /// One game tick: starts the sounds whose wait is over.
    pub fn tick(&mut self, sounds: &Sounds) {
        self.delayed.retain_mut(|item| {
            item.ticks -= 1;
            if item.ticks > 0 {
                return true;
            }
            let sound = item.sound;
            sounds.play_event(
                sound.event,
                Some(item.at),
                sound.volume,
                item.pitch,
                sound.category,
            );
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(id: i32, data: i32) -> Vec<(Dust, [f64; 3], [f64; 3])> {
        let mut out = Vec::new();
        particles(
            id,
            data,
            [10, 64, -5],
            &mut Rng::new(3),
            &mut |kind, p, v| {
                out.push((kind, p, v));
            },
        );
        out
    }

    #[test]
    fn sound_events_follow_the_table() {
        let dispense = sound(1000, 0).unwrap();
        assert_eq!(dispense.event, "block.dispenser.dispense");
        assert_eq!(dispense.pitch, Pitch::Fixed(1.0));
        assert_eq!(sound(1001, 0).unwrap().pitch, Pitch::Fixed(1.2));
        assert_eq!(sound(1016, 0).unwrap().volume, 10.0);
        assert_eq!(sound(1009, 0).unwrap().event, "block.fire.extinguish");
        assert_eq!(
            sound(1009, 1).unwrap().event,
            "entity.generic.extinguish_fire"
        );
        assert_eq!(
            sound(1500, 3).unwrap().event,
            "block.composter.fill_success"
        );
        assert_eq!(sound(1500, 0).unwrap().event, "block.composter.fill");
        assert_eq!(sound(3000, 0).unwrap().volume, 10.0);
        assert_eq!(sound(3020, 0).unwrap().volume, 0.3);
        assert_eq!(sound(3020, 1).unwrap().volume, 1.0);
        assert!(sound(3012, 0).unwrap().delayed);
        assert!(!sound(1000, 0).unwrap().delayed);
        assert!(sound(2006, 0).is_none());
        assert!(sound(2006, 1).is_some());
    }

    #[test]
    fn removed_and_unknown_ids_do_nothing() {
        for id in [
            1003, 1005, 1006, 1007, 1008, 1012, 1013, 1014, 1036, 1037, 1010, 1011, 1023, 1028,
            1038, 1032, 4000, -1,
        ] {
            assert!(sound(id, 0).is_none(), "{id}");
        }
        assert!(global_sound(1023).is_some());
        assert!(global_sound(1038).is_some());
        assert_eq!(global_sound(1028).unwrap().volume, 5.0);
        assert!(global_sound(1000).is_none());
    }

    #[test]
    fn pitch_rolls_stay_in_range() {
        let mut rng = Rng::new(9);
        for _ in 0..500 {
            assert!((0.8..=1.2).contains(&Pitch::Spread.roll(&mut rng)));
            assert!((0.9..=1.0).contains(&Pitch::Low.roll(&mut rng)));
            assert!((1.8..=3.4).contains(&Pitch::Fizz.roll(&mut rng)));
            assert!((1.2..=2.0).contains(&Pitch::Splash.roll(&mut rng)));
            assert!((0.33..=0.5001).contains(&Pitch::Wind.roll(&mut rng)));
            assert!((0.8..=1.1).contains(&Pitch::Growl.roll(&mut rng)));
            assert!((0.6..=1.0).contains(&Pitch::Shriek.roll(&mut rng)));
        }
    }

    #[test]
    fn a_sound_is_late_only_past_ten_blocks() {
        assert_eq!(delay_ticks(100.0), 0);
        assert_eq!(delay_ticks(40.0 * 40.0), 20);
        assert_eq!(delay_ticks(0.0), 0);
    }

    #[test]
    fn a_global_event_is_heard_two_blocks_toward_it() {
        let place = global_position([0.0, 64.0, 0.0], [300.0, 64.0, 0.0]);
        assert!((place[0] - 2.0).abs() < 1e-9 && place[1] == 64.0 && place[2] == 0.0);
        assert_eq!(
            global_position([1.0, 2.0, 3.0], [1.0, 2.0, 3.0]),
            [1.0, 2.0, 3.0]
        );
    }

    #[test]
    fn counts_of_the_particle_bursts() {
        assert_eq!(collect(1501, 0).len(), 8);
        assert_eq!(collect(1502, 0).len(), 5);
        assert_eq!(collect(1503, 0).len(), 16);
        assert_eq!(collect(2000, 1).len(), 10);
        assert!(collect(2010, 1).is_empty());
        assert_eq!(collect(2004, 0).len(), 40);
        assert_eq!(collect(2008, 0).len(), 1);
        assert_eq!(collect(2009, 0).len(), 8);
        assert_eq!(collect(3000, 0)[0].0, Dust::ExplosionEmitter);
        assert_eq!(collect(3018, 0).len(), 10);
        assert!(collect(1000, 0).is_empty());
    }

    #[test]
    fn dispenser_smoke_leaves_through_the_chosen_face() {
        for (face, axis, sign) in [(0, 1, -1.0), (1, 1, 1.0), (2, 2, -1.0), (5, 0, 1.0)] {
            for (_, pos, velocity) in collect(2000, face) {
                let centre = [10.5, 64.5, -4.5][axis];
                assert!((pos[axis] - centre) * sign > 0.3, "{face} {pos:?}");
                assert!(velocity[axis] * sign > -0.05, "{face} {velocity:?}");
            }
        }
    }

    #[test]
    fn the_end_portal_frame_smoke_sits_on_the_eye() {
        for (_, pos, _) in collect(1503, 0) {
            assert!((pos[1] - 64.8125).abs() < 1e-9);
            assert!((10.0 + 5.0 / 16.0..=10.0 + 11.0 / 16.0).contains(&pos[0]));
        }
    }
}
