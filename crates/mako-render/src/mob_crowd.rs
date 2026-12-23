//! Meshes of many mobs, built on several threads when there are enough of them.

use std::sync::OnceLock;

use glam::Vec3;
use rayon::prelude::*;

use crate::ARMOUR_SLOTS;
use crate::entities::{Armour, EntityMesh, HeadItem, HeldItem};
use crate::mob_model::MobInstance;

/// Below this many mobs the calling thread builds them itself.
const PARALLEL_FROM: usize = 64;
/// More chunks than threads, so a thread on a slow or busy core does not hold the frame back.
const CHUNKS_PER_THREAD: usize = 4;
const MAX_THREADS: usize = 6;

#[derive(Debug, Clone, Copy)]
pub struct MobBeam {
    pub from: Vec3,
    pub to: Vec3,
    pub progress: f32,
    pub time: f32,
}

/// Everything of one mob that goes into the mesh, apart from its labels.
#[derive(Debug, Clone, Copy)]
pub struct MobDraw<'a> {
    pub mob: MobInstance,
    /// The body itself; an invisible mob still shows what it holds and wears.
    pub body: bool,
    pub held: Option<HeldItem<'a>>,
    pub rose: Option<HeldItem<'a>>,
    pub mushrooms: Option<HeldItem<'a>>,
    pub armour: Option<[Option<Armour>; ARMOUR_SLOTS]>,
    pub crown: Option<HeadItem<'a>>,
    pub beam: Option<MobBeam>,
    pub carried: Option<HeldItem<'a>>,
}

impl MobDraw<'_> {
    pub fn new(mob: MobInstance) -> Self {
        Self {
            mob,
            body: true,
            held: None,
            rose: None,
            mushrooms: None,
            armour: None,
            crown: None,
            beam: None,
            carried: None,
        }
    }

    fn draw(&self, mesh: &mut EntityMesh) {
        let p = &self.mob;
        if self.body {
            mesh.mob(p);
        }
        if let Some(held) = &self.held {
            mesh.mob_held(p, held);
        }
        if let Some(rose) = &self.rose {
            mesh.mob_rose(p, rose);
        }
        if let Some(mushroom) = &self.mushrooms {
            mesh.mob_mushrooms(p, mushroom);
        }
        if let Some(armour) = &self.armour {
            mesh.mob_armour(p, armour);
        }
        if let Some(crown) = &self.crown {
            mesh.mob_crown(p, crown);
        }
        if let Some(beam) = self.beam {
            mesh.guardian_beam(beam.from, beam.to, beam.progress, beam.time);
        }
        if let Some(block) = &self.carried {
            mesh.mob_carried(p, block);
        }
    }
}

/// The threads that build large crowds, started on first use.
#[derive(Debug, Default)]
pub struct MobCrowd {
    /// `None` sizes the pool from the machine when it is started.
    threads: Option<usize>,
    pool: OnceLock<Option<rayon::ThreadPool>>,
    /// Last frame's list, empty, kept for its memory.
    spare: Vec<MobDraw<'static>>,
}

impl MobCrowd {
    /// Builds large crowds on `threads` threads of its own; fewer than two keeps everything on the
    /// calling thread.
    pub fn with_threads(threads: usize) -> Self {
        Self {
            threads: Some(threads),
            ..Self::default()
        }
    }

    /// An empty list to collect the mobs of a frame in; hand it back with `recycle`.
    pub fn list<'a>(&mut self) -> Vec<MobDraw<'a>> {
        std::mem::take(&mut self.spare)
    }

    pub fn recycle(&mut self, mut list: Vec<MobDraw<'_>>) {
        list.clear();
        // Nothing is left to convert: collecting in place only carries the memory over.
        self.spare = list.into_iter().map_while(|_| None).collect();
    }

    /// Adds the mobs to `mesh`, in every layer in the order of `mobs`.
    pub fn draw(&mut self, mesh: &mut EntityMesh, mobs: &[MobDraw<'_>]) {
        // Its own pool: the global one also runs long jobs such as pipeline compiles.
        let threads = self.threads;
        let pool = (mobs.len() >= PARALLEL_FROM)
            .then(|| {
                self.pool
                    .get_or_init(|| start(threads.unwrap_or_else(default_threads)))
                    .as_ref()
            })
            .flatten();
        if let Some(pool) = pool {
            let size = mobs
                .len()
                .div_ceil(pool.current_num_threads() * CHUNKS_PER_THREAD);
            if let Some(mut parts) = mesh.insert_parts(mobs.len().div_ceil(size)) {
                pool.install(|| {
                    parts
                        .par_iter_mut()
                        .zip(mobs.par_chunks(size))
                        .for_each(|(part, chunk)| {
                            for mob in chunk {
                                mob.draw(part);
                            }
                        });
                });
                return;
            }
        }
        for mob in mobs {
            mob.draw(mesh);
        }
    }
}

/// Reads the affinity mask and, on Linux, cgroup files, so it is asked once and not per frame.
fn default_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    (cores / 2).min(MAX_THREADS)
}

fn start(threads: usize) -> Option<rayon::ThreadPool> {
    if threads < 2 {
        return None;
    }
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|i| format!("mako-mobs-{i}"))
        .build()
        .inspect_err(|error| log::warn!("could not start the mob mesh threads: {error}"))
        .ok()
}

#[cfg(test)]
mod tests {
    use glam::{IVec3, Vec3};
    use mako_assets::{HeldModel, HeldQuad, TINT_NONE};
    use mako_world::{SKIN_PARTS_ALL, SkinModel};

    use super::*;
    use crate::entities::PlayerInstance;
    use crate::mob_model::{MobKind, MobLook, mob_kind};
    use crate::player_model::PlayerPose;

    fn model() -> HeldModel {
        let quad = |z: f32, tint: u8| HeldQuad {
            corners: [[0.0, 1.0, z], [1.0, 1.0, z], [1.0, 0.0, z], [0.0, 0.0, z]],
            uv: [[10.0, 20.0], [26.0, 20.0], [26.0, 36.0], [10.0, 36.0]],
            normal: [0.0, 0.0, 1.0],
            tint,
        };
        HeldModel {
            quads: vec![quad(0.53, 0), quad(0.47, TINT_NONE)],
            block: false,
            frame_turned: false,
            third_person: Default::default(),
            first_person: Default::default(),
            head: Default::default(),
        }
    }

    fn suit(i: usize) -> [Option<Armour>; ARMOUR_SLOTS] {
        std::array::from_fn(|slot| {
            (!(i + slot).is_multiple_of(5)).then_some(Armour {
                material: ((i / 3 + slot) % 5) as u8,
                dye: i.is_multiple_of(4).then_some(0x0033_66cc),
                enchanted: (i + slot).is_multiple_of(3),
            })
        })
    }

    fn crowd<'a>(held: HeldItem<'a>) -> Vec<MobDraw<'a>> {
        let kinds: Vec<MobKind> = (0..=u8::MAX).filter_map(mob_kind).collect();
        assert_eq!(kinds.len(), 32);
        (0..kinds.len() * 24)
            .map(|i| {
                let kind = kinds[i % kinds.len()];
                let n = i / kinds.len();
                let look = MobLook {
                    baby: n % 3 == 1,
                    size: (n % 4) as u8,
                    variant: (n % 6) as u8,
                    color: (n % 16) as u8,
                    bits: (n % 8) as u8,
                    health: (n % 20) as f32,
                    marking: (n % 5) as u8,
                    armour: (n % 4) as u8,
                    attacking: n % 2 == 1,
                    armoured: n.is_multiple_of(2),
                    invisible: n % 7 == 3,
                    carried: (n % 2) as u16,
                    carried_meta: 0,
                };
                let at = Vec3::new(i as f32 * 0.7, 64.0, i as f32 * -0.3);
                let mut p = MobInstance::new(kind, look, at);
                let f = i as f32;
                p.body_yaw = f * 37.0;
                p.head_yaw = f * 41.0;
                p.head_pitch = f % 60.0 - 30.0;
                p.limb_swing = f * 0.31;
                p.limb_amount = (n % 3) as f32 * 0.4;
                p.age = f * 1.7;
                p.swing = (n % 4) as f32 * 0.25;
                p.on_ground = n.is_multiple_of(2);
                p.hurt = n % 5 == 2;
                p.death = if n % 6 == 4 { 0.5 } else { 0.0 };
                p.swell = (n % 3) as f32 * 0.35;
                p.shake = (n % 3) as f32 * 0.2;
                p.rear = (n % 2) as f32 * 0.6;
                p.flap = (n % 3) as f32;
                p.graze = (n % 4) as f32 * 9.0;
                p.slam = (n % 3) as f32 * 3.0;
                p.hop = (n % 3) as f32 * 3.0;
                p.rose = (n % 2) as f32;
                p.beg = (n % 2) as f32;
                p.flip = if n % 9 == 8 { 1.0 } else { 0.0 };
                p.light = [0.4 + (n % 3) as f32 * 0.2, 0.7, 1.0].into();
                if i == 100 {
                    p.position.x = f32::NAN;
                }
                if i == 200 {
                    p.head_yaw = f32::INFINITY;
                }
                let enchanted = HeldItem {
                    enchanted: true,
                    ..held
                };
                MobDraw {
                    body: !look.invisible,
                    held: Some(if n.is_multiple_of(2) { held } else { enchanted }),
                    rose: Some(held),
                    mushrooms: (kind == MobKind::Mooshroom).then_some(held),
                    armour: Some(suit(i)),
                    crown: Some(HeadItem {
                        held,
                        skull: n.is_multiple_of(2),
                    }),
                    beam: (kind == MobKind::Guardian).then_some(MobBeam {
                        from: at,
                        to: at + Vec3::new(3.0, 1.0, 2.0),
                        progress: 0.6,
                        time: f,
                    }),
                    carried: (look.carried != 0).then_some(held),
                    ..MobDraw::new(p)
                }
            })
            .collect()
    }

    fn players(mesh: &mut EntityMesh, held: &HeldItem<'_>) {
        for i in 0..24 {
            let player = PlayerInstance {
                position: Vec3::new(i as f32, 64.0, 3.0),
                body_yaw: i as f32 * 23.0,
                pose: PlayerPose {
                    head_yaw: i as f32 * 31.0,
                    limb_swing: i as f32,
                    limb_amount: 0.7,
                    sneaking: i % 4 == 1,
                    ..PlayerPose::default()
                },
                model: if i % 2 == 0 {
                    SkinModel::Classic
                } else {
                    SkinModel::Slim
                },
                textured: i % 5 != 0,
                hurt: i % 3 == 0,
                death: if i == 7 { 0.5 } else { 0.0 },
                skin: None,
                cape: None,
                layers: SKIN_PARTS_ALL,
                local: false,
                armour: suit(i),
            };
            mesh.set_lamp([0.5, 0.6, 0.7]);
            mesh.set_ghost(i % 6 == 2);
            mesh.player_dressed(&player, Some(held), None);
            mesh.set_ghost(false);
            mesh.set_lamp([1.0; 3]);
        }
    }

    fn label(mesh: &mut EntityMesh, at: Vec3) {
        mesh.label(
            at,
            Vec3::X,
            Vec3::Y,
            12.0,
            [(b'a', 0.0), (b'b', 6.0)].into_iter(),
            false,
        );
    }

    fn layer_bytes(mesh: &EntityMesh, layer: usize) -> Vec<u8> {
        mesh.runs(layer)
            .flat_map(|run| bytemuck::cast_slice::<_, u8>(run).iter().copied())
            .collect()
    }

    fn assert_same(expected: &EntityMesh, actual: &EntityMesh) {
        for layer in 0..expected.batches.len() {
            let [a, b] = [expected, actual].map(|mesh| layer_bytes(mesh, layer));
            assert_eq!(a.len(), b.len(), "layer {layer}");
            let first = a.iter().zip(&b).position(|(a, b)| a != b);
            assert_eq!(first, None, "layer {layer} differs at this byte");
        }
    }

    #[test]
    fn a_crowd_built_fast_and_on_threads_matches_the_plain_way_vertex_for_vertex() {
        let model = model();
        let held = HeldItem {
            model: &model,
            enchanted: false,
            uv_shift: [0.0; 2],
            skull_skin: None,
            tints: [[0.5, 0.8, 0.3, 1.0]; 5],
        };
        let mobs = crowd(held);
        assert!(mobs.len() >= PARALLEL_FROM);
        for threads in [1, 4] {
            let mut plain = EntityMesh::reference();
            let mut fast = EntityMesh::default();
            let mut builder = MobCrowd::with_threads(threads);
            // Twice, so scratch meshes left over from the last frame show up.
            for _ in 0..2 {
                for mesh in [&mut plain, &mut fast] {
                    mesh.clear();
                    mesh.set_origin(IVec3::new(16, 0, -16));
                    mesh.set_glint_tint([0.2, 0.4, 0.6]);
                    players(mesh, &held);
                }
                for (i, mob) in mobs.iter().enumerate() {
                    mob.draw(&mut plain);
                    if i % 50 == 0 {
                        label(&mut plain, mob.mob.position);
                    }
                }
                for mob in mobs.iter().step_by(50) {
                    label(&mut fast, mob.mob.position);
                }
                builder.draw(&mut fast, &mobs);
                // Whatever follows the crowd, a second crowd included, stays behind it.
                for mesh in [&mut plain, &mut fast] {
                    players(mesh, &held);
                }
                for mob in mobs.iter().take(100) {
                    mob.draw(&mut plain);
                }
                builder.draw(&mut fast, &mobs[..100]);
                assert_same(&plain, &fast);
                assert_eq!(plain.quad_count(), fast.quad_count());
                assert!(plain.quad_count() > 10_000);
                assert!(plain.batches.iter().filter(|b| !b.is_empty()).count() >= 5);
            }
            assert_eq!(builder.pool.get().is_some_and(Option::is_some), threads > 1);
        }
    }

    #[test]
    fn the_list_of_a_frame_keeps_its_memory_for_the_next() {
        let mut builder = MobCrowd::with_threads(1);
        let mut list = builder.list();
        list.reserve(100);
        let (at, capacity) = (list.as_ptr().addr(), list.capacity());
        builder.recycle(list);
        let next = builder.list();
        assert_eq!((next.as_ptr().addr(), next.capacity()), (at, capacity));
    }

    #[test]
    fn a_small_crowd_starts_no_threads() {
        let mut builder = MobCrowd::with_threads(4);
        let mobs = vec![
            MobDraw::new(MobInstance::new(
                MobKind::Pig,
                MobLook::default(),
                Vec3::ZERO
            ));
            PARALLEL_FROM - 1
        ];
        let mut mesh = EntityMesh::default();
        builder.draw(&mut mesh, &mobs);
        assert!(!mesh.is_empty());
        assert!(builder.pool.get().is_none());
    }
}
