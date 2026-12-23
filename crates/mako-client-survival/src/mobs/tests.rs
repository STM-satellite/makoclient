use mako_integrated_server::{SavedMob, SavedMobs};
use mako_physics::Player;
use mako_world::inventory::ARMOR_START;
use mako_world::{BlockState, EntityKind, ItemStack, World};

use super::testing::{FLOOR, flat};
use super::walk::{Ahead, Body, Drive, Shape, probe, steer, step};
use super::*;
use crate::survival::Mode;

const NIGHT: u64 = 18_000;
const NOON: u64 = 6_000;

struct Rig {
    world: World,
    player: Player,
    survival: Survival,
    mobs: Mobs,
    changed: Vec<[i32; 3]>,
}

impl Rig {
    fn new(world: World, time: u64) -> Self {
        Self::with_mode(world, time, Mode::Survival)
    }

    fn with_mode(world: World, time: u64, mode: Mode) -> Self {
        Self {
            world,
            player: Player::new(8.5, 64.0, 8.5, 0.0, 0.0),
            survival: Survival::new(mode, [8.5, 64.0, 8.5], Some(time)),
            mobs: Mobs::seeded(Rng::new(42)),
            changed: Vec::new(),
        }
    }

    fn run(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.mobs.tick(
                &mut self.world,
                &mut self.player,
                &mut self.survival,
                &mut self.changed,
            );
        }
    }

    fn add(&mut self, species: Species, x: f64, y: f64, z: f64) -> i32 {
        self.mobs.add(species, [x, y, z]).expect("room for a mob")
    }

    fn mob(&self, id: i32) -> &Mob {
        self.mobs.list.iter().find(|m| m.id == id).expect("mob")
    }

    fn health(&self) -> f32 {
        self.survival.vitals().health()
    }

    fn items(&self) -> Vec<u16> {
        let mut found: Vec<_> = self
            .world
            .entities
            .iter()
            .filter_map(|(_, e)| match e.kind {
                EntityKind::Object { kind: 2, .. } => {
                    e.equipment[SLOT_HELD].as_ref().map(|w| w.item)
                }
                _ => None,
            })
            .collect();
        found.sort_unstable();
        found
    }
}

fn stone_ground() -> World {
    let mut world = flat(0);
    for x in 0..16 {
        for z in 0..16 {
            for y in 40..FLOOR {
                world.set_block(x, y, z, BlockState::new(1, 0));
            }
        }
    }
    world
}

#[test]
fn a_step_of_one_block_is_climbed_and_a_wall_of_two_is_not() {
    let mut world = flat(0);
    for x in 10..16 {
        for z in 0..16 {
            world.set_block(x, 64, z, BlockState::new(1, 0));
        }
    }
    let shape = Shape {
        half: 0.45,
        height: 0.9,
    };
    let mut body = Body {
        pos: [6.5, 64.0, 8.5],
        on_ground: true,
        ..Body::default()
    };
    let mut scratch = Vec::new();
    for _ in 0..80 {
        let heading = steer(&world, body.pos, [13.5, 65.0, 8.5], 0.12, 0.9, 3, false);
        let drive = Drive {
            push: heading.push,
            jump: heading.jump,
            ..Drive::default()
        };
        step(&world, &mut scratch, shape, &mut body, drive);
    }
    assert!(body.pos[0] > 12.5, "{:?}", body.pos);
    assert!((body.pos[1] - 65.0).abs() < 0.01);

    for x in 10..16 {
        for z in 0..16 {
            world.set_block(x, 65, z, BlockState::new(1, 0));
        }
    }
    assert_eq!(
        probe(&world, [9.5, 64.0, 8.5], [1.0, 0.0], 0.9, 3, false),
        Ahead::Blocked
    );
}

#[test]
fn walking_refuses_cliffs_over_three_and_water() {
    let mut world = flat(0);
    for x in 0..8 {
        for z in 0..16 {
            for y in 64..70 {
                world.set_block(x, y, z, BlockState::new(1, 0));
            }
        }
    }
    let edge = [7.5, 70.0, 8.5];
    assert_eq!(
        probe(&world, edge, [1.0, 0.0], 0.9, 3, false),
        Ahead::Blocked
    );
    assert_eq!(probe(&world, edge, [-1.0, 0.0], 0.9, 3, false), Ahead::Walk);
    world.set_block(8, 67, 8, BlockState::new(1, 0));
    assert_eq!(probe(&world, edge, [1.0, 0.0], 0.9, 3, false), Ahead::Walk);

    let mut pond = flat(0);
    for x in 8..12 {
        for z in 0..16 {
            pond.set_block(x, FLOOR, z, BlockState::new(9, 0));
        }
    }
    let shore = [7.5, 64.0, 8.5];
    assert_eq!(
        probe(&pond, shore, [1.0, 0.0], 0.9, 3, false),
        Ahead::Blocked
    );
    assert_eq!(probe(&pond, shore, [1.0, 0.0], 0.9, 3, true), Ahead::Walk);
    let mut lava = flat(0);
    lava.set_block(8, FLOOR, 8, BlockState::new(11, 0));
    assert_eq!(
        probe(&lava, shore, [1.0, 0.0], 0.9, 3, true),
        Ahead::Blocked
    );
}

#[test]
fn a_pig_wanders_around_on_its_own_but_stays_on_dry_ground() {
    let mut world = flat(0);
    for x in 9..13 {
        for z in 4..10 {
            world.set_block(x, FLOOR, z, BlockState::new(9, 0));
        }
    }
    let mut rig = Rig::new(world, NOON);
    let id = rig.add(Species::Pig, 5.5, 64.0, 7.5);
    let start = rig.mob(id).body.pos;
    let mut farthest: f64 = 0.0;
    for _ in 0..3000 {
        rig.run(1);
        let body = &rig.mob(id).body;
        let pos = body.pos;
        assert!(!body.in_water, "the pig walked into the pond at {pos:?}");
        assert!((pos[1] - 64.0).abs() < 0.2);
        farthest = farthest.max((pos[0] - start[0]).hypot(pos[2] - start[2]));
    }
    assert!(farthest > 3.0, "the pig never went anywhere: {farthest}");
}

#[test]
fn a_pig_on_a_platform_never_walks_off_a_high_edge() {
    let mut world = flat(0);
    for x in 5..12 {
        for z in 5..12 {
            for y in 64..70 {
                world.set_block(x, y, z, BlockState::new(1, 0));
            }
        }
    }
    let mut rig = Rig::new(world, NOON);
    let id = rig.add(Species::Pig, 8.5, 70.0, 8.5);
    for _ in 0..4000 {
        rig.run(1);
        let pos = rig.mob(id).body.pos;
        assert!(pos[1] > 69.9, "fell off: {pos:?}");
    }
}

#[test]
fn a_hit_pig_runs_away_from_the_attacker() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Pig, 8.5, 64.0, 8.5);
    rig.run(2);
    assert!(rig.mobs.attack(id, 1.0, [6.5, 64.0, 8.5], 0.0, false));
    rig.run(40);
    let pos = rig.mob(id).body.pos;
    assert!(pos[0] > 11.0, "{pos:?}");
}

#[test]
fn a_zombie_chases_the_player_and_hits_for_three() {
    let mut rig = Rig::new(flat(0), NIGHT);
    let id = rig.add(Species::Zombie, 1.5, 64.0, 8.5);
    let mut first = None;
    for _ in 0..200 {
        rig.run(1);
        if first.is_none() && rig.health() < 20.0 {
            first = Some(rig.health());
        }
    }
    assert_eq!(first, Some(17.0));
    let pos = rig.mob(id).body.pos;
    assert!((pos[0] - 8.5).hypot(pos[2] - 8.5) < 2.0);
    assert!(rig.player.motion_x != 0.0 || rig.player.motion_z != 0.0 || rig.health() < 17.0);
}

#[test]
fn armour_softens_a_zombie_hit() {
    let mut rig = Rig::new(flat(0), NIGHT);
    rig.world
        .inventory
        .set_slot(ARMOR_START, Some(ItemStack::new(307, 1, 0)));
    rig.add(Species::Zombie, 5.5, 64.0, 8.5);
    for _ in 0..200 {
        rig.run(1);
        if rig.health() < 20.0 {
            break;
        }
    }
    assert!((rig.health() - 17.72).abs() < 0.01, "{}", rig.health());
}

#[test]
fn hostiles_ignore_creative_players() {
    let mut rig = Rig::with_mode(flat(0), NIGHT, Mode::Creative);
    rig.add(Species::Zombie, 5.5, 64.0, 8.5);
    rig.run(200);
    assert_eq!(rig.health(), 20.0);
}

#[test]
fn a_zombie_does_not_see_through_walls_but_a_skeleton_shoots_in_the_open() {
    let mut walled = flat(0);
    for z in 0..16 {
        for y in 64..68 {
            walled.set_block(5, y, z, BlockState::new(1, 0));
        }
    }
    let mut rig = Rig::new(walled, NIGHT);
    let id = rig.add(Species::Zombie, 1.5, 64.0, 8.5);
    rig.run(20);
    assert!(!rig.mob(id).aware);

    let mut rig = Rig::new(flat(0), NIGHT);
    rig.add(Species::Skeleton, 1.5, 64.0, 8.5);
    let mut shot = false;
    for _ in 0..400 {
        rig.run(1);
        shot |= !rig.mobs.arrows.is_empty();
    }
    assert!(shot);
    assert!(rig.health() < 20.0, "no arrow hit in 400 ticks");
}

#[test]
fn an_arrow_hurts_for_the_wiki_amount_and_expires() {
    let mut rig = Rig::new(flat(0), NIGHT);
    rig.mobs
        .shoot(&mut rig.world, 7, [1.5, 65.64, 8.5], [8.5, 64.6, 8.5]);
    assert_eq!(rig.mobs.arrows.len(), 1);
    rig.run(60);
    assert!(rig.mobs.arrows.is_empty());
    let lost = 20.0 - rig.health();
    assert!((2.0..=4.0).contains(&lost), "{lost}");
}

fn loose_arrow(rig: &mut Rig, from: [f64; 3], velocity: [i16; 3]) -> i32 {
    let id = 9;
    let shot = Projectile::spawn(OBJECT_ARROW, from, 0.0, 0.0, Some(velocity)).expect("an arrow");
    let entity = Entity::new(
        EntityKind::Object {
            kind: OBJECT_ARROW,
            data: 7,
        },
        fixed(from),
        0,
        0,
    );
    assert!(rig.world.entities.spawn(id, entity));
    rig.mobs.arrows.push(Arrow {
        id,
        shot,
        age: 0,
        stuck: 0,
    });
    id
}

fn heard(rig: &mut Rig) -> Vec<&'static str> {
    rig.mobs.drain_sounds().map(|sound| sound.event).collect()
}

#[test]
fn an_arrow_hits_what_it_passes_through_between_two_ticks() {
    let mut rig = Rig::new(flat(0), NIGHT);
    rig.mobs.set_spawning(false);
    let id = loose_arrow(&mut rig, [7.8, 65.0, 8.5], [12_800, 0, 0]);
    rig.run(1);
    assert_eq!(rig.health(), 16.0);
    assert!(rig.world.entities.get(id).is_none());
    assert_eq!(heard(&mut rig), [BOW_HIT_SOUND]);
}

#[test]
fn a_mob_in_the_way_takes_the_arrow() {
    let mut rig = Rig::new(flat(0), NIGHT);
    rig.mobs.set_spawning(false);
    let cow = rig.add(Species::Cow, 5.5, 64.0, 8.5);
    let id = loose_arrow(&mut rig, [3.5, 64.8, 8.5], [12_800, 0, 0]);
    rig.run(2);
    assert_eq!(rig.mob(cow).health, Species::Cow.max_health() - 4.0);
    assert!(rig.world.entities.get(id).is_none());
    assert_eq!(rig.health(), 20.0);
}

#[test]
fn a_stuck_arrow_stays_for_a_minute() {
    let mut rig = Rig::new(flat(0), NIGHT);
    rig.mobs.set_spawning(false);
    let id = loose_arrow(&mut rig, [2.5, 64.5, 2.5], [0, -8000, 0]);
    rig.run(1);
    assert_eq!(heard(&mut rig), [BOW_HIT_SOUND]);
    rig.run(ARROW_STUCK_TICKS - 2);
    assert!(rig.world.entities.get(id).is_some());
    rig.run(1);
    assert!(rig.world.entities.get(id).is_none());
    assert!(rig.mobs.arrows.is_empty());
}

#[test]
fn an_arrow_leaving_the_loaded_world_is_removed() {
    let mut rig = Rig::new(flat(0), NIGHT);
    rig.mobs.set_spawning(false);
    let id = loose_arrow(&mut rig, [15.5, 70.0, 2.5], [12_800, 0, 0]);
    rig.run(2);
    assert!(rig.world.entities.get(id).is_none());
}

#[test]
fn a_creeper_closes_in_fuses_and_blows_a_crater() {
    let mut rig = Rig::new(stone_ground(), NIGHT);
    let id = rig.add(Species::Creeper, 3.5, 64.0, 8.5);
    let mut fused = false;
    for _ in 0..200 {
        rig.run(1);
        fused |= rig.mobs.list.iter().any(|m| m.id == id && m.fuse > 0);
        if rig.mobs.list.iter().all(|m| m.id != id) {
            break;
        }
    }
    assert!(fused);
    assert!(rig.mobs.list.iter().all(|m| m.id != id));
    assert!(rig.world.entities.get(id).is_none());
    assert!(rig.health() < 20.0);
    assert!(!rig.changed.is_empty());
    let centre = rig.changed.iter().fold([0.0; 3], |mut sum, cell| {
        for axis in 0..3 {
            sum[axis] += f64::from(cell[axis]) / rig.changed.len() as f64;
        }
        sum
    });
    let radius = rig
        .changed
        .iter()
        .map(|cell| {
            (0..3)
                .map(|axis| (f64::from(cell[axis]) - centre[axis]).powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .fold(0.0, f64::max);
    assert!((2.0..=5.5).contains(&radius), "{radius}");
    for [x, y, z] in &rig.changed {
        assert!(rig.world.block(*x, *y, *z).is_air());
    }
    assert!(!rig.items().is_empty(), "a third of the stone should drop");
    assert!(!rig.world.take_edited_columns().is_empty());
}

#[test]
fn a_creeper_that_is_left_behind_calms_down() {
    let mut rig = Rig::new(flat(0), NIGHT);
    let id = rig.add(Species::Creeper, 6.5, 64.0, 8.5);
    rig.run(12);
    assert!(rig.mob(id).fuse > 0);
    rig.player.x = 100.5;
    rig.run(40);
    assert_eq!(rig.mob(id).fuse, 0);
}

#[test]
fn a_spider_climbs_a_wall_it_runs_into() {
    let mut world = flat(0);
    for y in 64..70 {
        for z in 0..16 {
            world.set_block(6, y, z, BlockState::new(1, 0));
        }
    }
    let shape = Shape {
        half: 0.7,
        height: 0.9,
    };
    let mut body = Body {
        pos: [4.5, 64.0, 8.5],
        on_ground: true,
        ..Body::default()
    };
    let mut scratch = Vec::new();
    for _ in 0..40 {
        let drive = Drive {
            push: [0.2, 0.0],
            climb: true,
            ..Drive::default()
        };
        step(&world, &mut scratch, shape, &mut body, drive);
    }
    assert!(body.pos[1] > 67.0, "{:?}", body.pos);
}

#[test]
fn a_spider_leaves_the_player_alone_in_daylight_until_hit() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Spider, 3.5, 64.0, 8.5);
    rig.run(100);
    assert_eq!(rig.health(), 20.0);
    assert!(!rig.mob(id).aware);
    assert!(rig.mobs.attack(id, 1.0, [8.5, 64.0, 8.5], 0.0, false));
    assert!(rig.mob(id).provoked);
}

#[test]
fn a_spider_attacks_at_night() {
    let mut rig = Rig::new(flat(0), NIGHT);
    rig.add(Species::Spider, 3.5, 64.0, 8.5);
    rig.run(150);
    assert!(rig.health() <= 18.0);
}

#[test]
fn zombies_burn_in_the_sun_but_not_under_a_roof() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Zombie, 2.5, 64.0, 2.5);
    rig.run(120);
    assert!(rig.mob(id).burning > 0);
    assert!(rig.mob(id).health < 20.0);
    let entity = rig.world.entities.get(id).expect("entity");
    assert!(entity.is_burning());

    let mut roofed = flat(0);
    for x in 0..16 {
        for z in 0..16 {
            roofed.set_block(x, 70, z, BlockState::new(1, 0));
        }
    }
    roofed.compute_light();
    let mut rig = Rig::new(roofed, NOON);
    let id = rig.add(Species::Zombie, 2.5, 64.0, 2.5);
    rig.run(300);
    assert_eq!(rig.mob(id).health, 20.0);
}

#[test]
fn a_burning_zombie_dies_in_the_end_and_its_body_is_cleared_away() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Zombie, 2.5, 64.0, 2.5);
    rig.player.x = 15.0;
    rig.run(700);
    assert!(rig.mobs.list.iter().all(|m| m.id != id));
    assert!(rig.world.entities.get(id).is_none());
}

#[test]
fn hostiles_spawn_in_the_dark_up_to_the_cap_and_never_near_the_player() {
    let mut rig = Rig::new(flat(3), NIGHT);
    rig.player.x = 8.5;
    for _ in 0..600 {
        rig.run(1);
        for mob in &rig.mobs.list {
            if mob.age == 1 {
                let d = distance(mob.body.pos, [8.5, 64.0, 8.5]);
                assert!(d >= spawn::MIN_PLAYER_DISTANCE - 0.5, "{d}");
            }
        }
    }
    let hostile = rig.mobs.count(Category::Monster);
    assert!(hostile > 0);
    assert!(hostile <= cap(Category::Monster.base_cap(), 49) + 1);
    assert_eq!(rig.mobs.count(Category::Creature), 0);
}

#[test]
fn nothing_hostile_spawns_on_open_ground_by_day() {
    let mut rig = Rig::new(flat(3), NOON);
    rig.run(600);
    assert_eq!(rig.mobs.count(Category::Monster), 0);
}

#[test]
fn far_hostiles_vanish_and_near_ones_wear_away_over_time() {
    let mut rig = Rig::new(flat(9), NOON);
    let far = rig.add(Species::Spider, 140.0, 64.0, 8.5);
    rig.run(1);
    assert!(rig.mobs.list.iter().all(|m| m.id != far));
    assert!(rig.world.entities.get(far).is_none());

    let near = rig.add(Species::Spider, 60.5, 64.0, 8.5);
    rig.run(4);
    assert!(rig.mobs.list.iter().any(|m| m.id == near));
    for _ in 0..12_000 {
        rig.run(1);
        if rig.mobs.list.iter().all(|m| m.id != near) {
            return;
        }
    }
    panic!("the spider never despawned");
}

#[test]
fn passives_never_wear_away_and_a_chunk_is_populated_once() {
    let mut rig = Rig::new(flat(9), NOON);
    let cow = rig.add(Species::Cow, 60.5, 64.0, 8.5);
    rig.player.x = 8.5;
    rig.run(1);
    assert!(rig.mobs.list.iter().any(|m| m.id == cow));
    for cz in -9..=9 {
        for cx in -9..=9 {
            rig.mobs.populate(&rig.world, (cx, cz));
        }
    }
    let packs = rig.mobs.len() - 1;
    assert!((30..=MAX_MOBS).contains(&packs), "{packs}");
    assert!(rig.mobs.list.iter().all(|m| !m.species.is_hostile()));
    for cz in -9..=9 {
        for cx in -9..=9 {
            rig.mobs.populate(&rig.world, (cx, cz));
        }
    }
    assert_eq!(rig.mobs.len(), packs + 1);
    rig.run(3000);
    assert!(rig.mobs.list.iter().any(|m| m.id == cow));
}

#[test]
fn damage_has_ten_ticks_of_grace_and_only_stronger_hits_pass_inside() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Cow, 4.5, 64.0, 4.5);
    assert!(rig.mobs.attack(id, 5.0, [3.5, 64.0, 4.5], 0.0, false));
    assert_eq!(rig.mob(id).health, 5.0);
    assert!(!rig.mobs.attack(id, 5.0, [3.5, 64.0, 4.5], 0.0, false));
    assert!(rig.mobs.attack(id, 7.0, [3.5, 64.0, 4.5], 0.0, false));
    assert_eq!(rig.mob(id).health, 3.0);
    rig.run(11);
    assert!(rig.mobs.attack(id, 2.0, [3.5, 64.0, 4.5], 0.0, false));
    assert_eq!(rig.mob(id).health, 1.0);
}

#[test]
fn a_hit_pushes_the_mob_away_with_the_one_eight_knockback() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Cow, 4.5, 64.0, 4.5);
    assert!(rig.mobs.attack(id, 1.0, [3.5, 64.0, 4.5], 0.0, false));
    let vel = rig.mob(id).body.vel;
    assert!(
        (vel[0] - 0.4).abs() < 1e-9 && vel[2].abs() < 1e-9,
        "{vel:?}"
    );
    assert!((vel[1] - 0.4).abs() < 1e-3);

    let sprinter = rig.add(Species::Cow, 4.5, 64.0, 6.5);
    assert!(rig.mobs.attack(sprinter, 1.0, [4.5, 64.0, 5.5], 0.0, true));
    assert!(rig.mob(sprinter).body.vel[2] > 0.4);
}

#[test]
fn killing_a_mob_plays_the_death_and_leaves_its_drops() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Pig, 4.5, 64.0, 4.5);
    rig.run(1);
    assert!(rig.mobs.attack(id, 20.0, [3.5, 64.0, 4.5], 0.0, false));
    let events: Vec<_> = rig.mobs.drain_events().collect();
    assert!(events.contains(&(id, EntityEvent::Hurt)));
    assert!(events.contains(&(id, EntityEvent::Death)));
    rig.run(1);
    let items = rig.items();
    assert!(
        !items.is_empty() && items.iter().all(|i| *i == 319),
        "{items:?}"
    );
    assert!(!rig.mobs.attack(id, 20.0, [3.5, 64.0, 4.5], 0.0, false));
    rig.run(50);
    assert!(rig.mobs.list.iter().all(|m| m.id != id));
    assert!(rig.world.entities.get(id).is_none());
}

fn orb_value(rig: &Rig) -> i32 {
    rig.world
        .entities
        .iter()
        .filter_map(|(_, e)| match e.kind {
            EntityKind::XpOrb { count } => Some(i32::from(count)),
            _ => None,
        })
        .sum()
}

#[test]
fn a_mob_killed_by_the_player_leaves_experience_but_a_fall_does_not() {
    let mut rig = Rig::new(flat(0), NOON);
    let zombie = rig.add(Species::Zombie, 4.5, 64.0, 4.5);
    let pig = rig.add(Species::Pig, 8.5, 64.0, 8.5);
    rig.run(1);
    assert!(rig.mobs.attack(zombie, 40.0, [3.5, 64.0, 4.5], 0.0, false));
    assert!(rig.mobs.attack(pig, 40.0, [7.5, 64.0, 8.5], 0.0, false));
    rig.run(1);
    let value = orb_value(&rig);
    assert!((6..=8).contains(&value), "{value}");

    let mut rig = Rig::new(flat(0), NOON);
    let lone = rig.add(Species::Pig, 4.5, 64.0, 4.5);
    rig.run(1);
    let mut list = std::mem::take(&mut rig.mobs.list);
    let mob = list.iter_mut().find(|m| m.id == lone).expect("pig");
    rig.mobs.brain().hurt_mob(mob, 40.0);
    rig.mobs.list = list;
    rig.run(1);
    assert_eq!(orb_value(&rig), 0);
}

#[test]
fn burning_animals_drop_cooked_meat_and_sheep_drop_their_wool() {
    let mut rig = Rig::new(flat(0), NOON);
    let cow = rig.add(Species::Cow, 4.5, 64.0, 4.5);
    rig.mobs
        .list
        .iter_mut()
        .find(|m| m.id == cow)
        .expect("cow")
        .burning = 100;
    rig.mobs.attack(cow, 20.0, [3.5, 64.0, 4.5], 0.0, false);
    let chicken = rig.add(Species::Chicken, 6.5, 64.0, 4.5);
    rig.mobs
        .list
        .iter_mut()
        .find(|m| m.id == chicken)
        .expect("chicken")
        .burning = 100;
    rig.mobs.attack(chicken, 20.0, [5.5, 64.0, 4.5], 0.0, false);
    let sheep = rig.add(Species::Sheep, 8.5, 64.0, 4.5);
    rig.mobs
        .list
        .iter_mut()
        .find(|m| m.id == sheep)
        .expect("sheep")
        .colour = 11;
    rig.mobs.attack(sheep, 20.0, [7.5, 64.0, 4.5], 0.0, false);
    rig.run(1);
    let items = rig.items();
    assert!(items.contains(&364), "steak: {items:?}");
    assert!(items.contains(&366), "cooked chicken: {items:?}");
    assert!(!items.contains(&363) && !items.contains(&365));
    let wool = rig
        .world
        .entities
        .iter()
        .filter_map(|(_, e)| e.equipment[SLOT_HELD].as_ref())
        .find(|w| w.item == 35)
        .expect("wool");
    assert_eq!(wool.damage, 11);
}

#[test]
fn a_mob_that_falls_far_takes_fall_damage() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Pig, 4.5, 69.5, 4.5);
    rig.run(40);
    assert_eq!(rig.mob(id).health, 7.0);
}

#[test]
fn mobs_are_shown_through_world_entities_with_their_looks() {
    let mut rig = Rig::new(flat(0), NOON);
    let sheep = rig.add(Species::Sheep, 4.5, 64.0, 4.5);
    let skeleton = rig.add(Species::Skeleton, 6.5, 64.0, 4.5);
    rig.mobs
        .list
        .iter_mut()
        .find(|m| m.id == sheep)
        .expect("sheep")
        .colour = 6;
    rig.run(1);
    let entity = rig.world.entities.get(sheep).expect("sheep entity");
    assert_eq!(entity.kind, EntityKind::Mob { kind: 91 });
    assert_eq!(entity.meta_int(16), 6);
    let (x, y, z) = entity.pos.to_blocks();
    assert!((x - 4.5).abs() < 0.05 && (y - 64.0).abs() < 0.05 && (z - 4.5).abs() < 0.05);
    assert!(
        rig.world
            .entities
            .get(skeleton)
            .expect("skeleton")
            .equipment[SLOT_HELD]
            .is_some()
    );
}

#[test]
fn singleplayer_mobs_report_health_and_max_health_to_their_entity() {
    let mut rig = Rig::new(flat(0), NOON);
    let pig = rig.add(Species::Pig, 4.5, 64.0, 4.5);
    rig.mobs
        .list
        .iter_mut()
        .find(|m| m.id == pig)
        .expect("pig")
        .health = 6.0;
    rig.run(1);
    let entity = rig.world.entities.get(pig).expect("pig entity");
    assert_eq!(entity.reported_health, Some(6.0));
    assert_eq!(entity.max_health, Some(10.0));
}

#[test]
fn mobs_wait_unmoved_where_the_world_is_not_loaded() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Pig, 40.5, 64.0, 4.5);
    rig.run(50);
    assert!(rig.mobs.list.iter().all(|m| m.id != id));
    let parked = rig.mobs.parked.get(&(2, 0)).expect("parked chunk");
    assert_eq!(parked[0].body.pos, [40.5, 64.0, 4.5]);
}

#[test]
fn mobs_survive_a_save_and_load() {
    let mut rig = Rig::new(flat(0), NOON);
    let sheep = rig.add(Species::Sheep, 4.5, 64.0, 4.5);
    rig.mobs
        .list
        .iter_mut()
        .find(|m| m.id == sheep)
        .expect("sheep")
        .colour = 9;
    let zombie = rig.add(Species::Zombie, 9.5, 64.0, 9.5);
    rig.mobs.attack(zombie, 6.0, [8.5, 64.0, 9.5], 0.0, false);
    rig.mobs.populated.insert((3, -4));
    let saved = rig.mobs.saved([4.5, 64.0, 4.5]);
    let text = serde_json::to_string(&saved).expect("json");
    let parsed: SavedMobs = serde_json::from_str(&text).expect("parse");
    assert_eq!(parsed, saved);

    let mut fresh = Mobs::seeded(Rng::new(1));
    fresh.restore(&parsed);
    assert_eq!(fresh.len(), 2);
    assert!(fresh.populated.contains(&(3, -4)));
    let restored_sheep = fresh
        .list
        .iter()
        .find(|m| m.species == Species::Sheep)
        .expect("sheep");
    assert_eq!(restored_sheep.colour, 9);
    assert_eq!(restored_sheep.body.pos, [4.5, 64.0, 4.5]);
    let restored_zombie = fresh
        .list
        .iter()
        .find(|m| m.species == Species::Zombie)
        .expect("zombie");
    assert_eq!(restored_zombie.health, rig.mob(zombie).health);
    assert_eq!(fresh.saved([4.5, 64.0, 4.5]), saved);
}

#[test]
fn damaged_mob_data_is_skipped() {
    let good = SavedMob {
        kind: 90,
        position: [1.0, 64.0, 1.0],
        yaw: 10.0,
        health: 5.0,
        ..SavedMob::default()
    };
    let saved = SavedMobs {
        mobs: vec![
            SavedMob {
                kind: 1234,
                ..good.clone()
            },
            SavedMob {
                position: [f64::NAN, 64.0, 1.0],
                ..good.clone()
            },
            SavedMob {
                position: [1.0e12, 64.0, 1.0],
                ..good.clone()
            },
            SavedMob {
                health: -2.0,
                ..good.clone()
            },
            SavedMob {
                health: 999.0,
                colour: 99,
                burning: i64::MAX,
                age: i64::MIN,
                ..good.clone()
            },
            good,
        ],
        populated: Vec::new(),
    };
    let mut mobs = Mobs::seeded(Rng::new(2));
    mobs.restore(&saved);
    assert_eq!(mobs.len(), 2);
    assert!(mobs.list.iter().all(|m| m.health <= m.species.max_health()));
    assert!(
        mobs.list
            .iter()
            .all(|m| m.colour == 0 && m.burning <= LAVA_TICKS)
    );
}

#[test]
fn stopped_mobs_neither_populate_chunks_nor_spawn_at_night() {
    let mut rig = Rig::new(flat(9), NIGHT);
    rig.mobs.set_spawning(false);
    for cz in -9..=9 {
        for cx in -9..=9 {
            rig.mobs.populate(&rig.world, (cx, cz));
        }
    }
    rig.run(3000);
    assert_eq!(rig.mobs.len(), 0);
}

#[test]
fn restored_chunks_are_not_populated_again() {
    let mut mobs = Mobs::seeded(Rng::new(3));
    let world = flat(1);
    mobs.restore(&SavedMobs {
        mobs: Vec::new(),
        populated: vec![[0, 0]],
    });
    for _ in 0..200 {
        mobs.populate(&world, (0, 0));
    }
    assert_eq!(mobs.len(), 0);
}

#[test]
fn chunk_animals_do_not_depend_on_the_order_chunks_arrive_in() {
    let world = flat(4);
    let chunks: Vec<(i32, i32)> = (-4..=4)
        .flat_map(|cz| (-4..=4).map(move |cx| (cx, cz)))
        .collect();
    let spots = |order: &mut dyn Iterator<Item = &(i32, i32)>| {
        let mut mobs = Mobs::seeded(Rng::new(9));
        for &chunk in order {
            mobs.populate(&world, chunk);
        }
        let mut spots: Vec<[i64; 3]> = mobs
            .list
            .iter()
            .map(|m| m.body.pos.map(|v| (v * 1000.0) as i64))
            .collect();
        spots.sort_unstable();
        spots
    };
    let forward = spots(&mut chunks.iter());
    assert!(!forward.is_empty());
    assert_eq!(forward, spots(&mut chunks.iter().rev()));
}

#[test]
fn hitting_a_mob_plays_its_hurt_sound_at_its_position_and_the_killing_hit_plays_the_death() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Pig, 4.5, 64.0, 4.5);
    rig.run(1);
    assert!(rig.mobs.attack(id, 1.0, [3.5, 64.0, 4.5], 0.0, false));
    let sounds: Vec<_> = rig.mobs.drain_sounds().collect();
    assert_eq!(sounds.len(), 1, "{sounds:?}");
    let at = rig.mob(id).body.pos;
    assert_eq!(sounds[0].event, "mob.pig.say");
    assert_eq!(sounds[0].at, at);
    assert_eq!(sounds[0].volume, 1.0);
    assert!(
        (0.8..=1.2).contains(&sounds[0].pitch),
        "{}",
        sounds[0].pitch
    );

    rig.run(30);
    assert!(rig.mobs.attack(id, 20.0, [3.5, 64.0, 4.5], 0.0, false));
    let sounds: Vec<_> = rig.mobs.drain_sounds().collect();
    assert_eq!(sounds.len(), 1, "{sounds:?}");
    assert_eq!(sounds[0].event, "mob.pig.death");
}

#[test]
fn a_blocked_hit_inside_the_hurt_window_plays_nothing() {
    let mut rig = Rig::new(flat(0), NOON);
    let id = rig.add(Species::Cow, 4.5, 64.0, 4.5);
    rig.run(1);
    assert!(rig.mobs.attack(id, 5.0, [3.5, 64.0, 4.5], 0.0, false));
    assert_eq!(rig.mobs.drain_sounds().count(), 1);
    assert!(!rig.mobs.attack(id, 5.0, [3.5, 64.0, 4.5], 0.0, false));
    assert_eq!(rig.mobs.drain_sounds().count(), 0);
}

#[test]
fn only_living_hostiles_inside_the_bed_box_count_as_nearby() {
    let mut mobs = Mobs::seeded(Rng::new(5));
    let bed = [0.5, 64.0, 0.5];
    mobs.add(Species::Pig, [2.5, 64.0, 2.5]);
    assert!(!mobs.hostile_near(bed, 8.0, 5.0));
    mobs.add(Species::Zombie, [9.0, 64.0, 0.5]);
    assert!(!mobs.hostile_near(bed, 8.0, 5.0));
    mobs.add(Species::Zombie, [0.5, 70.0, 0.5]);
    assert!(!mobs.hostile_near(bed, 8.0, 5.0));
    mobs.add(Species::Skeleton, [-7.5, 60.0, 8.0]);
    assert!(mobs.hostile_near(bed, 8.0, 5.0));
}
