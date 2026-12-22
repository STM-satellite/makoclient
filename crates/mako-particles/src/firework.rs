use mako_protocol::nbt::{Nbt, read_root};

use crate::{Behaviour, Particle, ParticleSystem, Rng, Sprite};

const MAX_EXPLOSIONS: usize = 16;
const MAX_COLOURS: usize = 16;
const SMALL_SPEED: f64 = 0.25;
const SMALL_SIZE: i32 = 2;
const LARGE_SPEED: f64 = 0.5;
const LARGE_SIZE: i32 = 4;
const BURST_SPARKS: usize = 70;
const BURST_SPREAD: f64 = 0.14;
const BURST_LIFT_MIN: f64 = 0.03;
const BURST_LIFT_SPAN: f64 = 0.5;
const SPARK_LIFE: i32 = 48;
const SPARK_LIFE_SPREAD: u32 = 12;
const SPARK_SCALE: f64 = 0.75;
const STAGGER_TICKS: u32 = 2;
const TWINKLE_TICKS: u32 = 15;
const STAR_PLANES: [f64; 3] = [
    0.0,
    0.32 * std::f64::consts::PI,
    0.66 * std::f64::consts::PI,
];
const CREEPER_PLANES: [f64; 3] = [
    0.0,
    0.034 * std::f64::consts::PI,
    0.068 * std::f64::consts::PI,
];
const TRAIL_STEP: i32 = 2;
const ROCKET_SPREAD: f64 = 0.05;
const ROCKET_DROP: f64 = 0.3;
const ROCKET_SINK: f64 = 0.5;

const STAR_FIRST: [f64; 2] = [0.0, 0.5];
const STAR: [[f64; 2]; 20] = [
    [0.043, 0.414],
    [0.086, 0.327],
    [0.13, 0.241],
    [0.173, 0.154],
    [0.248, 0.154],
    [0.324, 0.154],
    [0.4, 0.154],
    [0.476, 0.154],
    [0.404, 0.1],
    [0.333, 0.046],
    [0.261, -0.009],
    [0.19, -0.063],
    [0.219, -0.148],
    [0.248, -0.233],
    [0.277, -0.317],
    [0.306, -0.402],
    [0.23, -0.346],
    [0.153, -0.291],
    [0.077, -0.235],
    [0.0, -0.18],
];
const CREEPER_FIRST: [f64; 2] = [0.0, 0.1];
const CREEPER: [[f64; 2]; 44] = [
    [0.025, 0.1],
    [0.05, 0.1],
    [0.075, 0.1],
    [0.1, 0.1],
    [0.1, 0.1],
    [0.15, 0.1],
    [0.2, 0.1],
    [0.25, 0.1],
    [0.3, 0.1],
    [0.1, 0.15],
    [0.1, 0.2],
    [0.1, 0.25],
    [0.1, 0.3],
    [0.15, 0.3],
    [0.2, 0.3],
    [0.25, 0.3],
    [0.3, 0.3],
    [0.3, 0.25],
    [0.3, 0.2],
    [0.3, 0.15],
    [0.1, 0.075],
    [0.1, 0.05],
    [0.1, 0.025],
    [0.1, 0.0],
    [0.125, 0.0],
    [0.15, 0.0],
    [0.175, 0.0],
    [0.2, 0.0],
    [0.2, -0.075],
    [0.2, -0.15],
    [0.2, -0.225],
    [0.2, -0.3],
    [0.175, -0.3],
    [0.15, -0.3],
    [0.125, -0.3],
    [0.1, -0.3],
    [0.1, -0.275],
    [0.1, -0.25],
    [0.1, -0.225],
    [0.1, -0.2],
    [0.075, -0.2],
    [0.05, -0.2],
    [0.025, -0.2],
    [0.0, -0.2],
];

pub const DYE_COLOURS: [u32; 16] = [
    1_973_019, 11_743_532, 3_887_386, 5_320_730, 2_437_522, 8_073_150, 2_651_799, 11_250_603,
    4_408_131, 14_188_952, 4_312_372, 14_602_026, 6_719_955, 12_801_229, 15_435_844, 15_790_320,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    SmallBall,
    LargeBall,
    Star,
    Creeper,
    Burst,
}

impl Shape {
    fn from_type(value: i32) -> Self {
        match value {
            1 => Self::LargeBall,
            2 => Self::Star,
            3 => Self::Creeper,
            4 => Self::Burst,
            _ => Self::SmallBall,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Explosion {
    pub shape: Shape,
    pub flicker: bool,
    pub trail: bool,
    pub colours: Vec<u32>,
    pub fades: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pending {
    at: [f64; 3],
    explosion: Explosion,
    delay: u32,
}

impl Pending {
    pub(crate) fn tick(&mut self) -> bool {
        if self.delay == 0 {
            return true;
        }
        self.delay -= 1;
        false
    }
}

fn colours(tag: &Nbt, key: &str) -> Vec<u32> {
    match tag.get(key) {
        Some(Nbt::Ints(values)) => values
            .iter()
            .take(MAX_COLOURS)
            .map(|&v| v as u32 & 0xff_ffff)
            .collect(),
        _ => Vec::new(),
    }
}

pub fn explosions(raw_tag: &[u8]) -> Vec<Explosion> {
    let mut raw = raw_tag;
    let Ok(Some(root)) = read_root(&mut raw) else {
        return Vec::new();
    };
    let list = root
        .get("Fireworks")
        .and_then(|fireworks| fireworks.get("Explosions"))
        .and_then(Nbt::as_list)
        .unwrap_or_default();
    list.iter()
        .take(MAX_EXPLOSIONS)
        .map(|tag| Explosion {
            shape: Shape::from_type(tag.int("Type").unwrap_or(0)),
            flicker: tag.int("Flicker").unwrap_or(0) != 0,
            trail: tag.int("Trail").unwrap_or(0) != 0,
            colours: colours(tag, "Colors"),
            fades: colours(tag, "FadeColors"),
        })
        .collect()
}

pub fn has_large_ball(explosions: &[Explosion]) -> bool {
    explosions.iter().any(|e| e.shape == Shape::LargeBall)
}

pub fn twinkle_delay(explosions: &[Explosion]) -> Option<u32> {
    explosions
        .iter()
        .any(|e| e.flicker)
        .then(|| STAGGER_TICKS * (explosions.len() as u32 - 1) + 1 + TWINKLE_TICKS)
}

pub fn rgb(colour: u32) -> [f32; 3] {
    [
        ((colour >> 16) & 0xff) as f32 / 255.0,
        ((colour >> 8) & 0xff) as f32 / 255.0,
        (colour & 0xff) as f32 / 255.0,
    ]
}

fn pick(list: &[u32], rng: &mut Rng) -> Option<u32> {
    (!list.is_empty()).then(|| list[rng.below(list.len() as u32) as usize])
}

fn scale(rng: &mut Rng) -> f32 {
    ((rng.unit() + 1.0) * SPARK_SCALE) as f32
}

fn life(rng: &mut Rng) -> i32 {
    SPARK_LIFE + rng.below(SPARK_LIFE_SPREAD) as i32
}

fn spark(pos: [f64; 3], vel: [f64; 3], rng: &mut Rng, explosion: &Explosion) -> Particle {
    let base = pick(&explosion.colours, rng).map_or([1.0; 3], rgb);
    let fade = pick(&explosion.fades, rng).map(rgb);
    let mut p = Particle::new(
        pos,
        vel,
        Behaviour::Burst {
            fade,
            flicker: explosion.flicker,
            trail: explosion.trail,
        },
    );
    p.colour = base;
    p.alpha = 0.99;
    p.max_age = life(rng);
    p.scale = scale(rng);
    p.sprite = Sprite::Sheet { cell: [0, 10] };
    p
}

pub(crate) fn trail_spark(from: &Particle, rng: &mut Rng) -> Particle {
    let Behaviour::Burst { fade, flicker, .. } = from.behaviour else {
        return *from;
    };
    let mut p = Particle::new(
        from.pos,
        [0.0; 3],
        Behaviour::Burst {
            fade,
            flicker,
            trail: false,
        },
    );
    p.colour = from.colour;
    p.alpha = 0.99;
    p.max_age = life(rng);
    p.age = p.max_age / 2;
    p.scale = scale(rng);
    p.sprite = from.sprite;
    p
}

fn ball(speed: f64, size: i32, mut each: impl FnMut([f64; 3])) {
    for i in -size..=size {
        for j in -size..=size {
            for k in -size..=size {
                if i.abs().max(j.abs()).max(k.abs()) != size {
                    continue;
                }
                let d = [f64::from(i), f64::from(j), f64::from(k)];
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                each(d.map(|c| c / len * speed));
            }
        }
    }
}

fn flat(
    first: [f64; 2],
    points: &[[f64; 2]],
    planes: [f64; 3],
    yaw: f64,
    mut each: impl FnMut([f64; 3]),
) {
    each([0.0, first[1], 0.0]);
    for [u, y] in points {
        for offset in planes {
            let (sin, cos) = (yaw + offset).sin_cos();
            each([u * cos, *y, u * sin]);
            each([-u * cos, *y, -u * sin]);
        }
    }
}

fn velocities(explosion: &Explosion, rng: &mut Rng, out: &mut Vec<[f64; 3]>) {
    out.clear();
    let yaw = rng.unit() * std::f64::consts::TAU;
    match explosion.shape {
        Shape::SmallBall => ball(SMALL_SPEED, SMALL_SIZE, |v| out.push(v)),
        Shape::LargeBall => ball(LARGE_SPEED, LARGE_SIZE, |v| out.push(v)),
        Shape::Star => flat(STAR_FIRST, &STAR, STAR_PLANES, yaw, |v| out.push(v)),
        Shape::Creeper => flat(CREEPER_FIRST, &CREEPER, CREEPER_PLANES, yaw, |v| {
            out.push(v)
        }),
        Shape::Burst => {
            for _ in 0..BURST_SPARKS {
                out.push([
                    rng.gaussian() * BURST_SPREAD,
                    BURST_LIFT_MIN + rng.unit() * BURST_LIFT_SPAN,
                    rng.gaussian() * BURST_SPREAD,
                ]);
            }
        }
    }
}

pub(crate) fn explode(system: &mut ParticleSystem, at: [f64; 3], explosion: &Explosion) {
    let mut scratch = std::mem::take(&mut system.scratch);
    velocities(explosion, &mut system.rng, &mut scratch);
    for &vel in &scratch {
        if system.sparks_always || system.allowed() {
            let p = spark(at, vel, &mut system.rng, explosion);
            system.push(p);
        }
    }
    system.scratch = scratch;
}

pub fn burst(system: &mut ParticleSystem, at: [f64; 3], explosions: &[Explosion]) {
    for (i, explosion) in explosions.iter().enumerate() {
        system.queue_explosion(Pending {
            at,
            explosion: explosion.clone(),
            delay: STAGGER_TICKS * i as u32,
        });
    }
}

impl Pending {
    pub(crate) fn fire(&self, system: &mut ParticleSystem) {
        explode(system, self.at, &self.explosion);
    }
}

pub fn rocket_trail(system: &mut ParticleSystem, at: [f64; 3], motion: [f64; 3]) {
    if !(system.sparks_always || system.allowed()) {
        return;
    }
    let rng = &mut system.rng;
    let vel = [
        rng.gaussian() * ROCKET_SPREAD,
        -motion[1] * ROCKET_SINK,
        rng.gaussian() * ROCKET_SPREAD,
    ];
    let explosion = Explosion {
        shape: Shape::SmallBall,
        flicker: false,
        trail: false,
        colours: Vec::new(),
        fades: Vec::new(),
    };
    let p = spark([at[0], at[1] - ROCKET_DROP, at[2]], vel, rng, &explosion);
    system.push(p);
}

pub(crate) fn trails(p: &Particle) -> bool {
    matches!(p.behaviour, Behaviour::Burst { trail: true, .. })
        && p.age < p.max_age
        && p.age > p.max_age / 2
        && p.age % TRAIL_STEP == 0
}

pub(crate) fn twinkling_off(p: &Particle) -> bool {
    matches!(p.behaviour, Behaviour::Burst { flicker: true, .. })
        && p.age >= p.max_age / 3
        && (p.age + p.max_age) / 3 % 2 == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::World;

    fn tag(explosions: Vec<Nbt>) -> Vec<u8> {
        let mut raw = Vec::new();
        let root = Nbt::Compound(vec![(
            "Fireworks".to_owned(),
            Nbt::Compound(vec![
                ("Flight".to_owned(), Nbt::Byte(1)),
                ("Explosions".to_owned(), Nbt::List(explosions)),
            ]),
        )]);
        mako_protocol::nbt::write_root(&mut raw, Some(&root));
        raw
    }

    fn star(kind: i8, flicker: i8, trail: i8, colours: &[i32], fades: &[i32]) -> Nbt {
        Nbt::Compound(vec![
            ("Type".to_owned(), Nbt::Byte(kind)),
            ("Flicker".to_owned(), Nbt::Byte(flicker)),
            ("Trail".to_owned(), Nbt::Byte(trail)),
            ("Colors".to_owned(), Nbt::Ints(colours.to_vec())),
            ("FadeColors".to_owned(), Nbt::Ints(fades.to_vec())),
        ])
    }

    fn plain(shape: Shape) -> Explosion {
        Explosion {
            shape,
            flicker: false,
            trail: false,
            colours: vec![0xff0000],
            fades: Vec::new(),
        }
    }

    #[test]
    fn explosions_are_read_from_the_rocket_item_tag() {
        let raw = tag(vec![
            star(1, 1, 0, &[0xb3312c, 0xf0f0f0], &[0x253192]),
            star(4, 0, 1, &[0x41cd34], &[]),
        ]);
        let list = explosions(&raw);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].shape, Shape::LargeBall);
        assert!(list[0].flicker && !list[0].trail);
        assert_eq!(list[0].colours, [0xb3312c, 0xf0f0f0]);
        assert_eq!(list[0].fades, [0x253192]);
        assert_eq!(list[1].shape, Shape::Burst);
        assert!(!list[1].flicker && list[1].trail);
        assert!(list[1].fades.is_empty());
        assert!(explosions(&[]).is_empty());
        assert!(explosions(&[10, 0, 0, 0]).is_empty());
    }

    #[test]
    fn dye_colours_are_the_sixteen_firework_colours() {
        assert_eq!(rgb(DYE_COLOURS[15]), [240.0 / 255.0; 3]);
        assert_eq!(
            rgb(DYE_COLOURS[1]),
            [179.0 / 255.0, 49.0 / 255.0, 44.0 / 255.0]
        );
    }

    fn fire(system: &mut ParticleSystem, explosions: &[Explosion]) {
        burst(system, [0.0; 3], explosions);
        run(system, 2 * explosions.len() + 1);
    }

    fn run(system: &mut ParticleSystem, ticks: usize) {
        let world = World::new();
        for _ in 0..ticks {
            system.tick(&world);
        }
    }

    #[test]
    fn each_shape_spawns_the_measured_number_of_sparks() {
        let count = |shape| {
            let mut system = ParticleSystem::new(1);
            burst(&mut system, [0.0; 3], &[plain(shape)]);
            system.tick(&World::new());
            system.len()
        };
        assert_eq!(count(Shape::SmallBall), 98);
        assert_eq!(count(Shape::LargeBall), 386);
        assert_eq!(count(Shape::Star), 121);
        assert_eq!(count(Shape::Creeper), 265);
        assert_eq!(count(Shape::Burst), 70);
    }

    #[test]
    fn several_explosions_go_off_two_ticks_apart() {
        let mut system = ParticleSystem::new(1);
        burst(
            &mut system,
            [0.0; 3],
            &[plain(Shape::SmallBall), plain(Shape::Burst)],
        );
        let world = World::new();
        system.tick(&world);
        assert_eq!(system.len(), 98);
        system.tick(&world);
        assert_eq!(system.len(), 98);
        system.tick(&world);
        assert_eq!(system.len(), 168);
    }

    #[test]
    fn balls_leave_at_the_shape_speed_in_every_direction() {
        let mut system = ParticleSystem::new(1);
        fire(&mut system, &[plain(Shape::LargeBall)]);
        assert_eq!(system.len(), 386);
        let up = system
            .particles()
            .iter()
            .filter(|p| p.vel[1] > 0.01)
            .count();
        let down = system
            .particles()
            .iter()
            .filter(|p| p.vel[1] < -0.01)
            .count();
        assert_eq!(up, down);
        for p in system.particles() {
            assert_eq!(p.colour, [1.0, 0.0, 0.0]);
            assert!((48..60).contains(&p.max_age));
            assert!((0.75..1.5).contains(&p.scale));
        }
    }

    fn launch_velocities(system: &ParticleSystem) -> Vec<[f64; 3]> {
        let drag = f64::from(0.91f32);
        system
            .particles()
            .iter()
            .map(|p| [p.vel[0] / drag, p.vel[1] / drag + 0.004, p.vel[2] / drag])
            .collect()
    }

    #[test]
    fn the_star_is_three_planes_through_the_vertical_axis_with_a_single_top_spark() {
        let mut system = ParticleSystem::new(9);
        burst(&mut system, [0.0; 3], &[plain(Shape::Star)]);
        system.tick(&World::new());
        let launch = launch_velocities(&system);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert_eq!(
            launch
                .iter()
                .filter(|v| near(v[1], 0.5) && near(v[0], 0.0))
                .count(),
            1
        );
        let tips: Vec<f64> = launch
            .iter()
            .filter(|v| near(v[0].hypot(v[2]), 0.476))
            .map(|v| {
                v[2].atan2(v[0])
                    .rem_euclid(std::f64::consts::PI)
                    .to_degrees()
            })
            .collect();
        assert_eq!(tips.len(), 6);
        let mut planes = tips;
        planes.sort_by(f64::total_cmp);
        planes.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        assert_eq!(planes.len(), 3);
        let gaps = [
            planes[1] - planes[0],
            planes[2] - planes[1],
            planes[0] + 180.0 - planes[2],
        ];
        let mut gaps = gaps.map(|g| (g * 10.0).round() / 10.0);
        gaps.sort_by(f64::total_cmp);
        assert_eq!(gaps, [57.6, 61.2, 61.2]);
    }

    #[test]
    fn sparks_fade_towards_the_fade_colour_after_half_their_life_and_then_dim() {
        let mut system = ParticleSystem::new(2);
        let mut explosion = plain(Shape::SmallBall);
        explosion.fades = vec![0x0000ff];
        fire(&mut system, &[explosion]);
        let p = system.particles()[0];
        assert_eq!(p.colour, [1.0, 0.0, 0.0]);
        assert_eq!(p.alpha, 0.99);
        let max_age = p.max_age;
        run(&mut system, (max_age / 2 + 6) as usize);
        let p = system.particles()[0];
        assert!(p.colour[2] > 0.5 && p.colour[0] < 0.4, "{:?}", p.colour);
        assert!(p.alpha < 0.9);
        run(&mut system, 40);
        assert!(system.is_empty());
    }

    #[test]
    fn colour_blends_a_fifth_of_the_way_per_tick_once_fading() {
        let mut system = ParticleSystem::new(3);
        let mut explosion = plain(Shape::Burst);
        explosion.colours = vec![0xff0000];
        explosion.fades = vec![0x0000ff];
        burst(&mut system, [0.0; 3], &[explosion]);
        let world = World::new();
        system.tick(&world);
        let p = system.particles()[0];
        let before = p.colour[0];
        let start = p.max_age / 2 - p.age + 1;
        for _ in 0..start {
            system.tick(&world);
        }
        assert_eq!(before, 1.0);
        let one = system.particles()[0].colour[0];
        assert!((one - 0.8).abs() < 1e-6, "{one}");
    }

    #[test]
    fn flickering_sparks_skip_every_other_third_of_their_life() {
        let mut p = spark(
            [0.0; 3],
            [0.0; 3],
            &mut Rng::new(1),
            &Explosion {
                flicker: true,
                ..plain(Shape::Burst)
            },
        );
        p.max_age = 60;
        let off: Vec<bool> = (0..60)
            .map(|age| {
                p.age = age;
                twinkling_off(&p)
            })
            .collect();
        assert!(off[..20].iter().all(|&o| !o));
        assert!(off[20..].iter().any(|&o| o) && off[20..].iter().any(|&o| !o));
        p.behaviour = Behaviour::Burst {
            fade: None,
            flicker: false,
            trail: false,
        };
        p.age = 21;
        assert!(!twinkling_off(&p));
    }

    #[test]
    fn trails_drop_still_sparks_that_are_already_half_faded() {
        let mut system = ParticleSystem::new(4);
        let mut explosion = plain(Shape::SmallBall);
        explosion.trail = true;
        let mut parent = spark([0.0; 3], [0.0; 3], &mut system.rng, &explosion);
        parent.max_age = 48;
        system.push(parent);
        let world = World::new();
        for _ in 0..47 {
            system.tick(&world);
        }
        let children: Vec<_> = system
            .particles()
            .iter()
            .filter(|p| matches!(p.behaviour, Behaviour::Burst { trail: false, .. }))
            .collect();
        assert!((10..=13).contains(&children.len()), "{}", children.len());
        for c in children {
            assert!(c.age >= c.max_age / 2);
            assert!((0.75..1.5).contains(&c.scale));
        }
    }

    #[test]
    fn the_particle_setting_thins_a_burst() {
        let mut system = ParticleSystem::new(5);
        system.setting = crate::Setting::Minimal;
        fire(&mut system, &[plain(Shape::LargeBall)]);
        assert!(system.is_empty());
        system.setting = crate::Setting::Decreased;
        fire(&mut system, &[plain(Shape::LargeBall)]);
        assert!(system.len() > 150 && system.len() < 350);
    }

    #[test]
    fn a_rocket_trail_spark_falls_behind_and_below_the_rocket() {
        let mut system = ParticleSystem::new(7);
        rocket_trail(&mut system, [1.0, 80.0, 1.0], [0.0, 0.4, 0.0]);
        let p = system.particles()[0];
        assert!((p.vel[1] + 0.2).abs() < 1e-12);
        assert_eq!(p.pos, [1.0, 79.7, 1.0]);
        assert_eq!(p.colour, [1.0; 3]);
        assert!((48..60).contains(&p.max_age));
    }
}
