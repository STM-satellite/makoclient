use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use glam::Vec3;
use mako_world::{ColumnPos, SectionPos, World};

use crate::mesher::{Mesher, SectionMesh, SectionSnapshot, TerrainSettings, snapshot_section};
use crate::vertex::PackedVertex;
use crate::world_renderer::WorldRenderer;

const IN_FLIGHT_PER_WORKER: usize = 32;
pub const UPLOAD_BYTES_PER_FRAME: usize = 1 << 20;
const MAX_WORKERS: usize = 8;
const PARK_TIMEOUT: Duration = Duration::from_millis(250);
const SUBMIT_BUDGET: Duration = Duration::from_micros(1500);
const NEAR_FIRST: i32 = 12;
const DEMOTIONS_PER_POP: usize = 2048;

enum Job {
    Mesh {
        epoch: u64,
        snap: Box<SectionSnapshot>,
        settings: TerrainSettings,
        block_ids: bool,
    },
    Free(Box<SectionMesh>),
    Stop,
}

fn meshing_part(settings: TerrainSettings) -> (u8, bool, bool) {
    (
        settings.smooth_lighting,
        settings.fancy,
        settings.alternate_blocks,
    )
}

struct Outcome {
    epoch: u64,
    pos: SectionPos,
    mesh: SectionMesh,
}

type Mailbox = Arc<Mutex<VecDeque<Outcome>>>;

static WORKER_LIMIT: AtomicUsize = AtomicUsize::new(0);

pub fn set_worker_limit(limit: usize) {
    WORKER_LIMIT.store(limit, Ordering::Relaxed);
}

fn hardware_workers() -> usize {
    mako_sysmem::background::budget().min(MAX_WORKERS)
}

pub fn mesh_worker_count() -> usize {
    let hardware = hardware_workers();
    match WORKER_LIMIT.load(Ordering::Relaxed) {
        0 => hardware,
        limit => limit.min(hardware),
    }
}

type Rank = Reverse<(bool, u32, i32, i32, i32)>;

#[derive(Default)]
pub struct MeshQueue {
    pending: HashMap<SectionPos, bool>,
    order: BinaryHeap<Rank>,
    parked: HashSet<SectionPos>,
    park_times: VecDeque<(Instant, SectionPos)>,
    in_flight: HashSet<SectionPos>,
    ready: Vec<(u32, SectionPos, SectionMesh)>,
    arrived: VecDeque<Outcome>,
    taken: Vec<(SectionPos, bool)>,
    center: Option<[i32; 3]>,
    turns: u64,
    epoch: u64,
    settings: TerrainSettings,
    block_generation: Option<u64>,
    jobs: Option<Sender<Job>>,
    done: Option<Mailbox>,
    workers: Vec<JoinHandle<()>>,
}

fn section_of(eye: Vec3) -> [i32; 3] {
    [
        (eye.x.floor() as i32) >> 4,
        (eye.y.floor() as i32) >> 4,
        (eye.z.floor() as i32) >> 4,
    ]
}

fn rank(center: [i32; 3], pos: SectionPos) -> u32 {
    let d = [
        i64::from(pos.x) - i64::from(center[0]),
        i64::from(pos.y) - i64::from(center[1]),
        i64::from(pos.z) - i64::from(center[2]),
    ];
    u32::try_from(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).unwrap_or(u32::MAX)
}

fn entry(center: [i32; 3], pos: SectionPos, later: bool) -> Rank {
    Reverse((later, rank(center, pos), pos.x, pos.y, pos.z))
}

fn neighbours_loaded(world: &World, pos: SectionPos) -> bool {
    (-1..=1).all(|dz| {
        (-1..=1).all(|dx| {
            world
                .column(ColumnPos {
                    x: pos.x + dx,
                    z: pos.z + dz,
                })
                .is_some()
        })
    })
}

impl MeshQueue {
    pub fn push(&mut self, positions: &[SectionPos]) {
        let center = self.center.unwrap_or_default();
        for &pos in positions {
            self.parked.remove(&pos);
            if self.pending.insert(pos, false).is_none() {
                self.order.push(entry(center, pos, false));
            }
        }
    }

    /// The caller meshes these sections itself, so older results must not replace its meshes.
    pub fn supersede(&mut self, positions: &[SectionPos]) {
        for &pos in positions {
            if let Some(i) = self.ready.iter().position(|(_, at, _)| *at == pos) {
                let (_, _, mesh) = self.ready.swap_remove(i);
                self.discard(mesh);
            }
            if self.in_flight.contains(&pos) {
                self.push(&[pos]);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.pending.len() + self.parked.len() + self.in_flight.len() + self.ready.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn has_work_near(&self, center: ColumnPos, radius: i32) -> bool {
        self.has_work_where(|pos| {
            (pos.x - center.x).abs() <= radius && (pos.z - center.z).abs() <= radius
        })
    }

    pub fn has_work_where(&self, mut wanted: impl FnMut(SectionPos) -> bool) -> bool {
        self.pending.keys().any(|&pos| wanted(pos))
            || self.parked.iter().any(|&pos| wanted(pos))
            || self.in_flight.iter().any(|&pos| wanted(pos))
            || self.ready.iter().any(|(_, pos, _)| wanted(*pos))
    }

    pub fn clear(&mut self) {
        self.pending.clear();
        self.order.clear();
        self.parked.clear();
        self.park_times.clear();
        self.in_flight.clear();
        self.ready.clear();
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn follow(&mut self, eye: Vec3, turns: u64) {
        let center = section_of(eye);
        if self.center == Some(center) && self.turns == turns {
            return;
        }
        self.center = Some(center);
        self.turns = turns;
        let mut order = std::mem::take(&mut self.order).into_vec();
        order.clear();
        order.extend(self.pending.keys().map(|&pos| entry(center, pos, false)));
        self.order = BinaryHeap::from(order);
    }

    fn comes_first(&self, view: &WorldRenderer, pos: SectionPos) -> bool {
        let center = self.center.unwrap_or_default();
        ((pos.x - center[0]).abs() <= NEAR_FIRST && (pos.z - center[2]).abs() <= NEAR_FIRST)
            || view.sees(pos)
    }

    fn pop(&mut self, view: Option<&WorldRenderer>) -> Option<(SectionPos, bool)> {
        let center = self.center.unwrap_or_default();
        let mut demoted = 0;
        while let Some(Reverse((later, _, x, y, z))) = self.order.pop() {
            let pos = SectionPos { x, y, z };
            if !self.pending.contains_key(&pos) {
                continue;
            }
            if !later && view.is_some_and(|view| !self.comes_first(view, pos)) {
                self.order.push(entry(center, pos, true));
                demoted += 1;
                if demoted >= DEMOTIONS_PER_POP {
                    return None;
                }
                continue;
            }
            if let Some(forced) = self.pending.remove(&pos) {
                return Some((pos, forced));
            }
        }
        None
    }

    fn requeue(&mut self, pos: SectionPos, forced: bool) {
        let center = self.center.unwrap_or_default();
        if self.pending.insert(pos, forced).is_none() {
            self.order.push(entry(center, pos, false));
        }
    }

    pub fn take_nearest(&mut self, eye: Vec3, count: usize, out: &mut Vec<SectionPos>) {
        self.follow(eye, self.turns);
        for _ in 0..count {
            let Some((pos, _)) = self.pop(None) else {
                break;
            };
            out.push(pos);
        }
    }

    fn unpark_expired(&mut self, now: Instant) {
        while let Some(&(since, pos)) = self.park_times.front() {
            if now.duration_since(since) < PARK_TIMEOUT {
                break;
            }
            self.park_times.pop_front();
            if self.parked.remove(&pos) {
                self.requeue(pos, true);
            }
        }
    }

    fn ensure_workers(&mut self) {
        if self.jobs.is_some() {
            return;
        }
        let n = hardware_workers();
        let (job_tx, job_rx) = mpsc::channel();
        let done: Mailbox = Arc::default();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let mut workers = Vec::with_capacity(n);
        for i in 0..n {
            let job_rx = Arc::clone(&job_rx);
            let done = Arc::clone(&done);
            match std::thread::Builder::new()
                .name(format!("mako-mesh-{i}"))
                .spawn(move || {
                    mako_sysmem::background::lower_current_thread();
                    let mut mesher = Mesher::new();
                    loop {
                        let job = {
                            let lock = job_rx.lock().unwrap_or_else(PoisonError::into_inner);
                            lock.recv()
                        };
                        match job {
                            Ok(Job::Mesh {
                                epoch,
                                snap,
                                settings,
                                block_ids,
                            }) => {
                                let pos = snap.pos;
                                mesher.set_settings(settings);
                                mesher.set_block_ids(block_ids);
                                let slot = mako_sysmem::background::slot();
                                let mesh = mesher.mesh_snapshot(&snap);
                                drop(slot);
                                drop(snap);
                                done.lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .push_back(Outcome { epoch, pos, mesh });
                            }
                            Ok(Job::Free(mesh)) => drop(mesh),
                            Ok(Job::Stop) | Err(_) => break,
                        }
                    }
                }) {
                Ok(handle) => workers.push(handle),
                Err(err) => log::warn!("could not start a mesh worker: {err}"),
            }
        }
        if workers.is_empty() {
            return;
        }
        self.jobs = Some(job_tx);
        self.done = Some(done);
        self.workers = workers;
    }

    fn collect(&mut self) {
        let Some(done) = &self.done else {
            return;
        };
        std::mem::swap(
            &mut *done.lock().unwrap_or_else(PoisonError::into_inner),
            &mut self.arrived,
        );
        let center = self.center.unwrap_or_default();
        while let Some(outcome) = self.arrived.pop_front() {
            self.in_flight.remove(&outcome.pos);
            if outcome.epoch != self.epoch || self.pending.contains_key(&outcome.pos) {
                self.discard(outcome.mesh);
                continue;
            }
            let key = rank(center, outcome.pos);
            match self
                .ready
                .iter_mut()
                .find(|(_, pos, _)| *pos == outcome.pos)
            {
                Some(entry) => {
                    entry.0 = key;
                    let old = std::mem::replace(&mut entry.2, outcome.mesh);
                    self.discard(old);
                }
                None => self.ready.push((key, outcome.pos, outcome.mesh)),
            }
        }
    }

    fn discard(&self, mesh: SectionMesh) {
        if mesh.vertices.capacity() == 0 {
            return;
        }
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job::Free(Box::new(mesh)));
        }
    }

    fn upload(&mut self, renderer: &mut WorldRenderer, budget: Duration, start: Instant) -> usize {
        self.drain_ready(budget, start, UPLOAD_BYTES_PER_FRAME, |pos, mesh| {
            renderer.upload_section(pos, mesh);
        })
    }

    fn drain_ready(
        &mut self,
        budget: Duration,
        start: Instant,
        max_bytes: usize,
        mut apply: impl FnMut(SectionPos, &SectionMesh),
    ) -> usize {
        if self.ready.is_empty() {
            return 0;
        }
        self.ready.sort_unstable_by_key(|entry| Reverse(entry.0));
        let mut applied = 0;
        let mut bytes = 0;
        while let Some((_, pos, mesh)) = self.ready.pop() {
            bytes += mesh.vertices.len() * std::mem::size_of::<PackedVertex>();
            apply(pos, &mesh);
            self.discard(mesh);
            applied += 1;
            if bytes >= max_bytes || start.elapsed() >= budget {
                break;
            }
        }
        applied
    }

    fn submit(&mut self, world: &World, renderer: &mut WorldRenderer, now: Instant) {
        let Some(jobs) = self.jobs.clone() else {
            return;
        };
        let cap = mesh_worker_count() * IN_FLIGHT_PER_WORKER;
        let busy = self.in_flight.len() + self.ready.len();
        let want = cap.saturating_sub(busy);
        let mut taken = std::mem::take(&mut self.taken);
        let epoch = self.epoch;
        let mut sent = 0;
        let started = Instant::now();
        while sent < want && started.elapsed() < SUBMIT_BUDGET {
            let Some((pos, forced)) = self.pop(Some(renderer)) else {
                break;
            };
            if self.in_flight.contains(&pos) {
                taken.push((pos, forced));
                continue;
            }
            if !forced && !neighbours_loaded(world, pos) {
                if self.parked.insert(pos) {
                    self.park_times.push_back((now, pos));
                }
                continue;
            }
            let Some(snap) = snapshot_section(world, pos) else {
                renderer.update_section(pos, SectionMesh::default());
                continue;
            };
            let job = Job::Mesh {
                epoch,
                snap: Box::new(snap),
                settings: self.settings,
                block_ids: self.block_generation.is_some(),
            };
            if jobs.send(job).is_err() {
                taken.push((pos, forced));
                break;
            }
            self.in_flight.insert(pos);
            sent += 1;
        }
        for (pos, forced) in taken.drain(..) {
            self.requeue(pos, forced);
        }
        self.taken = taken;
    }

    pub fn pump(
        &mut self,
        world: &World,
        renderer: &mut WorldRenderer,
        eye: Vec3,
        budget: Duration,
    ) -> usize {
        let current = renderer.terrain_settings();
        // Disabling only removes an attribute: existing geometry and pending
        // jobs are still valid. Enabling needs fresh states for every section.
        let generation = renderer.block_generation();
        let rebuild_blocks = generation.is_some() && generation != self.block_generation;
        self.block_generation = generation;
        if rebuild_blocks || meshing_part(current) != meshing_part(self.settings) {
            self.epoch = self.epoch.wrapping_add(1);
            let mut stale: Vec<SectionPos> = renderer.resident_positions().collect();
            stale.extend(self.in_flight.iter().copied());
            for (_, pos, mesh) in std::mem::take(&mut self.ready) {
                stale.push(pos);
                self.discard(mesh);
            }
            self.push(&stale);
        }
        self.settings = current;
        if self.is_empty() {
            return 0;
        }
        profiling::scope!("mesh queue");
        self.ensure_workers();
        let start = Instant::now();
        self.follow(eye, renderer.view_turns());
        self.unpark_expired(start);
        self.collect();
        let applied = self.upload(renderer, budget, start);
        self.submit(world, renderer, start);
        applied
    }
}

impl Drop for MeshQueue {
    fn drop(&mut self) {
        if let Some(jobs) = self.jobs.take() {
            for _ in &self.workers {
                let _ = jobs.send(Job::Stop);
            }
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mako_world::{BlockState, Column, ColumnPos, Section, SectionPos, World};

    fn pos(x: i32) -> SectionPos {
        SectionPos { x, y: 0, z: 0 }
    }

    #[test]
    fn nearest_sections_come_first_and_duplicates_collapse() {
        let mut queue = MeshQueue::default();
        queue.push(&[pos(9), pos(1), pos(5), pos(1), pos(-3)]);
        assert_eq!(queue.len(), 4);
        let mut out = Vec::new();
        queue.take_nearest(Vec3::new(0.0, 8.0, 8.0), 2, &mut out);
        out.sort_by_key(|p| p.x);
        assert_eq!(out, vec![pos(-3), pos(1)]);
        let mut rest = Vec::new();
        queue.take_nearest(Vec3::new(0.0, 8.0, 8.0), 10, &mut rest);
        rest.sort_by_key(|p| p.x);
        assert_eq!(rest, vec![pos(5), pos(9)]);
        assert!(queue.is_empty());
    }

    #[test]
    fn work_near_counts_only_the_square_around_the_center() {
        let mut queue = MeshQueue::default();
        queue.push(&[SectionPos { x: 5, y: 3, z: -2 }]);
        let center = ColumnPos { x: 0, z: 0 };
        assert!(queue.has_work_near(center, 5));
        assert!(!queue.has_work_near(center, 4));
    }

    #[test]
    fn order_follows_the_given_eye() {
        let mut queue = MeshQueue::default();
        queue.push(&[pos(-50), pos(50)]);
        let mut out = Vec::new();
        queue.take_nearest(Vec3::new(800.0, 8.0, 8.0), 1, &mut out);
        assert_eq!(out, vec![pos(50)]);
    }

    #[test]
    fn worker_count_leaves_a_core_for_drawing() {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let workers = mesh_worker_count();
        assert!(workers >= 1);
        assert!(workers <= 8);
        if cores >= 2 {
            assert!(workers < cores);
        }
    }

    #[test]
    fn the_worker_limit_caps_the_count_and_zero_means_auto() {
        let hardware = hardware_workers();
        set_worker_limit(1);
        assert_eq!(mesh_worker_count(), 1);
        set_worker_limit(hardware + 10);
        assert_eq!(mesh_worker_count(), hardware);
        set_worker_limit(0);
        assert_eq!(mesh_worker_count(), hardware);
    }

    fn heavy_mesh(vertices: usize) -> SectionMesh {
        SectionMesh {
            vertices: vec![bytemuck::Zeroable::zeroed(); vertices],
            ..SectionMesh::default()
        }
    }

    #[test]
    fn a_burst_of_ready_meshes_uploads_within_the_byte_budget_nearest_first() {
        let mut queue = MeshQueue::default();
        let per_mesh = 10_000 * std::mem::size_of::<PackedVertex>();
        for x in 0..500 {
            queue.ready.push((x as u32, pos(x), heavy_mesh(10_000)));
        }
        let mut order = Vec::new();
        let mut frames = 0;
        while !queue.ready.is_empty() {
            let mut bytes = 0;
            let applied = queue.drain_ready(
                Duration::from_secs(3600),
                Instant::now(),
                UPLOAD_BYTES_PER_FRAME,
                |p, mesh| {
                    bytes += mesh.vertices.len() * std::mem::size_of::<PackedVertex>();
                    order.push(p.x);
                },
            );
            assert!(applied >= 1);
            assert!(bytes < UPLOAD_BYTES_PER_FRAME + per_mesh);
            frames += 1;
        }
        assert!(frames > 1);
        assert_eq!(order.len(), 500);
        assert!(order.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn one_oversized_mesh_still_uploads() {
        let mut queue = MeshQueue::default();
        queue
            .ready
            .push((0, pos(0), heavy_mesh(UPLOAD_BYTES_PER_FRAME)));
        let applied = queue.drain_ready(Duration::from_secs(3600), Instant::now(), 1, |_, _| {});
        assert_eq!(applied, 1);
    }

    #[test]
    fn older_results_do_not_replace_a_mesh_made_by_the_caller() {
        let done = Mailbox::default();
        let mut queue = MeshQueue::default();
        queue.done = Some(Arc::clone(&done));
        queue.ready.push((0, pos(1), heavy_mesh(4)));
        queue.ready.push((1, pos(2), heavy_mesh(4)));
        queue.in_flight.extend([pos(3), pos(4)]);
        queue.supersede(&[pos(1), pos(3), pos(9)]);
        done.lock().unwrap().extend([3, 4].map(|x| Outcome {
            epoch: 0,
            pos: pos(x),
            mesh: heavy_mesh(4),
        }));
        queue.collect();
        let mut ready: Vec<i32> = queue.ready.iter().map(|(_, pos, _)| pos.x).collect();
        ready.sort_unstable();
        assert_eq!(ready, [2, 4]);
        let pending: Vec<_> = queue.pending.keys().copied().collect();
        assert_eq!(pending, [pos(3)]);
    }

    fn stone_world() -> World {
        let mut world = World::new();
        let mut section = Section::empty();
        section.set(0, 0, 0, BlockState::new(1, 0));
        let mut column = Column::empty();
        column.sections[0] = Some(section);
        world.insert_column(ColumnPos { x: 0, z: 0 }, column);
        world
    }

    #[test]
    fn snapshot_mesh_matches_a_direct_mesh() {
        let world = stone_world();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let snap = snapshot_section(&world, pos).unwrap();
        let from_snap = Mesher::new().mesh_snapshot(&snap);
        let direct = Mesher::new().mesh_section(&world, pos);
        assert_eq!(from_snap, direct);
        assert!(!from_snap.is_empty());
    }

    fn noop_renderer() -> WorldRenderer {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions {
                    enable: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).unwrap();
        let queue = crate::queue_gate::GatedQueue::new(queue, Default::default());
        let uniforms = crate::frame_uniforms::FrameUniforms::new(&device);
        WorldRenderer::new(
            &device,
            &queue,
            &uniforms,
            &crate::checker_atlas(),
            wgpu::TextureFormat::Bgra8UnormSrgb,
            adapter.get_info().device_type,
            false,
        )
    }

    fn drain(queue: &mut MeshQueue, world: &World, renderer: &mut WorldRenderer) {
        let eye = Vec3::new(8.0, 8.0, 8.0);
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            queue.pump(world, renderer, eye, Duration::from_millis(20));
            if queue.is_empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("mesh queue did not drain");
    }

    #[test]
    fn enabling_block_ids_rebuilds_resident_and_in_flight_meshes() {
        let world = stone_square(2);
        let mut renderer = noop_renderer();
        let mut queue = MeshQueue::default();
        queue.push(&[pos(0)]);
        drain(&mut queue, &world, &mut renderer);
        queue.push(&[pos(1)]);
        queue.pump(&world, &mut renderer, Vec3::ZERO, Duration::ZERO);
        assert!(queue.in_flight.contains(&pos(1)));
        let epoch = queue.epoch;
        renderer.set_entity_table(Some(vec![42; 64].into_boxed_slice()));
        drain(&mut queue, &world, &mut renderer);
        assert_ne!(queue.epoch, epoch);
        assert!(renderer.contains_section(pos(0)));
        assert!(renderer.contains_section(pos(1)));
        assert!(queue.block_generation.is_some());
        let epoch = queue.epoch;
        renderer.set_entity_table(None);
        renderer.set_entity_table(Some(vec![43; 64].into_boxed_slice()));
        drain(&mut queue, &world, &mut renderer);
        assert_ne!(queue.epoch, epoch);
        renderer.set_entity_table(None);
        drain(&mut queue, &world, &mut renderer);
        assert!(queue.block_generation.is_none());
    }

    #[test]
    fn changing_meshing_settings_remeshes_resident_sections() {
        let world = stone_world();
        let mut renderer = noop_renderer();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let mut queue = MeshQueue::default();
        queue.push(&[pos]);
        drain(&mut queue, &world, &mut renderer);
        assert!(renderer.contains_section(pos));

        renderer.set_terrain_settings(TerrainSettings {
            smooth_lighting: 0,
            ..TerrainSettings::default()
        });
        queue.pump(
            &world,
            &mut renderer,
            Vec3::new(8.0, 8.0, 8.0),
            Duration::ZERO,
        );
        assert!(!queue.is_empty());
    }

    #[test]
    fn changing_meshing_settings_remeshes_sections_still_in_flight() {
        let world = stone_square(1);
        let mut renderer = noop_renderer();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let eye = Vec3::new(8.0, 8.0, 8.0);
        let mut queue = MeshQueue::default();
        queue.push(&[pos]);
        queue.pump(&world, &mut renderer, eye, Duration::ZERO);
        assert!(queue.in_flight.contains(&pos));
        assert!(!renderer.contains_section(pos));

        renderer.set_terrain_settings(TerrainSettings {
            smooth_lighting: 0,
            ..TerrainSettings::default()
        });
        drain(&mut queue, &world, &mut renderer);
        assert!(renderer.contains_section(pos));
    }

    fn stone_square(radius: i32) -> World {
        let mut world = World::new();
        for z in -radius..=radius {
            for x in -radius..=radius {
                let mut section = Section::empty();
                section.set(0, 0, 0, BlockState::new(1, 0));
                let mut column = Column::empty();
                column.sections[0] = Some(section);
                world.insert_column(ColumnPos { x, z }, column);
            }
        }
        world
    }

    #[test]
    fn a_section_waits_for_its_neighbours_then_meshes_anyway() {
        let world = stone_world();
        let mut renderer = noop_renderer();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let mut queue = MeshQueue::default();
        queue.push(&[pos]);
        queue.pump(&world, &mut renderer, Vec3::ZERO, Duration::ZERO);
        assert!(queue.parked.contains(&pos));
        assert!(queue.in_flight.is_empty());
        drain(&mut queue, &world, &mut renderer);
        assert!(renderer.contains_section(pos));
    }

    #[test]
    fn a_section_with_all_neighbours_is_meshed_at_once() {
        let world = stone_square(1);
        let mut renderer = noop_renderer();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let mut queue = MeshQueue::default();
        queue.push(&[pos]);
        queue.pump(&world, &mut renderer, Vec3::ZERO, Duration::ZERO);
        assert!(queue.parked.is_empty());
        assert!(queue.in_flight.contains(&pos));
    }

    #[test]
    fn a_new_column_wakes_a_parked_section() {
        let world = stone_world();
        let mut renderer = noop_renderer();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let mut queue = MeshQueue::default();
        queue.push(&[pos]);
        queue.pump(&world, &mut renderer, Vec3::ZERO, Duration::ZERO);
        assert!(queue.parked.contains(&pos));
        let world = stone_square(1);
        queue.push(&[pos]);
        queue.pump(&world, &mut renderer, Vec3::ZERO, Duration::ZERO);
        assert!(!queue.parked.contains(&pos));
        assert!(queue.in_flight.contains(&pos));
    }

    #[test]
    fn sections_in_view_come_before_nearer_sections_behind() {
        let mut renderer = noop_renderer();
        let mut uniforms = crate::frame_uniforms::FrameUniforms::new(&renderer.device_for_tests());
        let eye = Vec3::new(8.0, 8.0, 8.0);
        let view = glam::Mat4::perspective_rh(1.22, 16.0 / 9.0, 0.05, 2000.0)
            * glam::Mat4::look_to_rh(eye, Vec3::NEG_Z, Vec3::Y);
        renderer.prepare(&mut uniforms, &view, eye);
        let ahead = SectionPos { x: 0, y: 0, z: -30 };
        let behind = SectionPos { x: 0, y: 0, z: 20 };
        let mut queue = MeshQueue::default();
        queue.follow(eye, renderer.view_turns());
        queue.push(&[behind, ahead]);
        assert_eq!(queue.pop(Some(&renderer)).map(|(pos, _)| pos), Some(ahead));
        assert_eq!(queue.pop(Some(&renderer)).map(|(pos, _)| pos), Some(behind));
        assert_eq!(queue.pop(Some(&renderer)), None);
    }

    #[test]
    fn sections_ahead_stay_visible_far_from_the_world_centre() {
        // A practice server arena 900,000 blocks out: the absolute f32 frustum
        // threw every section away for one frame in about a fifth of views.
        let mut renderer = noop_renderer();
        let mut uniforms = crate::frame_uniforms::FrameUniforms::new(&renderer.device_for_tests());
        let eye = glam::DVec3::new(898_699.591, 93.62, 898_745.565);
        let origin = eye.floor().as_ivec3();
        let offset = (eye - origin.as_dvec3()).as_vec3();
        let projection = glam::Mat4::perspective_rh(1.22, 1.4, 0.05, 1200.0);
        for step in 0..360 {
            let yaw = (step as f32).to_radians();
            let dir = Vec3::new(-yaw.sin(), -0.1, yaw.cos()).normalize();
            let relative = projection * glam::Mat4::look_to_rh(offset, dir, Vec3::Y);
            let absolute = projection * glam::Mat4::look_to_rh(eye.as_vec3(), dir, Vec3::Y);
            renderer.set_relative_view(Some(crate::world_renderer::RelativeView {
                view_proj: relative,
                origin,
                eye: offset,
            }));
            renderer.prepare(&mut uniforms, &absolute, eye.as_vec3());
            let ahead = eye + dir.as_dvec3() * 20.0;
            let section = SectionPos {
                x: (ahead.x / 16.0).floor() as i32,
                y: (ahead.y / 16.0).floor() as i32,
                z: (ahead.z / 16.0).floor() as i32,
            };
            assert!(renderer.sees(section), "yaw {step}: {section:?} culled");
        }
    }

    #[test]
    fn a_small_turn_ranks_the_newly_visible_sections_first() {
        let mut renderer = noop_renderer();
        let mut uniforms = crate::frame_uniforms::FrameUniforms::new(&renderer.device_for_tests());
        let eye = Vec3::new(8.0, 8.0, 8.0);
        let look = |dir: Vec3| {
            glam::Mat4::perspective_rh(1.22, 16.0 / 9.0, 0.05, 2000.0)
                * glam::Mat4::look_to_rh(eye, dir, Vec3::Y)
        };
        renderer.prepare(&mut uniforms, &look(Vec3::NEG_Z), eye);
        let side = SectionPos {
            x: 17,
            y: 0,
            z: -10,
        };
        let ahead = SectionPos { x: 0, y: 0, z: -30 };
        let later = SectionPos { x: 0, y: 0, z: -31 };
        let mut queue = MeshQueue::default();
        queue.follow(eye, renderer.view_turns());
        queue.push(&[side, ahead]);
        assert_eq!(queue.pop(Some(&renderer)).map(|(pos, _)| pos), Some(ahead));
        assert!(!renderer.sees(side));
        let turn = 9f32.to_radians();
        renderer.prepare(
            &mut uniforms,
            &look(Vec3::new(turn.sin(), 0.0, -turn.cos())),
            eye,
        );
        assert!(renderer.sees(side));
        queue.follow(eye, renderer.view_turns());
        queue.push(&[later]);
        assert_eq!(queue.pop(Some(&renderer)).map(|(pos, _)| pos), Some(side));
        assert_eq!(queue.pop(Some(&renderer)).map(|(pos, _)| pos), Some(later));
    }

    #[test]
    fn mipmap_only_change_does_not_remesh() {
        let world = stone_world();
        let mut renderer = noop_renderer();
        let pos = SectionPos { x: 0, y: 0, z: 0 };
        let mut queue = MeshQueue::default();
        queue.push(&[pos]);
        drain(&mut queue, &world, &mut renderer);

        renderer.set_terrain_settings(TerrainSettings {
            mipmap_levels: 0,
            ..TerrainSettings::default()
        });
        queue.pump(
            &world,
            &mut renderer,
            Vec3::new(8.0, 8.0, 8.0),
            Duration::ZERO,
        );
        assert!(queue.is_empty());
    }
}
