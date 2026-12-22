use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use glam::{DVec3, Mat4, Vec3};
use wgpu::util::DeviceExt;

use crate::arena::FreeList;
use crate::daylight::FogUniform;
use crate::frustum::Frustum;
use crate::lod_cache::{LodCache, LodWorkers};
use crate::lod_layout::Rect;
use crate::lod_layout::{LodConfig, TileKey, plan, ring_center_tile};
use crate::lod_mesh::{LodPalette, QUAD_SIZE, SurfaceSource, TileMesh, included_cells};
use crate::queue_gate::GatedQueue;

const UPLOADS_PER_FRAME: usize = 24;
const VIEW_MARGIN: f32 = 0.15;
const RERANK_TURN: f32 = 0.26;
const UNKNOWN_LOW: f32 = -64.0;
const UNKNOWN_HIGH: f32 = 320.0;
const MIN_WORKERS: usize = 2;
const MAX_WORKERS: usize = 4;
const PLANS_RESIDENT: u32 = 2;
const PLAN_SHARE: f64 = 1.5;
const QUADS_PER_CELL: f64 = 3.0;
const QUADS_PER_VOXEL_CELL: f64 = 4.0;
const MIN_QUADS: u64 = 1 << 16;
const MAX_QUADS: u64 = 1 << 24;
const SLOT_MARGIN: u32 = 64;
const LOADING_NEAR: u32 = 3;
const ATLAS_LEVELS: u8 = 4;
const TILE_DATA_SIZE: u64 = std::mem::size_of::<TileData>() as u64;
const INDIRECT_SIZE: u64 = std::mem::size_of::<DrawIndirect>() as u64;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct LodUniform {
    view_proj: [[f32; 4]; 4],
    light: [f32; 4],
    camera_block: [i32; 4],
    camera_frac: [f32; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
struct TileData {
    origin: [i32; 2],
    cell: f32,
    pad: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Pod, Zeroable)]
struct DrawIndirect {
    vertex_count: u32,
    instance_count: u32,
    first_vertex: u32,
    first_instance: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LodCapacity {
    pub slots: u32,
    pub quads: u32,
}

impl LodCapacity {
    pub fn for_config(config: &LodConfig) -> Self {
        let (mut tiles, mut weight) = (0usize, 0.0f64);
        let exact = config.exact_chunks.max(config.near_chunks);
        for near_chunks in [LOADING_NEAR, exact.saturating_sub(1), exact] {
            let keys = plan(
                &LodConfig {
                    near_chunks,
                    ..*config
                },
                0,
                0,
            );
            tiles = tiles.max(keys.len());
            weight = weight.max(
                keys.iter()
                    .map(|key| {
                        let per_cell = if key.voxel {
                            QUADS_PER_VOXEL_CELL
                        } else {
                            QUADS_PER_CELL
                        };
                        f64::from(included_cells(key)) * per_cell
                    })
                    .sum(),
            );
        }
        let quads = ((weight * PLAN_SHARE) as u64).clamp(MIN_QUADS, MAX_QUADS);
        let slots = (tiles as u32)
            .saturating_mul(PLANS_RESIDENT)
            .saturating_add(SLOT_MARGIN)
            .min(u32::from(u16::MAX));
        Self {
            slots,
            quads: quads as u32,
        }
    }

    /// Keeps the quad buffer within what the device can create. Tiles that no longer fit are left out.
    fn within(self, max_buffer_size: u64) -> Self {
        let fits = u32::try_from(max_buffer_size / QUAD_SIZE).unwrap_or(u32::MAX);
        Self {
            quads: self.quads.min(fits),
            ..self
        }
    }

    pub fn total_bytes(&self) -> u64 {
        u64::from(self.quads) * QUAD_SIZE + u64::from(self.slots) * (TILE_DATA_SIZE + INDIRECT_SIZE)
    }
}

#[derive(Debug)]
struct Pools {
    slots: Vec<u32>,
    quads: FreeList,
}

#[derive(Debug)]
struct Allocation {
    pools: Arc<Mutex<Pools>>,
    slot: u32,
    quads: Option<(u32, u32)>,
}

impl Drop for Allocation {
    fn drop(&mut self) {
        if let Ok(mut pools) = self.pools.lock() {
            pools.slots.push(self.slot);
            if let Some((offset, len)) = self.quads {
                pools.quads.free(offset, len);
            }
        }
    }
}

struct GpuTile {
    _alloc: Allocation,
    first_quad: u32,
    quad_count: u32,
    min_y: f32,
    max_y: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LodStats {
    pub resident_tiles: usize,
    pub drawn_tiles: u32,
    pub drawn_triangles: u64,
    pub draw_calls: u32,
    pub gpu_bytes: u64,
    pub quads: u64,
    pub built_tiles: u64,
    pub build_time: Duration,
    pub retargets: u64,
    pub coverage: f32,
    pub settled: bool,
}

struct LodGpu {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    fog: wgpu::Buffer,
    tile_data: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    quads: wgpu::Buffer,
    indirect: Option<wgpu::Buffer>,
    capacity: LodCapacity,
    atlas_bytes: u64,
    _atlas: wgpu::Texture,
    pools: Arc<Mutex<Pools>>,
}

fn atlas_texture(
    device: &wgpu::Device,
    queue: &GatedQueue,
    palette: Option<&LodPalette>,
) -> (wgpu::Texture, u64) {
    let white = mako_assets::Image {
        width: 1,
        height: 1,
        rgba: vec![255; 4],
    };
    let image = palette.and_then(LodPalette::atlas).unwrap_or(&white);
    let chain = crate::atlas::mip_chain(image, ATLAS_LEVELS);
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("lod atlas"),
        size: wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: chain.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut bytes = 0u64;
    for (level, img) in chain.iter().enumerate() {
        bytes += img.rgba.len() as u64;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &img.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(img.width * 4),
                rows_per_image: Some(img.height),
            },
            wgpu::Extent3d {
                width: img.width,
                height: img.height,
                depth_or_array_layers: 1,
            },
        );
    }
    (texture, bytes)
}

impl LodGpu {
    fn new(
        device: &wgpu::Device,
        queue: &GatedQueue,
        formats: (wgpu::TextureFormat, wgpu::TextureFormat),
        capacity: LodCapacity,
        multi_draw: bool,
        fog_uniform: &FogUniform,
        palette: Option<&LodPalette>,
    ) -> Self {
        let capacity = capacity.within(device.limits().max_buffer_size);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lod uniform"),
            size: std::mem::size_of::<LodUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let fog = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lod fog"),
            contents: bytemuck::bytes_of(fog_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let tile_data = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lod tiles"),
            size: u64::from(capacity.slots.max(1)) * TILE_DATA_SIZE,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let quads = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lod quads"),
            size: u64::from(capacity.quads.max(1)) * QUAD_SIZE,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut material_data: Vec<[[f32; 4]; 3]> =
            palette.map_or_else(Vec::new, |p| p.materials().to_vec());
        if material_data.is_empty() {
            material_data.push([[0.0; 4]; 3]);
        }
        let materials = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lod materials"),
            contents: bytemuck::cast_slice(&material_data),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let (atlas, atlas_bytes) = atlas_texture(device, queue, palette);
        let atlas_view = atlas.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lod atlas"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let indirect = multi_draw.then(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lod draws"),
                size: u64::from(capacity.slots.max(1)) * INDIRECT_SIZE,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let buffer = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lod"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    buffer(wgpu::BufferBindingType::Uniform),
                ),
                entry(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    buffer(wgpu::BufferBindingType::Uniform),
                ),
                entry(
                    2,
                    wgpu::ShaderStages::VERTEX,
                    buffer(wgpu::BufferBindingType::Storage { read_only: true }),
                ),
                entry(
                    3,
                    wgpu::ShaderStages::FRAGMENT,
                    buffer(wgpu::BufferBindingType::Storage { read_only: true }),
                ),
                entry(
                    4,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    5,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("lod"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: fog.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: tile_data.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: materials.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lod"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("lod.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lod"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: QUAD_SIZE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Uint8x4,
                        1 => Uint16x2,
                        2 => Unorm8x4,
                        3 => Uint16x2,
                        4 => Uint8x4,
                    ],
                })],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: formats.1,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: formats.0,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let pools = Pools {
            slots: (0..capacity.slots).rev().collect(),
            quads: FreeList::new(capacity.quads),
        };
        Self {
            pipeline,
            uniform,
            fog,
            tile_data,
            bind_group,
            quads,
            indirect,
            capacity,
            atlas_bytes,
            _atlas: atlas,
            pools: Arc::new(Mutex::new(pools)),
        }
    }

    fn upload(&self, queue: &GatedQueue, key: &TileKey, mut mesh: TileMesh) -> Option<GpuTile> {
        let count = u32::try_from(mesh.quads.len()).ok()?;
        let (slot, quads) = {
            let mut pools = self.pools.lock().ok()?;
            let slot = pools.slots.pop()?;
            let quads = if count == 0 {
                None
            } else {
                match pools.quads.alloc(count) {
                    Some(offset) => Some((offset, count)),
                    None => {
                        pools.slots.push(slot);
                        return None;
                    }
                }
            };
            (slot, quads)
        };
        let alloc = Allocation {
            pools: self.pools.clone(),
            slot,
            quads,
        };
        if let Some((offset, _)) = quads {
            for quad in &mut mesh.quads {
                quad.material[1] = slot as u16;
            }
            queue.write_buffer(
                &self.quads,
                u64::from(offset) * QUAD_SIZE,
                bytemuck::cast_slice(&mesh.quads),
            );
        }
        let (ox, oz) = key.origin();
        let data = TileData {
            origin: [ox, oz],
            cell: key.cell() as f32,
            pad: 0.0,
        };
        queue.write_buffer(
            &self.tile_data,
            u64::from(slot) * TILE_DATA_SIZE,
            bytemuck::bytes_of(&data),
        );
        Some(GpuTile {
            _alloc: alloc,
            first_quad: quads.map_or(0, |(offset, _)| offset),
            quad_count: count,
            min_y: mesh.min_y,
            max_y: mesh.max_y,
        })
    }

    fn total_bytes(&self) -> u64 {
        self.capacity.total_bytes() + self.atlas_bytes
    }
}

pub struct LodRenderer {
    formats: (wgpu::TextureFormat, wgpu::TextureFormat),
    multi_draw: bool,
    gpu: Option<LodGpu>,
    fog: FogUniform,
    cache: LodCache<GpuTile>,
    workers: Option<LodWorkers>,
    source: Option<Arc<dyn SurfaceSource>>,
    palette: Option<Arc<LodPalette>>,
    config: Option<LodConfig>,
    anchor: Option<(i32, i32)>,
    ranked_toward: Option<f32>,
    draws: Vec<DrawIndirect>,
    uploaded: Vec<DrawIndirect>,
    starved: bool,
    stats: LodStats,
}

impl LodRenderer {
    pub fn new(
        color_format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        multi_draw: bool,
    ) -> Self {
        Self {
            formats: (color_format, depth_format),
            multi_draw,
            gpu: None,
            fog: FogUniform::disabled(),
            cache: LodCache::default(),
            workers: None,
            source: None,
            palette: None,
            config: None,
            anchor: None,
            ranked_toward: None,
            draws: Vec::new(),
            uploaded: Vec::new(),
            starved: false,
            stats: LodStats::default(),
        }
    }

    pub fn set_source(&mut self, source: Option<Arc<dyn SurfaceSource>>) {
        self.source = source;
        self.restart();
    }

    pub fn set_palette(&mut self, palette: Option<Arc<LodPalette>>) {
        self.palette = palette;
        self.restart();
    }

    pub fn set_config(&mut self, config: Option<LodConfig>) {
        if self.config == config {
            return;
        }
        let same_distance = self.config.zip(config).is_some_and(|(a, b)| {
            a.chunks == b.chunks && a.exact_chunks == b.exact_chunks && a.detail == b.detail
        });
        self.config = config;
        if same_distance {
            self.anchor = None;
        } else {
            self.restart();
        }
    }

    fn restart(&mut self) {
        self.workers = None;
        self.cache.clear();
        self.gpu = None;
        self.anchor = None;
        self.ranked_toward = None;
        self.draws.clear();
        self.uploaded.clear();
        self.starved = false;
        self.stats = LodStats::default();
        if let (Some(source), Some(_)) = (&self.source, &self.config) {
            let threads = (mako_sysmem::background::budget() / 3).clamp(MIN_WORKERS, MAX_WORKERS);
            self.workers = Some(LodWorkers::spawn(
                source.clone(),
                self.palette.clone(),
                threads,
            ));
        }
    }

    pub fn active_chunks(&self) -> Option<u32> {
        match (&self.source, &self.config) {
            (Some(_), Some(config)) => Some(config.chunks),
            _ => None,
        }
    }

    pub fn has_gpu_resources(&self) -> bool {
        self.gpu.is_some()
    }

    pub fn stats(&self) -> LodStats {
        self.stats
    }

    pub fn set_fog(&mut self, queue: &GatedQueue, fog: &FogUniform) {
        self.fog = *fog;
        if let Some(gpu) = &self.gpu {
            queue.write_buffer(&gpu.fog, 0, bytemuck::bytes_of(fog));
        }
    }

    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        camera: Vec3,
        forward: Vec3,
        half_fov: f32,
    ) {
        let (Some(config), Some(workers)) = (self.config, &self.workers) else {
            return;
        };
        let toward = forward.z.atan2(forward.x);
        let gpu = self.gpu.get_or_insert_with(|| {
            LodGpu::new(
                device,
                queue,
                self.formats,
                LodCapacity::for_config(&config),
                self.multi_draw,
                &self.fog,
                self.palette.as_deref(),
            )
        });
        let cam_x = camera.x.floor() as i32;
        let cam_z = camera.z.floor() as i32;
        let anchor = ring_center_tile(0, cam_x, cam_z);
        let turned = self
            .ranked_toward
            .is_some_and(|last| angle_between(last, toward) > RERANK_TURN);
        if self.anchor != Some(anchor) {
            self.anchor = Some(anchor);
            self.stats.retargets += 1;
            let mut missing = self.cache.retarget(plan(&config, cam_x, cam_z));
            rank_visible_first(&mut missing, camera, toward, half_fov);
            self.ranked_toward = Some(toward);
            workers.replace_queue(missing);
        } else if turned && !self.cache.is_complete() {
            let mut missing: Vec<TileKey> = self
                .cache
                .target()
                .iter()
                .filter(|key| self.cache.is_ready(key).is_none())
                .copied()
                .collect();
            rank_visible_first(&mut missing, camera, toward, half_fov);
            self.ranked_toward = Some(toward);
            workers.replace_queue(missing);
        }
        let mut changed = false;
        for (key, mesh) in workers.take(UPLOADS_PER_FRAME) {
            if !self.cache.wants(&key) {
                continue;
            }
            match gpu.upload(queue, &key, mesh) {
                Some(tile) => changed |= self.cache.insert(key, tile),
                None => {
                    if !self.starved {
                        log::warn!("far terrain buffers are full; tile {key:?} waits");
                        self.starved = true;
                    }
                    self.anchor = None;
                }
            }
        }
        changed |= self.cache.commit();
        if changed {
            self.stats.resident_tiles = self.cache.resident();
            self.stats.gpu_bytes = gpu.total_bytes();
            self.stats.quads = self
                .cache
                .tiles()
                .map(|tile| u64::from(tile.quad_count))
                .sum();
        }
    }

    pub fn settle(
        &mut self,
        device: &wgpu::Device,
        queue: &GatedQueue,
        camera: Vec3,
        timeout: Duration,
    ) -> bool {
        let started = Instant::now();
        loop {
            self.update(device, queue, camera, Vec3::NEG_Z, std::f32::consts::PI);
            if self.cache.is_complete() && self.anchor.is_some() {
                return true;
            }
            if started.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn prepare(
        &mut self,
        queue: &GatedQueue,
        cam: DVec3,
        view_proj: &Mat4,
        cull: &Mat4,
        light: [f32; 4],
    ) {
        self.draws.clear();
        let Some(gpu) = &self.gpu else {
            return;
        };
        let frustum = Frustum::from_view_proj(cull);
        let mut triangles = 0u64;
        for (key, tile) in self.cache.drawn() {
            if tile.quad_count == 0 {
                continue;
            }
            let (ox, oz) = key.origin();
            let rel_x = (f64::from(ox) - cam.x) as f32;
            let rel_z = (f64::from(oz) - cam.z) as f32;
            let size = key.size() as f32;
            let min = Vec3::new(rel_x, (f64::from(tile.min_y) - cam.y) as f32, rel_z);
            let max = Vec3::new(
                rel_x + size,
                (f64::from(tile.max_y) - cam.y) as f32,
                rel_z + size,
            );
            if !frustum.intersects_aabb(min, max) {
                continue;
            }
            self.draws.push(DrawIndirect {
                vertex_count: 6,
                instance_count: tile.quad_count,
                first_vertex: 0,
                first_instance: tile.first_quad,
            });
            triangles += u64::from(tile.quad_count) * 2;
        }
        let (block_x, block_z) = (cam.x.floor(), cam.z.floor());
        let uniform = LodUniform {
            view_proj: view_proj.to_cols_array_2d(),
            light,
            camera_block: [block_x as i32, 0, block_z as i32, 0],
            camera_frac: [
                (cam.x - block_x) as f32,
                cam.y as f32,
                (cam.z - block_z) as f32,
                0.0,
            ],
        };
        queue.write_buffer(&gpu.uniform, 0, bytemuck::bytes_of(&uniform));
        if let Some(indirect) = &gpu.indirect
            && !self.draws.is_empty()
            && self.draws != self.uploaded
        {
            queue.write_buffer(indirect, 0, bytemuck::cast_slice(&self.draws));
            self.uploaded.clear();
            self.uploaded.extend_from_slice(&self.draws);
        }
        let (built_tiles, build_time) = self
            .workers
            .as_ref()
            .map_or((0, Duration::ZERO), |w| (w.built(), w.build_time()));
        self.stats = LodStats {
            drawn_tiles: self.draws.len() as u32,
            drawn_triangles: triangles,
            draw_calls: match (&gpu.indirect, self.draws.len()) {
                (_, 0) => 0,
                (Some(_), _) => 1,
                (None, count) => count as u32,
            },
            built_tiles,
            build_time,
            coverage: self.coverage(&frustum, cam.as_vec3()),
            settled: self.cache.is_complete() && self.anchor.is_some(),
            ..self.stats
        };
    }

    fn coverage(&self, frustum: &Frustum, camera: Vec3) -> f32 {
        if self.cache.is_complete() {
            return 1.0;
        }
        let cam = camera.as_dvec3();
        let (mut covered, mut total) = (0.0f64, 0.0f64);
        for key in self.cache.target() {
            let (ox, oz) = key.origin();
            let size = f64::from(key.size());
            let rel_x = f64::from(ox) - cam.x;
            let rel_z = f64::from(oz) - cam.z;
            let ready = self.cache.is_ready(key);
            let (low, high) = ready.map_or((UNKNOWN_LOW, UNKNOWN_HIGH), |t| (t.min_y, t.max_y));
            let min = Vec3::new(rel_x as f32, low - camera.y, rel_z as f32);
            let max = Vec3::new(
                (rel_x + size) as f32,
                high - camera.y,
                (rel_z + size) as f32,
            );
            if !frustum.intersects_aabb(min, max) {
                continue;
            }
            let distance = (rel_x + size / 2.0).hypot(rel_z + size / 2.0).max(size);
            let weight = (size / distance).powi(2);
            total += weight;
            if ready.is_some() {
                covered += weight;
            }
        }
        if total > 0.0 {
            (covered / total) as f32
        } else {
            1.0
        }
    }

    pub fn has_tiles(&self) -> bool {
        !self.draws.is_empty()
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if self.draws.is_empty() {
            return;
        }
        pass.set_pipeline(&gpu.pipeline);
        pass.set_bind_group(0, &gpu.bind_group, &[]);
        pass.set_vertex_buffer(0, gpu.quads.slice(..));
        match &gpu.indirect {
            Some(indirect) => pass.multi_draw_indirect(indirect, 0, self.draws.len() as u32),
            None => {
                for draw in &self.draws {
                    pass.draw(
                        0..draw.vertex_count,
                        draw.first_instance..draw.first_instance + draw.instance_count,
                    );
                }
            }
        }
    }
}

fn wrap(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (angle + PI).rem_euclid(TAU) - PI
}

fn angle_between(a: f32, b: f32) -> f32 {
    wrap(a - b).abs()
}

fn in_view(rect: &Rect, camera: Vec3, toward: f32, half_fov: f32) -> bool {
    let (cx, cz) = (f64::from(camera.x), f64::from(camera.z));
    let inside = |low: i32, high: i32, at: f64| f64::from(low) <= at && at <= f64::from(high);
    if inside(rect.min_x, rect.max_x, cx) && inside(rect.min_z, rect.max_z, cz) {
        return true;
    }
    let angle = |x: i32, z: i32| ((f64::from(z) - cz).atan2(f64::from(x) - cx)) as f32;
    let centre = angle(
        rect.min_x / 2 + rect.max_x / 2,
        rect.min_z / 2 + rect.max_z / 2,
    );
    let (mut low, mut high) = (0.0f32, 0.0f32);
    for (x, z) in [
        (rect.min_x, rect.min_z),
        (rect.max_x, rect.min_z),
        (rect.min_x, rect.max_z),
        (rect.max_x, rect.max_z),
    ] {
        let offset = wrap(angle(x, z) - centre);
        low = low.min(offset);
        high = high.max(offset);
    }
    let reach = half_fov + VIEW_MARGIN;
    let look = wrap(toward - centre);
    look >= low - reach && look <= high + reach
}

fn rank_visible_first(keys: &mut [TileKey], camera: Vec3, toward: f32, half_fov: f32) {
    keys.sort_by_cached_key(|key| !in_view(&key.rect(), camera, toward, half_fov));
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::lod_layout::{FarDetail, lod_cull_projection, lod_projection};
    use crate::lod_mesh::SurfaceSample;

    #[test]
    fn the_quad_buffer_stays_within_the_device_limit() {
        let largest = LodCapacity {
            slots: 1,
            quads: MAX_QUADS as u32,
        };
        let limit = wgpu::Limits::default().max_buffer_size;
        let fitted = largest.within(limit);
        assert!(u64::from(fitted.quads) * QUAD_SIZE <= limit);
        assert!(u64::from(fitted.quads + 1) * QUAD_SIZE > limit);
        let small = LodCapacity {
            quads: 100,
            ..largest
        };
        assert_eq!(small.within(limit), small);
    }

    struct Hills;

    impl SurfaceSource for Hills {
        fn sample(&self, x: i32, z: i32) -> SurfaceSample {
            SurfaceSample {
                height: 60 + (x / 16 + z / 16).rem_euclid(9),
                block: 2,
                data: 0,
                biome: 1,
                water_level: None,
                canopy: None,
            }
        }
    }

    fn device() -> (wgpu::Device, GatedQueue) {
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
        (device, GatedQueue::new(queue, Default::default()))
    }

    fn renderer(multi_draw: bool) -> LodRenderer {
        LodRenderer::new(
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::TextureFormat::Depth32Float,
            multi_draw,
        )
    }

    fn config(chunks: u32) -> Option<LodConfig> {
        Some(LodConfig {
            chunks,
            near_chunks: 3,
            exact_chunks: 3,
            detail: FarDetail::High,
        })
    }

    fn look(lod: &mut LodRenderer, queue: &GatedQueue, camera: Vec3, reach: f32) {
        let aspect = 16.0 / 9.0;
        let fov = 70f32.to_radians();
        let view = Mat4::look_to_rh(Vec3::ZERO, Vec3::new(0.0, -0.2, -1.0), Vec3::Y);
        lod.prepare(
            queue,
            camera.as_dvec3(),
            &(lod_projection(fov, aspect) * view),
            &(lod_cull_projection(fov, aspect, reach) * view),
            [1.0, 0.0, 0.0, 0.0],
        );
    }

    #[test]
    fn far_terrain_off_creates_no_gpu_resources() {
        let (device, queue) = device();
        let mut lod = renderer(true);
        lod.set_source(Some(Arc::new(Hills)));
        lod.update(&device, &queue, Vec3::ZERO, Vec3::NEG_Z, 1.0);
        look(&mut lod, &queue, Vec3::ZERO, 1000.0);
        lod.set_fog(&queue, &FogUniform::disabled());
        assert!(!lod.has_gpu_resources());
        assert!(!lod.has_tiles());
        assert_eq!(lod.stats(), LodStats::default());
        lod.set_config(config(64));
        lod.update(&device, &queue, Vec3::ZERO, Vec3::NEG_Z, 1.0);
        assert!(lod.has_gpu_resources());
        lod.set_config(None);
        assert!(!lod.has_gpu_resources());
        lod.set_config(config(64));
        lod.set_source(None);
        assert!(!lod.has_gpu_resources());
    }

    #[test]
    fn rings_are_planned_again_only_when_the_camera_crosses_a_ring_zero_cell() {
        let (device, queue) = device();
        let mut lod = renderer(true);
        lod.set_source(Some(Arc::new(Hills)));
        lod.set_config(config(256));
        lod.update(
            &device,
            &queue,
            Vec3::new(100.5, 70.0, 100.5),
            Vec3::NEG_Z,
            1.0,
        );
        assert_eq!(lod.stats().retargets, 1);
        for step in 0..50 {
            let t = step as f32 / 50.0;
            lod.update(
                &device,
                &queue,
                Vec3::new(96.0 + 23.9 * t, 70.0 + 100.0 * t, 119.9 - 23.0 * t),
                Vec3::NEG_Z,
                1.0,
            );
        }
        assert_eq!(lod.stats().retargets, 1);
        lod.update(
            &device,
            &queue,
            Vec3::new(120.0, 70.0, 100.0),
            Vec3::NEG_Z,
            1.0,
        );
        assert_eq!(lod.stats().retargets, 2);
    }

    #[test]
    fn one_draw_covers_every_visible_tile_at_any_distance() {
        let (device, queue) = device();
        for chunks in [64, 1024] {
            let camera = Vec3::new(8.5, 90.0, -3.5);
            let mut lod = renderer(true);
            lod.set_source(Some(Arc::new(Hills)));
            lod.set_config(config(chunks));
            assert!(lod.settle(&device, &queue, camera, Duration::from_secs(300)));
            look(&mut lod, &queue, camera, chunks as f32 * 16.0 * 1.5);
            let stats = lod.stats();
            assert!(stats.drawn_tiles > 4, "{stats:?}");
            assert!(stats.drawn_tiles < stats.resident_tiles as u32, "{stats:?}");
            assert_eq!(stats.draw_calls, 1);
            assert!(lod.has_tiles());
            let starts: HashSet<u32> = lod.draws.iter().map(|d| d.first_instance).collect();
            assert_eq!(starts.len(), lod.draws.len());
            let capacity = LodCapacity::for_config(&config(chunks).unwrap());
            assert!(
                lod.draws.iter().all(|d| d.vertex_count == 6
                    && d.first_instance + d.instance_count <= capacity.quads)
            );
            assert!(stats.gpu_bytes > capacity.total_bytes());
            assert!(stats.quads > 0);
        }
    }

    #[test]
    fn tiles_in_the_view_cone_are_queued_first() {
        use std::f32::consts::PI;
        let rect = |x, z| Rect {
            min_x: x,
            min_z: z,
            max_x: x + 24,
            max_z: z + 24,
        };
        assert!(in_view(&rect(100, -12), Vec3::ZERO, 0.0, 0.6));
        assert!(!in_view(&rect(-200, -12), Vec3::ZERO, 0.0, 0.6));
        assert!(in_view(&rect(-12, -12), Vec3::ZERO, 0.0, 0.6));
        assert!(!in_view(&rect(0, 500), Vec3::ZERO, 0.0, 0.6));
        assert!(in_view(&rect(-300, -13), Vec3::ZERO, PI, 0.6));
        assert!(in_view(&rect(-300, -13), Vec3::ZERO, -PI + 0.01, 0.6));
        let cfg = config(1024).unwrap();
        let mut keys = plan(&cfg, 0, 0);
        rank_visible_first(&mut keys, Vec3::ZERO, PI / 2.0, 0.8);
        let seen: Vec<bool> = keys
            .iter()
            .map(|key| in_view(&key.rect(), Vec3::ZERO, PI / 2.0, 0.8))
            .collect();
        let first_hidden = seen.iter().position(|v| !v).unwrap();
        assert!(first_hidden > 0);
        assert!(seen[first_hidden..].iter().all(|v| !v));
        assert!(
            keys[..first_hidden]
                .windows(2)
                .all(|w| w[0].ring <= w[1].ring)
        );
    }

    #[test]
    fn coverage_grows_to_one_when_the_far_terrain_settles() {
        let (device, queue) = device();
        let camera = Vec3::new(0.5, 80.0, 0.5);
        let mut lod = renderer(true);
        lod.set_source(Some(Arc::new(Hills)));
        lod.set_config(config(256));
        lod.update(&device, &queue, camera, Vec3::NEG_Z, 1.0);
        look(&mut lod, &queue, camera, 256.0 * 16.0 * 1.5);
        assert!(lod.stats().coverage < 1.0);
        assert!(!lod.stats().settled);
        assert!(lod.settle(&device, &queue, camera, Duration::from_secs(300)));
        look(&mut lod, &queue, camera, 256.0 * 16.0 * 1.5);
        assert_eq!(lod.stats().coverage, 1.0);
        assert!(lod.stats().settled);
    }

    #[test]
    fn without_multi_draw_each_tile_is_one_draw_without_rebinding() {
        let (device, queue) = device();
        let camera = Vec3::new(0.5, 80.0, 0.5);
        let mut lod = renderer(false);
        lod.set_source(Some(Arc::new(Hills)));
        lod.set_config(config(128));
        assert!(lod.settle(&device, &queue, camera, Duration::from_secs(300)));
        look(&mut lod, &queue, camera, 128.0 * 16.0 * 1.5);
        let stats = lod.stats();
        assert!(stats.drawn_tiles > 0);
        assert_eq!(stats.draw_calls, stats.drawn_tiles);
    }

    #[test]
    fn the_1024_chunk_buffers_stay_small() {
        let capacity = LodCapacity::for_config(&LodConfig {
            chunks: 1024,
            near_chunks: 16,
            exact_chunks: 16,
            detail: FarDetail::High,
        });
        let exact_16 = plan(
            &LodConfig {
                chunks: 1024,
                near_chunks: 16,
                exact_chunks: 16,
                detail: FarDetail::High,
            },
            0,
            0,
        );
        assert!(
            capacity.slots as usize >= 2 * exact_16.len(),
            "{capacity:?}"
        );
        assert!(capacity.total_bytes() < 128 << 20, "{capacity:?}");
        assert!(LodCapacity::for_config(&config(10_000).unwrap()).total_bytes() < 160 << 20);
        assert_eq!(QUAD_SIZE, 20);
    }
}
