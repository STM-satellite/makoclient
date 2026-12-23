use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec3};
use rayon::prelude::*;

use crate::deferred::Deferred;
use crate::frame_uniforms::{FrameUniforms, Slot};
use crate::gpu_timing::Readback;
use crate::queue_gate::GatedQueue;

pub const RECORD_BYTES: u64 = 128;
const COMMAND_BYTES: u64 = 20;
const ENTRY_BYTES: u64 = 16;
const STAT_WORDS: u64 = 4;
const GROUP: u32 = 256;
const PAGE_GROUP: u32 = 64;
const RUN: u32 = 32;
const HIZ_GROUP: u32 = 8;
const MIN_SLOTS: u32 = 4096;
const MIN_PAGES: u32 = 8;
const DRAWS_PER_SECTION: u32 = 4;
const COMMAND_SLACK: u32 = 256;
const LIST_SLACK: u32 = 64;
const STATS_EVERY: u64 = 8;
const STAT_SLOTS: usize = 4;
const FREE: u8 = 0;
const IN_FLIGHT: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;
const NO_PAGE: u32 = u32::MAX;
const SORT_EVERY: Duration = Duration::from_millis(250);
const HIZ_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
const HIZ_MAX_LEVELS: usize = 16;
const SINGLE: usize = 2;
const PROBE_EVERY: Duration = Duration::from_secs(1);
const OCCLUDED_SHARE: u32 = 8;

type LevelSizes = [[u32; 4]; HIZ_MAX_LEVELS / 2];

fn hiz_level_sizes(depth: (u32, u32)) -> Vec<(u32, u32)> {
    let base = (depth.0.div_ceil(2).max(1), depth.1.div_ceil(2).max(1));
    let levels = (32 - base.0.max(base.1).leading_zeros()) as usize;
    (0..levels.min(HIZ_MAX_LEVELS))
        .map(|mip| ((base.0 >> mip).max(1), (base.1 >> mip).max(1)))
        .collect()
}

fn pack_level_sizes(sizes: &[(u32, u32)]) -> LevelSizes {
    let mut packed = [[0; 4]; HIZ_MAX_LEVELS / 2];
    for (mip, &(width, height)) in sizes.iter().take(HIZ_MAX_LEVELS).enumerate() {
        let at = mip % 2 * 2;
        packed[mip / 2][at] = width;
        packed[mip / 2][at + 1] = height;
    }
    packed
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
pub struct Record {
    pub min: [f32; 3],
    pub page: u32,
    pub offset: u32,
    pub counts: [u32; 3],
    pub faces: [u32; 21],
    pub bounds: [u32; 2],
    pub pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    view_proj: [[f32; 4]; 4],
    planes: [[f32; 4]; 6],
    eye: [f32; 4],
    origin: [f32; 4],
    eye_chunk: [i32; 4],
    hiz: [u32; 4],
    pages: [u32; 4],
    levels: LevelSizes,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CullStats {
    pub visible: u32,
    pub occluded: u32,
    pub draws: u32,
    pub quads: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OcclusionGate {
    on: bool,
    off_since: Instant,
}

impl OcclusionGate {
    fn new(now: Instant) -> Self {
        Self {
            on: true,
            off_since: now,
        }
    }

    fn wanted(&mut self, now: Instant) -> bool {
        if !self.on && now.duration_since(self.off_since) >= PROBE_EVERY {
            self.on = true;
        }
        self.on
    }

    fn measured(&mut self, stats: CullStats, now: Instant) {
        let tested = stats.visible.saturating_add(stats.occluded);
        if stats.occluded.saturating_mul(OCCLUDED_SHARE) <= tested {
            self.on = false;
            self.off_since = now;
        }
    }
}

struct Hiz {
    size: (u32, u32),
    levels: u32,
    sizes: Vec<(u32, u32)>,
    full: wgpu::TextureView,
    steps: Vec<HizStep>,
}

struct HizStep {
    reduce: usize,
    bind_group: wgpu::BindGroup,
    size: (u32, u32),
}

fn hiz_steps(levels: usize) -> Vec<(usize, usize)> {
    let mut steps = Vec::new();
    let mut mip = 0;
    while mip < levels {
        let pair = mip + 1 < levels;
        let reduce = usize::from(mip > 0) + if pair { 2 } else { 0 };
        steps.push((reduce, mip));
        mip += if pair { 2 } else { 1 };
    }
    steps
}

struct StatSlot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    occlusion: bool,
}

struct Kernels {
    test: [Deferred<wgpu::ComputePipeline>; 3],
    scan_blocks: Deferred<wgpu::ComputePipeline>,
    scan_pages: [Deferred<wgpu::ComputePipeline>; 3],
    write: [Deferred<wgpu::ComputePipeline>; 3],
}

pub struct GpuCull {
    device: wgpu::Device,
    kernels: Kernels,
    layout: wgpu::BindGroupLayout,
    reduce: [Deferred<wgpu::ComputePipeline>; 4],
    reduce_layouts: [wgpu::BindGroupLayout; 4],
    records: wgpu::Buffer,
    visible: wgpu::Buffer,
    places: wgpu::Buffer,
    pub(crate) commands: wgpu::Buffer,
    pub(crate) counts: wgpu::Buffer,
    entries: wgpu::Buffer,
    blocks: wgpu::Buffer,
    slot_cap: u32,
    page_cap: u32,
    command_cap: u32,
    entry_cap: u32,
    blocks_used: u32,
    sections: Vec<[u32; 2]>,
    place: Vec<[u32; 2]>,
    place_dirty: bool,
    lists: Vec<Vec<u32>>,
    unsorted: Vec<bool>,
    list_at: Vec<u32>,
    list_place: Vec<[u32; 2]>,
    list_dirty: bool,
    mins: Vec<Vec3>,
    sort_eye: Vec3,
    sort_section: IVec3,
    last_eye: Vec3,
    sort_now: bool,
    sorted_at: Instant,
    sort_entries: Vec<[u32; 4]>,
    info: Vec<[u32; 8]>,
    hiz: Option<Hiz>,
    bind_group: Option<wgpu::BindGroup>,
    slots: u32,
    pages: u32,
    occlusion: bool,
    gate: OcclusionGate,
    frame: u64,
    stat_slots: Vec<StatSlot>,
    stats: CullStats,
    changes: AtomicU64,
    pending: Option<(Params, u64)>,
    culled: Option<(Params, u64)>,
    run: bool,
}

fn storage(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | usage,
        mapped_at_creation: false,
    })
}

fn storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn store_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: HIZ_FORMAT,
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    }
}

fn shader_module(
    device: &wgpu::Device,
    source: wgpu::ShaderModuleDescriptor<'static>,
) -> Deferred<wgpu::ShaderModule> {
    let device = device.clone();
    Deferred::after_first_frame(move || device.create_shader_module(source))
}

fn compute_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    module: &Deferred<wgpu::ShaderModule>,
    entry: &'static str,
    phase: Option<f64>,
) -> Deferred<wgpu::ComputePipeline> {
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(entry),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    let (device, module) = (device.clone(), module.clone());
    Deferred::after_first_frame(move || {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: phase.map(|phase| ("phase", phase)).as_slice(),
                ..Default::default()
            },
            cache: None,
        })
    })
}

pub fn supported(features: wgpu::Features) -> bool {
    features.contains(
        wgpu::Features::MULTI_DRAW_INDIRECT_COUNT | wgpu::Features::INDIRECT_FIRST_INSTANCE,
    )
}

fn buffer(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

fn distance_key(min: Vec3, eye: Vec3) -> u32 {
    (min + Vec3::splat(8.0) - eye).length_squared().to_bits()
}

fn section_of(eye: Vec3) -> IVec3 {
    (eye / 16.0).floor().as_ivec3()
}

impl GpuCull {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = shader_module(device, wgpu::include_wgsl!("cull.wgsl"));
        let uniform = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size_of::<Params>() as u64),
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cull"),
            entries: &[
                uniform,
                storage_entry(1, true),
                storage_entry(2, false),
                storage_entry(3, true),
                storage_entry(4, false),
                storage_entry(5, false),
                texture_entry(6, wgpu::TextureSampleType::Float { filterable: false }),
                storage_entry(7, false),
                storage_entry(8, false),
            ],
        });
        let phased = |entry| {
            [0.0, 1.0, 2.0]
                .map(|phase| compute_pipeline(device, &layout, &module, entry, Some(phase)))
        };
        let kernels = Kernels {
            test: phased("test"),
            scan_blocks: compute_pipeline(device, &layout, &module, "scan_blocks", None),
            scan_pages: phased("scan_pages"),
            write: phased("write"),
        };
        let hiz_module = shader_module(device, wgpu::include_wgsl!("hiz.wgsl"));
        let depth_source = texture_entry(0, wgpu::TextureSampleType::Depth);
        let finer_source = texture_entry(1, wgpu::TextureSampleType::Float { filterable: false });
        let reduce_layouts = [
            ("hiz from depth", vec![depth_source, store_entry(2)]),
            ("hiz from finer", vec![finer_source, store_entry(2)]),
            (
                "hiz pair from depth",
                vec![depth_source, store_entry(2), store_entry(3)],
            ),
            (
                "hiz pair from finer",
                vec![finer_source, store_entry(2), store_entry(3)],
            ),
        ]
        .map(|(label, entries)| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries,
            })
        });
        let reducers = [
            "from_depth",
            "from_finer",
            "pair_from_depth",
            "pair_from_finer",
        ];
        let reduce = std::array::from_fn(|i| {
            compute_pipeline(device, &reduce_layouts[i], &hiz_module, reducers[i], None)
        });
        let stat_slots = (0..STAT_SLOTS)
            .map(|_| StatSlot {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("cull stats"),
                    size: STAT_WORDS * 4,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                state: Arc::new(AtomicU8::new(FREE)),
                occlusion: false,
            })
            .collect();
        let mut cull = Self {
            device: device.clone(),
            kernels,
            layout,
            reduce,
            reduce_layouts,
            records: storage(device, "cull records", 16, wgpu::BufferUsages::empty()),
            visible: storage(device, "cull visible", 16, wgpu::BufferUsages::empty()),
            places: storage(device, "cull pages", 16, wgpu::BufferUsages::empty()),
            commands: storage(device, "cull draws", 16, wgpu::BufferUsages::INDIRECT),
            counts: storage(device, "cull counts", 16, wgpu::BufferUsages::INDIRECT),
            entries: storage(device, "cull entries", 16, wgpu::BufferUsages::empty()),
            blocks: storage(device, "cull blocks", 16, wgpu::BufferUsages::empty()),
            slot_cap: 0,
            page_cap: 0,
            command_cap: 0,
            entry_cap: 0,
            blocks_used: 0,
            sections: Vec::new(),
            place: Vec::new(),
            place_dirty: true,
            lists: Vec::new(),
            unsorted: Vec::new(),
            list_at: Vec::new(),
            list_place: Vec::new(),
            list_dirty: true,
            mins: Vec::new(),
            sort_eye: Vec3::NAN,
            sort_section: IVec3::MAX,
            last_eye: Vec3::NAN,
            sort_now: true,
            sorted_at: Instant::now(),
            sort_entries: Vec::new(),
            info: Vec::new(),
            hiz: None,
            bind_group: None,
            slots: 0,
            pages: 0,
            occlusion: true,
            gate: OcclusionGate::new(Instant::now()),
            frame: 0,
            stat_slots,
            stats: CullStats::default(),
            changes: AtomicU64::new(0),
            pending: None,
            culled: None,
            run: true,
        };
        cull.grow_pages(MIN_PAGES);
        cull.grow_slots(MIN_SLOTS);
        cull
    }

    pub fn needs_slots(&self, slots: u32) -> bool {
        slots > self.slot_cap
    }

    fn changed(&self) {
        self.changes.fetch_add(1, Ordering::Relaxed);
    }

    pub fn grow_slots(&mut self, slots: u32) {
        self.changed();
        let cap = slots.max(MIN_SLOTS).next_power_of_two();
        self.slot_cap = cap;
        self.records = storage(
            &self.device,
            "cull records",
            u64::from(cap) * RECORD_BYTES,
            wgpu::BufferUsages::empty(),
        );
        self.visible = storage(
            &self.device,
            "cull visible",
            u64::from(cap) * 4,
            wgpu::BufferUsages::empty(),
        );
        self.bind_group = None;
    }

    fn grow_pages(&mut self, pages: u32) {
        let cap = pages.max(MIN_PAGES).next_power_of_two();
        if cap <= self.page_cap {
            return;
        }
        self.changed();
        self.info.clear();
        self.page_cap = cap;
        self.sections.resize(cap as usize, [0; 2]);
        self.lists.resize_with(cap as usize, Vec::new);
        self.unsorted.resize(cap as usize, true);
        self.list_place.resize(cap as usize, [0; 2]);
        self.list_dirty = true;
        self.place = vec![[0; 2]; 2 * cap as usize];
        self.places = storage(
            &self.device,
            "cull pages",
            u64::from(cap) * 32,
            wgpu::BufferUsages::empty(),
        );
        self.counts = storage(
            &self.device,
            "cull counts",
            (STAT_WORDS + 4 * u64::from(cap)) * 4,
            wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_SRC,
        );
        self.place_dirty = true;
        self.bind_group = None;
    }

    pub fn records(&self) -> &wgpu::Buffer {
        &self.records
    }

    pub fn write_record(&self, queue: &GatedQueue, slot: u32, record: &Record) {
        self.changed();
        queue.write_buffer(
            &self.records,
            u64::from(slot) * RECORD_BYTES,
            bytemuck::bytes_of(record),
        );
    }

    pub fn add_section(
        &mut self,
        queue: &GatedQueue,
        slot: u32,
        page: u32,
        counts: [u32; 3],
        min: Vec3,
    ) {
        if counts[0] + counts[1] == 0 {
            return;
        }
        self.changed();
        self.grow_pages(page + 1);
        let entry = &mut self.sections[page as usize];
        for (kind, sections) in entry.iter_mut().enumerate() {
            if counts[kind] == 0 {
                continue;
            }
            *sections += 1;
            let place = self.place[kind * self.page_cap as usize + page as usize];
            if *sections * DRAWS_PER_SECTION > place[1] {
                self.place_dirty = true;
            }
        }
        if self.list_at.len() <= slot as usize {
            self.list_at.resize(slot as usize + 1, u32::MAX);
            self.mins.resize(slot as usize + 1, Vec3::ZERO);
        }
        self.mins[slot as usize] = min;
        let list = &mut self.lists[page as usize];
        let at = list.len() as u32;
        self.list_at[slot as usize] = at;
        list.push(slot);
        self.unsorted[page as usize] = true;
        let [start, room] = self.list_place[page as usize];
        if at >= room {
            self.list_dirty = true;
        } else if !self.list_dirty {
            self.write_entry(queue, start + at, slot);
        }
    }

    pub fn remove_section(&mut self, queue: &GatedQueue, slot: u32, page: u32, counts: [u32; 3]) {
        if counts[0] + counts[1] == 0 {
            return;
        }
        self.changed();
        let entry = &mut self.sections[page as usize];
        for (kind, sections) in entry.iter_mut().enumerate() {
            if counts[kind] != 0 {
                *sections = sections.saturating_sub(1);
            }
        }
        let Some(at) = self.list_at.get_mut(slot as usize) else {
            return;
        };
        let at = std::mem::replace(at, u32::MAX);
        let list = &mut self.lists[page as usize];
        if at as usize >= list.len() {
            return;
        }
        list.swap_remove(at as usize);
        if let Some(&moved) = list.get(at as usize) {
            self.list_at[moved as usize] = at;
            if !self.list_dirty {
                self.write_entry(queue, self.list_place[page as usize][0] + at, moved);
            }
        }
        self.unsorted[page as usize] = true;
    }

    fn write_entry(&self, queue: &GatedQueue, at: u32, slot: u32) {
        self.changed();
        queue.write_buffer(
            &self.entries,
            u64::from(at) * ENTRY_BYTES,
            bytemuck::bytes_of(&[slot, 0, 0, 0]),
        );
    }

    fn sort_lists(&mut self, queue: &GatedQueue, eye: Vec3) {
        let moved = eye != self.sort_eye;
        let section = section_of(eye);
        if moved && (section != self.sort_section || eye == self.last_eye) {
            self.sort_eye = eye;
            self.sort_section = section;
            self.unsorted.fill(true);
            self.sort_now = true;
        }
        self.last_eye = eye;
        let due = self.sort_now || self.sorted_at.elapsed() >= SORT_EVERY;
        if !due || !self.unsorted.contains(&true) {
            return;
        }
        self.sort_now = false;
        self.sorted_at = Instant::now();
        self.changed();
        let key_eye = self.sort_eye;
        let mins = &self.mins;
        self.lists
            .par_iter_mut()
            .zip(self.unsorted.par_iter())
            .filter(|(list, unsorted)| **unsorted && list.len() > 1)
            .for_each(|(list, _)| {
                list.sort_unstable_by_key(|&slot| {
                    (distance_key(mins[slot as usize], key_eye), slot)
                });
            });
        for page in 0..self.lists.len() {
            if !std::mem::replace(&mut self.unsorted[page], false) {
                continue;
            }
            let list = &self.lists[page];
            for (at, &slot) in list.iter().enumerate() {
                self.list_at[slot as usize] = at as u32;
            }
            let [start, room] = self.list_place[page];
            if room == 0 {
                continue;
            }
            self.sort_entries.clear();
            self.sort_entries
                .extend(list.iter().map(|&slot| [slot, 0, 0, 0]));
            queue.write_buffer(
                &self.entries,
                u64::from(start) * ENTRY_BYTES,
                bytemuck::cast_slice(&self.sort_entries),
            );
        }
    }

    fn lay_out(&mut self, queue: &GatedQueue) {
        let cap = self.page_cap as usize;
        if self.place_dirty {
            self.place_dirty = false;
            self.changed();
            let mut base = 0u32;
            for kind in 0..2 {
                for page in 0..cap {
                    let sections = self.sections[page][kind];
                    let room = if sections == 0 {
                        0
                    } else {
                        sections * DRAWS_PER_SECTION * 5 / 4 + COMMAND_SLACK
                    };
                    self.place[kind * cap + page] = [base, room];
                    base += room;
                }
            }
            if base > self.command_cap {
                self.command_cap = base.next_power_of_two();
                self.commands = storage(
                    &self.device,
                    "cull draws",
                    2 * u64::from(self.command_cap) * COMMAND_BYTES,
                    wgpu::BufferUsages::INDIRECT,
                );
                self.bind_group = None;
            }
        }
        if self.list_dirty {
            self.list_dirty = false;
            self.changed();
            let mut start = 0u32;
            for (page, list) in self.lists.iter().enumerate() {
                let room = if list.is_empty() {
                    0
                } else {
                    (list.len() as u32 * 5 / 4 + LIST_SLACK).next_multiple_of(GROUP)
                };
                self.list_place[page] = [start, room];
                start += room;
            }
            if start > self.entry_cap {
                self.entry_cap = start.next_power_of_two().max(GROUP);
                self.entries = storage(
                    &self.device,
                    "cull entries",
                    u64::from(self.entry_cap) * ENTRY_BYTES,
                    wgpu::BufferUsages::empty(),
                );
                self.blocks = storage(
                    &self.device,
                    "cull blocks",
                    u64::from(self.entry_cap / GROUP) * 16,
                    wgpu::BufferUsages::empty(),
                );
                self.bind_group = None;
            }
            self.blocks_used = start / GROUP;
            let mut blocks = vec![[NO_PAGE, 0, 0, 0]; (self.entry_cap / GROUP) as usize];
            for (page, [start, room]) in self.list_place.iter().enumerate() {
                for block in start / GROUP..(start + room) / GROUP {
                    blocks[block as usize][0] = page as u32;
                }
            }
            queue.write_buffer(&self.blocks, 0, bytemuck::cast_slice(&blocks));
            self.unsorted.fill(true);
            self.sort_now = true;
        }
        let before = self.info.len();
        for page in 0..self.pages as usize {
            let [start, _] = self.list_place[page];
            let [base0, room0] = self.place[page];
            let [base1, room1] = self.place[cap + page];
            self.info.push([
                start,
                self.lists[page].len() as u32,
                0,
                0,
                base0,
                room0,
                base1,
                room1,
            ]);
        }
        let (old, new) = self.info.split_at(before);
        if old != new {
            self.changed();
            if !new.is_empty() {
                queue.write_buffer(&self.places, 0, bytemuck::cast_slice(new));
            }
        }
        self.info.copy_within(before.., 0);
        self.info.truncate(self.info.len() - before);
    }

    pub fn set_depth(&mut self, depth: &wgpu::TextureView, width: u32, height: u32) {
        self.changed();
        let sizes = hiz_level_sizes((width, height));
        let levels = sizes.len() as u32;
        let size = sizes.first().copied().unwrap_or((1, 1));
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hiz"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HIZ_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let level = |mip: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: mip,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let views: Vec<wgpu::TextureView> = (0..levels).map(level).collect();
        let steps = hiz_steps(levels as usize)
            .into_iter()
            .map(|(reduce, mip)| {
                let source = match mip.checked_sub(1) {
                    None => wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    Some(finer) => wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&views[finer]),
                    },
                };
                let mut entries = vec![
                    source,
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&views[mip]),
                    },
                ];
                let last = if reduce >= 2 {
                    entries.push(wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&views[mip + 1]),
                    });
                    mip + 1
                } else {
                    mip
                };
                HizStep {
                    reduce,
                    bind_group: self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("hiz"),
                        layout: &self.reduce_layouts[reduce],
                        entries: &entries,
                    }),
                    size: sizes[last],
                }
            })
            .collect();
        self.hiz = Some(Hiz {
            size: (width, height),
            levels,
            sizes,
            full: texture.create_view(&Default::default()),
            steps,
        });
        self.bind_group = None;
    }

    pub fn has_depth(&self) -> bool {
        self.hiz.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        queue: &GatedQueue,
        uniforms: &mut FrameUniforms,
        view_proj: &Mat4,
        planes: [[f32; 4]; 6],
        eye: Vec3,
        origin: IVec3,
        relative_eye: Vec3,
        render_distance: Option<u32>,
        slots: u32,
        pages: u32,
        occlusion: bool,
    ) {
        self.grow_pages(pages);
        self.slots = slots;
        self.pages = pages;
        self.lay_out(queue);
        self.sort_lists(queue, eye);
        self.collect_stats();
        self.occlusion = occlusion && self.gate.wanted(Instant::now());
        let Some(hiz) = &self.hiz else {
            return;
        };
        if self.bind_group.is_none() {
            self.changed();
            self.bind_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cull"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniforms.binding(Slot::Cull, size_of::<Params>() as u64),
                    },
                    buffer(1, &self.records),
                    buffer(2, &self.visible),
                    buffer(3, &self.places),
                    buffer(4, &self.commands),
                    buffer(5, &self.counts),
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&hiz.full),
                    },
                    buffer(7, &self.entries),
                    buffer(8, &self.blocks),
                ],
            }));
        }
        let chunk = |v: f32| (v / 16.0).floor() as i32;
        let want_stats = (self.frame + 1).is_multiple_of(STATS_EVERY);
        let base_flags = u32::from(self.occlusion);
        let mut params = Params {
            view_proj: view_proj.to_cols_array_2d(),
            planes,
            eye: [relative_eye.x, relative_eye.y, relative_eye.z, 0.0],
            origin: [origin.x as f32, origin.y as f32, origin.z as f32, 0.0],
            eye_chunk: [
                chunk(eye.x),
                chunk(eye.z),
                render_distance.map_or(-1, |d| i32::try_from(d).unwrap_or(i32::MAX)),
                0,
            ],
            hiz: [
                hiz.size.0,
                hiz.size.1,
                hiz.levels,
                base_flags | (u32::from(want_stats) << 1),
            ],
            pages: [
                pages,
                self.page_cap,
                self.command_cap,
                self.blocks_used * GROUP,
            ],
            levels: pack_level_sizes(&hiz.sizes),
        };
        uniforms.set(Slot::Cull, bytemuck::bytes_of(&params));
        params.hiz[3] = base_flags;
        let key = (params, self.changes.load(Ordering::Relaxed));
        self.run = self.culled.is_none_or(|(p, c)| {
            c != key.1 || bytemuck::bytes_of(&p) != bytemuck::bytes_of(&params)
        });
        self.pending = Some(key);
    }

    pub fn runs(&self) -> bool {
        self.run
    }

    pub fn forget(&mut self) {
        self.culled = None;
        self.run = true;
    }

    fn select(&self, pass: &mut wgpu::ComputePass<'_>, phase: usize) {
        let Some(bind_group) = &self.bind_group else {
            return;
        };
        pass.set_bind_group(0, bind_group, &[]);
        let blocks = self.blocks_used.max(1);
        pass.set_pipeline(&self.kernels.test[phase]);
        pass.dispatch_workgroups(blocks, 1, 1);
        pass.set_pipeline(&self.kernels.scan_blocks);
        pass.dispatch_workgroups((blocks * (GROUP / RUN)).div_ceil(PAGE_GROUP), 1, 1);
        pass.set_pipeline(&self.kernels.scan_pages[phase]);
        pass.dispatch_workgroups(self.pages.div_ceil(PAGE_GROUP).max(1), 1, 1);
        pass.set_pipeline(&self.kernels.write[phase]);
        pass.dispatch_workgroups(blocks, 1, 1);
    }

    pub fn splits(&self) -> bool {
        self.occlusion
    }

    pub fn cull_early(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<Readback> {
        if self.bind_group.is_none() || !self.run {
            return None;
        }
        encoder.clear_buffer(&self.counts, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cull early"),
                timestamp_writes: None,
            });
            self.select(&mut pass, if self.occlusion { 0 } else { SINGLE });
        }
        if self.occlusion {
            return None;
        }
        self.finish(encoder)
    }

    pub fn cull_late(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<Readback> {
        let (Some(_), Some(hiz)) = (&self.bind_group, &self.hiz) else {
            return None;
        };
        if !self.run || !self.occlusion {
            return None;
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cull late"),
                timestamp_writes: None,
            });
            for step in &hiz.steps {
                pass.set_pipeline(&self.reduce[step.reduce]);
                pass.set_bind_group(0, &step.bind_group, &[]);
                pass.dispatch_workgroups(
                    step.size.0.div_ceil(HIZ_GROUP),
                    step.size.1.div_ceil(HIZ_GROUP),
                    1,
                );
            }
            self.select(&mut pass, 1);
        }
        self.finish(encoder)
    }

    fn finish(&mut self, encoder: &mut wgpu::CommandEncoder) -> Option<Readback> {
        self.culled = self.pending.take();
        self.frame += 1;
        if !self.frame.is_multiple_of(STATS_EVERY) {
            return None;
        }
        let occlusion = self.occlusion;
        let slot = self
            .stat_slots
            .iter_mut()
            .find(|slot| slot.state.load(Ordering::Acquire) == FREE)?;
        encoder.copy_buffer_to_buffer(&self.counts, 0, &slot.buffer, 0, STAT_WORDS * 4);
        slot.occlusion = occlusion;
        slot.state.store(IN_FLIGHT, Ordering::Release);
        Some(Readback::new(slot.buffer.clone(), slot.state.clone()))
    }

    fn collect_stats(&mut self) {
        for slot in &self.stat_slots {
            match slot.state.load(Ordering::Acquire) {
                READY => {}
                FAILED => {
                    slot.state.store(FREE, Ordering::Release);
                    continue;
                }
                _ => continue,
            }
            if let Ok(view) = slot.buffer.get_mapped_range(..STAT_WORDS * 4) {
                let words: &[u32] = bytemuck::cast_slice(&view);
                self.stats = CullStats {
                    visible: words[0],
                    occluded: words[1],
                    draws: words[2],
                    quads: words[3],
                };
                if slot.occlusion {
                    self.gate.measured(self.stats, Instant::now());
                }
            }
            slot.buffer.unmap();
            slot.state.store(FREE, Ordering::Release);
        }
    }

    #[cfg(test)]
    pub fn listed(&self, page: u32) -> &[u32] {
        &self.lists[page as usize]
    }

    pub fn stats(&self) -> CullStats {
        self.stats
    }

    pub fn draws(
        &self,
        kind: usize,
        phase: u32,
    ) -> impl Iterator<Item = (u32, u64, u64, u32)> + '_ {
        let cap = self.page_cap as usize;
        (0..self.pages as usize).filter_map(move |page| {
            let [base, room] = self.place[kind * cap + page];
            if room == 0 || self.sections[page][kind] == 0 {
                return None;
            }
            let command =
                (u64::from(phase) * u64::from(self.command_cap) + u64::from(base)) * COMMAND_BYTES;
            let count = (STAT_WORDS
                + ((u64::from(phase) * 2 + kind as u64) * cap as u64 + page as u64))
                * 4;
            Some((page as u32, command, count, room))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(visible: u32, occluded: u32) -> CullStats {
        CullStats {
            visible,
            occluded,
            ..Default::default()
        }
    }

    #[test]
    fn occlusion_stays_on_while_it_hides_enough() {
        let start = Instant::now();
        let mut gate = OcclusionGate::new(start);
        assert!(gate.wanted(start));
        gate.measured(sample(600, 400), start);
        assert!(gate.wanted(start + Duration::from_millis(10)));
        gate.measured(sample(70, 11), start);
        assert!(gate.wanted(start + Duration::from_millis(20)));
    }

    #[test]
    fn occlusion_turns_off_when_it_hides_almost_nothing() {
        let start = Instant::now();
        let mut gate = OcclusionGate::new(start);
        gate.measured(sample(280, 3), start);
        assert!(!gate.wanted(start));
        assert!(!gate.wanted(start + PROBE_EVERY / 2));
        let mut empty = OcclusionGate::new(start);
        empty.measured(sample(0, 0), start);
        assert!(!empty.wanted(start));
        let mut edge = OcclusionGate::new(start);
        edge.measured(sample(70, 10), start);
        assert!(!edge.wanted(start));
    }

    #[test]
    fn occlusion_is_probed_again_after_a_while() {
        let start = Instant::now();
        let mut gate = OcclusionGate::new(start);
        gate.measured(sample(280, 3), start);
        let probe = start + PROBE_EVERY;
        assert!(gate.wanted(probe));
        assert!(gate.wanted(probe));
        gate.measured(sample(300, 500), probe);
        assert!(gate.wanted(probe + PROBE_EVERY * 5));
        gate.measured(sample(300, 2), probe + PROBE_EVERY * 5);
        assert!(!gate.wanted(probe + PROBE_EVERY * 5));
        assert!(gate.wanted(probe + PROBE_EVERY * 6));
    }

    #[test]
    fn hiz_steps_build_two_levels_at_a_time() {
        assert_eq!(hiz_steps(1), vec![(0, 0)]);
        assert_eq!(hiz_steps(2), vec![(2, 0)]);
        assert_eq!(hiz_steps(5), vec![(2, 0), (3, 2), (1, 4)]);
        assert_eq!(hiz_steps(10), vec![(2, 0), (3, 2), (3, 4), (3, 6), (3, 8)]);
    }

    #[test]
    fn hiz_levels_follow_the_texture_mip_chain() {
        for depth in [
            (1600u32, 900u32),
            (1280, 720),
            (1920, 1080),
            (3840, 2160),
            (854, 480),
            (1281, 721),
            (64, 48),
            (3, 5),
            (2, 1),
            (1, 1),
        ] {
            let base = wgpu::Extent3d {
                width: depth.0.div_ceil(2).max(1),
                height: depth.1.div_ceil(2).max(1),
                depth_or_array_layers: 1,
            };
            let sizes = hiz_level_sizes(depth);
            assert_eq!(
                sizes.len() as u32,
                base.max_mips(wgpu::TextureDimension::D2)
            );
            for (mip, &(width, height)) in sizes.iter().enumerate() {
                let level = base.mip_level_size(mip as u32, wgpu::TextureDimension::D2);
                assert_eq!(
                    (width, height),
                    (level.width, level.height),
                    "{depth:?} level {mip}"
                );
            }
            assert_eq!(sizes.last(), Some(&(1, 1)));
        }
    }

    #[test]
    fn hiz_level_sizes_round_down_like_the_texture() {
        let sizes = hiz_level_sizes((1600, 900));
        assert_eq!(sizes[6], (12, 7));
        assert_eq!(sizes[7], (6, 3));
        assert_eq!(sizes[8], (3, 1));
    }

    #[test]
    fn packed_level_sizes_hold_two_levels_per_row() {
        let packed = pack_level_sizes(&hiz_level_sizes((1600, 900)));
        assert_eq!(packed[0], [800, 450, 400, 225]);
        assert_eq!(packed[1], [200, 112, 100, 56]);
        assert_eq!(packed[3], [12, 7, 6, 3]);
        assert_eq!(packed[4], [3, 1, 1, 1]);
        assert_eq!(packed[5], [0; 4]);
    }

    #[test]
    #[ignore = "needs a real GPU, run with --ignored --nocapture"]
    fn cull_shaders_compile_quickly() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: crate::backend_candidates()[0],
            flags: crate::instance_flags(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter =
            pollster::block_on(instance.request_adapter(&Default::default())).expect("adapter");
        let (device, _queue) =
            pollster::block_on(adapter.request_device(&Default::default())).expect("device");
        let started = std::time::Instant::now();
        let _cull = GpuCull::new(&device);
        println!(
            "{:?}: cull pipelines in {:?}",
            adapter.get_info().backend,
            started.elapsed()
        );
    }
}
