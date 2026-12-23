use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use crate::shader_pack::ProgramSet;
use glam::{Mat4, Vec3};
use mako_assets::{BlockAtlas, Image};

use crate::blur::{BackgroundBlur, BlurLook, BlurPipelines};
use crate::boxes::{BoxRenderer, Boxes};
use crate::camera::{Camera, world_far};
use crate::clouds::{CloudLayer, CloudRenderer, CloudSettings, Weather};
use crate::crack::{Crack, CrackRenderer, FaceCrack};
use crate::daylight::{
    Dimension, Environment, FogUniform, SkyState, VANILLA_HURT_FLASH, WeatherView, celestial_angle,
    weathered_sun_brightness,
};
use crate::deferred::Deferred;
use crate::entities::{
    EntityMesh, EntityRenderer, HD_CAPE_FRONT, SKIN_SIZE, SKULL_SKIN_ROWS, skull_gui_origin,
};
use crate::first_person::{
    Bobbing, HAND_FOV_DEGREES, camera_bob, hand_bob_correction, hand_projection_fov, view_roll,
};
use crate::frame_arena::FrameArena;
use crate::frame_uniforms::FrameUniforms;
use crate::glsl::{GlslFrame, GlslPipeline, Parts, Sources, StockLayouts, draws_blob_shadows};
use crate::gpu_timing::{GpuFrame, GpuTimer, GpuTimings, Readback, Section, TimingMode};
use crate::lod::{LodRenderer, LodStats};
use crate::lod_layout::{FarDetail, LodConfig, lod_cull_projection, lod_projection};
use crate::lod_mesh::{LodPalette, SurfaceSource};
use crate::motion_blur::MotionBlur;
use crate::outline::{OutlineRenderer, OutlineStyle};
use crate::pacing::{InFlight, PresentPacer, frames_in_flight};
use crate::panorama::{self, PanoramaRenderer};
use crate::particles::{ParticleBatch, ParticleRenderer};
use crate::queue_gate::{Gate, GatedQueue, SPIN, Writes};
use crate::render_scale::{self, ScaledScene};

pub const POST_MOTION_BLUR: u8 = 1;
pub const POST_PANORAMA: u8 = 2;
pub const POST_MENU_BLUR: u8 = 4;
pub const POST_HUD_BLUR: u8 = 8;
pub const POST_RENDER_SCALE: u8 = 16;
pub const POST_SHADERS: u8 = 32;
use crate::screen_overlay::{OverlayView, ScreenOverlay};
use crate::shader_pipeline::{FrameState, ShaderFrame, ShaderPipeline};
use crate::shadows::{ShadowRenderer, Shadows};
use crate::sky::SkyRenderer;
use crate::tile_mesh::TileVertex;
use crate::tiles::TileRenderer;
use crate::ui::{ICON_SIZE, Ui, UiRenderer};
use crate::water_overlay::{WaterOverlay, WaterView};
use crate::weather::{Bolt, RainColumn, WeatherRenderer};
use crate::world_renderer::{RelativeView, WorldRenderer};
use mako_sysmem::threads::{self, FrameThread};

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const QUEUED_FRAMES: u32 = 3;
const LOW_LATENCY_QUEUED_FRAMES: u32 = 1;
const FRAME_LATENCY: u32 = 2;
const LOW_LATENCY_FRAME_LATENCY: u32 = 1;

struct HdCape {
    faces: Vec<Vec<u8>>,
    frame: Duration,
    started: Instant,
    shown: Option<usize>,
}

fn split_faces(grid: &Image) -> Vec<Vec<u8>> {
    let (w, h) = (HD_CAPE_FRONT.0 as usize, HD_CAPE_FRONT.1 as usize);
    let width = grid.width as usize;
    let (columns, rows) = (width / w, grid.height as usize / h);
    if grid.rgba.len() != width * grid.height as usize * 4 {
        return Vec::new();
    }
    (0..columns * rows)
        .map(|index| {
            let (cx, cy) = (index % columns * w, index / columns * h);
            let mut face = Vec::with_capacity(w * h * 4);
            for y in cy..cy + h {
                let at = (y * width + cx) * 4;
                face.extend_from_slice(&grid.rgba[at..at + w * 4]);
            }
            face
        })
        .collect()
}

fn queued_frames(low_latency: bool) -> u32 {
    if low_latency {
        LOW_LATENCY_QUEUED_FRAMES
    } else {
        QUEUED_FRAMES
    }
}

fn frame_latency(present_mode: wgpu::PresentMode, low_latency: bool) -> u32 {
    let vsynced = matches!(
        present_mode,
        wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed
    );
    if low_latency && vsynced {
        LOW_LATENCY_FRAME_LATENCY
    } else {
        FRAME_LATENCY
    }
}
const OCCLUSION_REFRESH: Duration = Duration::from_millis(200);
const GUI_DEPTH_RANGE: f32 = 1000.0;
const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const SKY_NEAR: f32 = 0.1;
const SKY_FAR: f32 = 4000.0;
const MIB: u64 = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("no suitable graphics adapter: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    #[error("cannot open graphics device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
    #[error("the surface is not supported by the adapter")]
    UnsupportedSurface,
    #[error("invalid block atlas image")]
    InvalidAtlas,
    #[error("cannot read the rendered image back")]
    Readback,
}

struct Offscreen {
    view: wgpu::TextureView,
    in_flight: InFlight<wgpu::SubmissionIndex>,
}

struct Pacing {
    pacer: PresentPacer,
    in_flight: InFlight<wgpu::SubmissionIndex>,
    unpresented: wgpu::TextureView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screenshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct Renderer {
    surface: Option<wgpu::Surface<'static>>,
    device: wgpu::Device,
    queue: GatedQueue,
    config: wgpu::SurfaceConfiguration,
    world: WorldRenderer,
    ui: Ui,
    ui_renderer: UiRenderer,
    blur_background: bool,
    blur_look: BlurLook,
    blur_regions: bool,
    background_blur: Option<BackgroundBlur>,
    blur_pipelines: Deferred<BlurPipelines>,
    motion_weight: Option<f32>,
    motion_blur: Option<MotionBlur>,
    v774: bool,
    shader_frame: Option<ShaderFrame>,
    shaders: Option<ShaderPipeline>,
    /// The same for OptiFine packs; at most one of the two is there.
    glsl: Option<GlslPipeline>,
    /// The pack that did not build, so it is not tried again, and why.
    /// The programs and scene size that failed to build, so that only a new pack or size tries again.
    shader_failure: Option<(Arc<ProgramSet>, (u32, u32), String)>,
    /// Pipelines being made on another thread; until they are, the world is drawn without a pack.
    shader_build: Option<ShaderBuild>,
    /// Builds pipelines on the calling thread, for tests that check the result right away.
    build_inline: bool,
    #[cfg(test)]
    built_on: Option<thread::ThreadId>,
    boxes: Boxes,
    box_renderer: BoxRenderer,
    entities: EntityMesh,
    entities_v774: crate::v774::EntityMeshV774,
    hand_v774: crate::v774::EntityMeshV774,
    gui_v774: crate::v774::EntityMeshV774,
    /// Where the GUI model in `gui_v774` stands, in GUI pixels; none draws nothing.
    gui_v774_at: Option<(f32, f32)>,
    hd_capes: Vec<(u16, HdCape)>,
    gui_entities: EntityMesh,
    hand_entities: EntityMesh,
    entity_renderer: EntityRenderer,
    entities_v774_renderer: crate::v774::EntitiesV774,
    outline: OutlineRenderer,
    outline_target: Vec<(Vec3, Vec3)>,
    sky: SkyRenderer,
    water_overlay: WaterOverlay,
    screen_overlay: ScreenOverlay,
    sky_state: SkyState,
    sky_preview: Option<crate::custom_sky::SkyPreview>,
    weather: WeatherView,
    weather_renderer: WeatherRenderer,
    clouds: CloudRenderer,
    cloud_settings: CloudSettings,
    cloud_ticks: f64,
    cloud_weather: Weather,
    particles: ParticleRenderer,
    particle_batch: ParticleBatch,
    shadows: Shadows,
    shadow_renderer: ShadowRenderer,
    entity_shadows: bool,
    view_bobbing: bool,
    view_bob: Bobbing,
    view_roll: f32,
    view_warp: Mat4,
    hand_fov_scale: f32,
    hand_offset: Mat4,
    panorama: PanoramaRenderer,
    panorama_active: bool,
    /// The panorama in the 1.21.11 look, not the 1.8.9 title's.
    panorama_plain: bool,
    panorama_time: f64,
    cracks: Option<CrackRenderer>,
    crack_list: Vec<Crack>,
    face_crack_list: Vec<FaceCrack>,
    tiles: TileRenderer,
    lod: LodRenderer,
    started: Instant,
    depth_view: wgpu::TextureView,
    render_scale: u8,
    scaled: Option<ScaledScene>,
    cull_readback: Option<Readback>,
    suspended: bool,
    drew_frame: bool,
    adapter_info: wgpu::AdapterInfo,
    pacing: Option<Pacing>,
    offscreen: Option<Offscreen>,
    capture_requested: bool,
    screenshot: Option<Screenshot>,
    present_modes: Vec<wgpu::PresentMode>,
    refresh_millihertz: Option<u32>,
    vsync: bool,
    low_latency: bool,
    latency: Arc<AtomicBool>,
    fullscreen: bool,
    last_fog: Option<FogUniform>,
    hit_colour: ([f32; 3], f32),
    frame_uniforms: FrameUniforms,
    frame_arena: FrameArena,
    gpu_timer: GpuTimer,
    gate: Arc<Gate>,
    worker: Option<Worker>,
    presented: u64,
    last_timings: RenderTimings,
    input_stamps: Vec<Instant>,
    track_presents: bool,
    presents: Vec<Presented>,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.worker = None;
        crate::deferred::renderer_closed();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presented {
    pub submitted: Instant,
    pub returned: Instant,
    pub inputs: Vec<Instant>,
}

fn take_inputs(stamps: &mut Vec<Instant>, presents: bool) -> Vec<Instant> {
    if presents {
        std::mem::take(stamps)
    } else {
        Vec::new()
    }
}

struct Job {
    encoder: wgpu::CommandEncoder,
    writes: Writes,
    frame: Option<wgpu::SurfaceTexture>,
    limit_in_flight: bool,
    track: bool,
    inputs: Vec<Instant>,
    readback: Option<Readback>,
}

struct Encoded {
    commands: wgpu::CommandBuffer,
    writes: Writes,
    frame: Option<wgpu::SurfaceTexture>,
    limit_in_flight: bool,
    track: bool,
    inputs: Vec<Instant>,
    readback: Option<Readback>,
}

#[derive(Default)]
struct WorkerStats {
    finish_ns: AtomicU64,
    submit_ns: AtomicU64,
    present_ns: AtomicU64,
}

impl WorkerStats {
    fn snapshot(&self) -> (Duration, Duration, Duration) {
        let load = |value: &AtomicU64| Duration::from_nanos(value.load(Ordering::Relaxed));
        (
            load(&self.finish_ns),
            load(&self.submit_ns),
            load(&self.present_ns),
        )
    }
}

struct Worker {
    sender: Option<mpsc::Sender<Job>>,
    handles: Vec<thread::JoinHandle<()>>,
    stats: Arc<WorkerStats>,
    delays: mpsc::Receiver<Presented>,
    spares: mpsc::Receiver<Writes>,
    presenting: Arc<Gate>,
}

impl Worker {
    fn spawn(
        device: wgpu::Device,
        queue: wgpu::Queue,
        gate: Arc<Gate>,
        low_latency: Arc<AtomicBool>,
    ) -> Option<Self> {
        let (sender, receiver) = mpsc::channel::<Job>();
        let (encoded_sender, encoded) = mpsc::channel::<Encoded>();
        let (delay_sender, delays) = mpsc::channel();
        let (spare_sender, spares) = mpsc::channel();
        let stats = Arc::new(WorkerStats::default());
        let encode_stats = stats.clone();
        let render_stats = stats.clone();
        let presenting = Arc::new(Gate::default());
        let render_presenting = presenting.clone();
        let encode = thread::Builder::new()
            .name("mako-encode".into())
            .spawn(move || run_encoder(&encode_stats, &receiver, &encoded_sender))
            .ok()?;
        let render = thread::Builder::new()
            .name("mako-render".into())
            .spawn(move || {
                run_worker(
                    &device,
                    &queue,
                    &WorkerSync {
                        gate,
                        presenting: render_presenting,
                        low_latency,
                    },
                    &render_stats,
                    &encoded,
                    &Replies {
                        delays: delay_sender,
                        spares: spare_sender,
                    },
                );
            });
        let Ok(render) = render else {
            drop(sender);
            let _ = encode.join();
            return None;
        };
        Some(Self {
            sender: Some(sender),
            handles: vec![encode, render],
            stats,
            delays,
            spares,
            presenting,
        })
    }

    fn send(&self, gate: &Gate, job: Job) -> bool {
        let Some(sender) = &self.sender else {
            return false;
        };
        let presents = job.frame.is_some();
        gate.begin();
        if presents {
            self.presenting.begin();
        }
        if sender.send(job).is_err() {
            gate.finish();
            if presents {
                self.presenting.finish();
            }
            return false;
        }
        true
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.sender = None;
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn next<T>(receiver: &mpsc::Receiver<T>, thread: FrameThread) -> Option<T> {
    threads::sample(thread);
    let waiting = Instant::now();
    loop {
        match receiver.try_recv() {
            Ok(item) => return Some(item),
            Err(mpsc::TryRecvError::Disconnected) => return None,
            Err(mpsc::TryRecvError::Empty) if waiting.elapsed() < SPIN => {
                std::hint::spin_loop();
            }
            Err(mpsc::TryRecvError::Empty) => {
                threads::slept(thread);
                return receiver.recv().ok();
            }
        }
    }
}

fn run_encoder(
    stats: &WorkerStats,
    receiver: &mpsc::Receiver<Job>,
    encoded: &mpsc::Sender<Encoded>,
) {
    while let Some(job) = next(receiver, FrameThread::Encode) {
        let started = Instant::now();
        let commands = job.encoder.finish();
        stats
            .finish_ns
            .store(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
        let sent = encoded.send(Encoded {
            commands,
            writes: job.writes,
            frame: job.frame,
            limit_in_flight: job.limit_in_flight,
            track: job.track,
            inputs: job.inputs,
            readback: job.readback,
        });
        if sent.is_err() {
            return;
        }
    }
}

struct Replies {
    delays: mpsc::Sender<Presented>,
    spares: mpsc::Sender<Writes>,
}

struct WorkerSync {
    gate: Arc<Gate>,
    presenting: Arc<Gate>,
    low_latency: Arc<AtomicBool>,
}

fn run_worker(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    sync: &WorkerSync,
    stats: &WorkerStats,
    receiver: &mpsc::Receiver<Encoded>,
    replies: &Replies,
) {
    let WorkerSync {
        gate,
        presenting,
        low_latency,
    } = sync;
    let mut limit = frames_in_flight(low_latency.load(Ordering::Relaxed));
    let mut in_flight = InFlight::new(limit);
    let mut limited = false;
    while let Some(mut job) = next(receiver, FrameThread::Render) {
        let wanted = frames_in_flight(low_latency.load(Ordering::Relaxed));
        if wanted != limit {
            limit = wanted;
            in_flight = InFlight::new(limit);
        }
        let started = Instant::now();
        job.writes.apply(queue);
        let _ = replies.spares.send(job.writes);
        let submission = queue.submit(Some(job.commands));
        let submitted = Instant::now();
        if let Some(readback) = job.readback {
            readback.map();
        }
        let mut present = Duration::ZERO;
        if let Some(frame) = job.frame {
            queue.present(frame);
            let returned = Instant::now();
            present = returned - submitted;
            presenting.finish();
            if job.track {
                let _ = replies.delays.send(Presented {
                    submitted,
                    returned,
                    inputs: job.inputs,
                });
            }
        }
        stats
            .submit_ns
            .store((submitted - started).as_nanos() as u64, Ordering::Relaxed);
        stats
            .present_ns
            .store(present.as_nanos() as u64, Ordering::Relaxed);
        gate.finish();
        if job.limit_in_flight {
            limited = true;
            if let Some(oldest) = in_flight.push(submission) {
                let _ = device.poll(wgpu::PollType::Wait {
                    submission_index: Some(oldest),
                    timeout: None,
                });
            }
        } else if limited {
            limited = false;
            in_flight = InFlight::new(limit);
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RenderTimings {
    pub acquire: Duration,
    pub prepare: Duration,
    pub encode: Duration,
    pub submit: Duration,
    pub present: Duration,
    pub wait: Duration,
    pub finish: Duration,
}

pub fn instance_flags() -> wgpu::InstanceFlags {
    let flags = wgpu::InstanceFlags::from_build_config();
    if cfg!(debug_assertions) {
        flags
    } else {
        flags.difference(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL)
    }
}

pub fn backend_candidates() -> Vec<wgpu::Backends> {
    preferred_backends(wgpu::Backends::from_env(), cfg!(windows))
}

pub fn backend_candidates_preferring(preferred: wgpu::Backends) -> Vec<wgpu::Backends> {
    match wgpu::Backends::from_env() {
        Some(backends) => vec![backends],
        None => with_preferred(preferred, preferred_backends(None, cfg!(windows))),
    }
}

fn preferred_backends(from_env: Option<wgpu::Backends>, windows: bool) -> Vec<wgpu::Backends> {
    match from_env {
        Some(backends) => vec![backends],
        None if windows => vec![wgpu::Backends::DX12, wgpu::Backends::all()],
        None => vec![wgpu::Backends::all()],
    }
}

fn with_preferred(preferred: wgpu::Backends, rest: Vec<wgpu::Backends>) -> Vec<wgpu::Backends> {
    let mut order = vec![preferred];
    order.extend(rest.into_iter().filter(|&backends| backends != preferred));
    order
}

fn choose_present_mode(
    available: &[wgpu::PresentMode],
    vsync: bool,
    backend: wgpu::Backend,
) -> wgpu::PresentMode {
    let wanted: &[wgpu::PresentMode] = if vsync {
        &[wgpu::PresentMode::FifoRelaxed, wgpu::PresentMode::Fifo]
    } else if backend == wgpu::Backend::Dx12 {
        &[
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Fifo,
        ]
    } else {
        &[
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Immediate,
            wgpu::PresentMode::Fifo,
        ]
    };
    wanted
        .iter()
        .copied()
        .find(|mode| available.contains(mode))
        .unwrap_or(wgpu::PresentMode::Fifo)
}

fn create_pacing(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
    vsync: bool,
    refresh_millihertz: Option<u32>,
    fullscreen: bool,
    low_latency: bool,
) -> Option<Pacing> {
    let paced = matches!(
        config.present_mode,
        wgpu::PresentMode::Mailbox | wgpu::PresentMode::Immediate
    );
    (!vsync && paced).then(|| {
        let pacer = PresentPacer::new(refresh_millihertz, fullscreen);
        log::info!(
            "no tearing mode: presenting at most every {:?}, the frames in between are drawn but not shown",
            pacer.interval()
        );
        Pacing {
            pacer,
            in_flight: InFlight::new(frames_in_flight(low_latency)),
            unpresented: create_unpresented_view(device, config),
        }
    })
}

fn choose_surface_format(available: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat::{Bgra8Unorm, Rgba8Unorm};
    [Bgra8Unorm, Rgba8Unorm]
        .into_iter()
        .find(|format| available.contains(format))
        .or_else(|| available.iter().copied().find(|f| !f.is_srgb()))
}

fn multi_draw_supported(adapter: &wgpu::Adapter) -> bool {
    adapter
        .get_downlevel_capabilities()
        .flags
        .contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION)
        && adapter
            .features()
            .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
}

static GPU_TIMING_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn request_gpu_timing(requested: bool) {
    GPU_TIMING_REQUESTED.store(requested, Ordering::Relaxed);
}

pub fn gpu_timing_requested() -> bool {
    GPU_TIMING_REQUESTED.load(Ordering::Relaxed)
}

fn timing_features() -> wgpu::Features {
    if gpu_timing_requested() {
        TimingMode::features()
    } else {
        wgpu::Features::empty()
    }
}

async fn open_device(adapter: &wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue), RenderError> {
    let optional = (wgpu::Features::INDIRECT_FIRST_INSTANCE
        | wgpu::Features::MULTI_DRAW_INDIRECT_COUNT
        | wgpu::Features::RG11B10UFLOAT_RENDERABLE
        | wgpu::Features::FLOAT32_FILTERABLE
        | wgpu::Features::FLOAT32_BLENDABLE
        | timing_features())
        & adapter.features();
    let mut limits = wgpu::Limits::default();
    // Shader packs draw to several float targets at once.
    limits.max_color_attachment_bytes_per_sample = limits
        .max_color_attachment_bytes_per_sample
        .max(adapter.limits().max_color_attachment_bytes_per_sample);
    // And they read more textures than every adapter has to offer.
    limits.max_sampled_textures_per_shader_stage =
        limits.max_sampled_textures_per_shader_stage.max(
            adapter
                .limits()
                .max_sampled_textures_per_shader_stage
                .min(mako_shaderpack::layout::MAX_SAMPLED_TEXTURES),
        );
    // The same goes for what passes from their vertex to their fragment shaders.
    limits.max_inter_stage_shader_variables = limits
        .max_inter_stage_shader_variables
        .max(adapter.limits().max_inter_stage_shader_variables);
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("mako"),
            required_features: optional,
            required_limits: limits,
            memory_hints: wgpu::MemoryHints::Manual {
                suballocated_device_memory_block_size: 4 * MIB..32 * MIB,
            },
            ..Default::default()
        })
        .await?;
    device.set_device_lost_callback(|reason, message| {
        if !matches!(reason, wgpu::DeviceLostReason::Unknown) {
            return;
        }
        let text = format!("graphics device lost: {message}");
        log::error!("{text}");
        if let Some(handler) = DEVICE_LOST_HANDLER.get() {
            handler(&text);
        }
    });
    Ok((device, queue))
}

static DEVICE_LOST_HANDLER: OnceLock<fn(&str)> = OnceLock::new();

pub fn set_device_lost_handler(handler: fn(&str)) {
    let _ = DEVICE_LOST_HANDLER.set(handler);
}

fn check_atlas(atlas: &BlockAtlas) -> Result<(), RenderError> {
    let image = &atlas.image;
    let expected = (image.width as usize)
        .checked_mul(image.height as usize)
        .and_then(|n| n.checked_mul(4));
    if image.width == 0 || image.height == 0 || expected != Some(image.rgba.len()) {
        return Err(RenderError::InvalidAtlas);
    }
    Ok(())
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_info: wgpu::AdapterInfo,
    multi_draw: bool,
}

fn joined<T>(handle: std::thread::ScopedJoinHandle<'_, T>) -> T {
    handle
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

struct FoundGpu {
    adapter: wgpu::Adapter,
    gpu: Gpu,
    adapter_time: Duration,
    device_time: Duration,
}

async fn find_gpu(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
) -> Result<FoundGpu, RenderError> {
    let begun = Instant::now();
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        })
        .await?;
    let adapter_time = begun.elapsed();
    let (device, queue) = open_device(&adapter).await?;
    let gpu = Gpu {
        device,
        queue,
        adapter_info: adapter.get_info(),
        multi_draw: multi_draw_supported(&adapter),
    };
    Ok(FoundGpu {
        adapter,
        gpu,
        adapter_time,
        device_time: begun.elapsed() - adapter_time,
    })
}

impl FoundGpu {
    fn attach(
        self,
        surface: wgpu::Surface<'static>,
        size: (u32, u32),
        vsync: bool,
        refresh_millihertz: Option<u32>,
    ) -> Result<OpenedGpu, RenderError> {
        let Self {
            adapter,
            gpu,
            adapter_time,
            device_time,
        } = self;
        let mut config = surface
            .get_default_config(&adapter, size.0.max(1), size.1.max(1))
            .ok_or(RenderError::UnsupportedSurface)?;
        let capabilities = surface.get_capabilities(&adapter);
        if let Some(format) = choose_surface_format(&capabilities.formats) {
            config.format = format;
        }
        config.present_mode =
            choose_present_mode(&capabilities.present_modes, vsync, gpu.adapter_info.backend);
        log::info!(
            "present mode {:?} (the surface offers {:?})",
            config.present_mode,
            capabilities.present_modes
        );
        if capabilities.usages.contains(wgpu::TextureUsages::COPY_SRC) {
            config.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        surface.configure(&gpu.device, &config);
        let pacing = create_pacing(
            &gpu.device,
            &config,
            vsync,
            refresh_millihertz,
            false,
            false,
        );
        Ok(OpenedGpu {
            surface,
            gpu,
            config,
            pacing,
            present_modes: capabilities.present_modes,
            size,
            vsync,
            refresh_millihertz,
            adapter_time,
            device_time,
        })
    }
}

/// A graphics device that opens on its own thread while the window is created.
pub struct EarlyGpu(thread::JoinHandle<Result<(wgpu::Instance, FoundGpu), RenderError>>);

impl EarlyGpu {
    /// Only DirectX 12 can start without a window: the other backends choose the adapter by surface.
    pub fn start(backends: wgpu::Backends) -> Option<Self> {
        if backends != wgpu::Backends::DX12 {
            return None;
        }
        thread::Builder::new()
            .name("mako-gpu-open".into())
            .spawn(move || {
                let instance = wgpu::Instance::new(
                    wgpu::InstanceDescriptor {
                        backends,
                        flags: instance_flags(),
                        ..wgpu::InstanceDescriptor::new_without_display_handle()
                    }
                    .with_env(),
                );
                let found = pollster::block_on(find_gpu(&instance, None))?;
                Ok((instance, found))
            })
            .map_err(|error| log::warn!("cannot open the graphics device early: {error}"))
            .ok()
            .map(Self)
    }

    /// Whether `backends` can still open after the early attempt ended with `error`.
    pub fn worth_retrying(backends: wgpu::Backends, error: Option<&RenderError>) -> bool {
        backends != wgpu::Backends::DX12 || !matches!(error, Some(RenderError::Adapter(_)))
    }

    pub fn attach(
        self,
        window: impl Into<wgpu::SurfaceTarget<'static>>,
        size: (u32, u32),
        vsync: bool,
        refresh_millihertz: Option<u32>,
    ) -> Result<OpenedGpu, RenderError> {
        let (instance, found) = self
            .0
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
        let surface = instance
            .create_surface(window)
            .map_err(|_| RenderError::UnsupportedSurface)?;
        found.attach(surface, size, vsync, refresh_millihertz)
    }
}

pub struct OpenedGpu {
    surface: wgpu::Surface<'static>,
    gpu: Gpu,
    config: wgpu::SurfaceConfiguration,
    pacing: Option<Pacing>,
    present_modes: Vec<wgpu::PresentMode>,
    size: (u32, u32),
    vsync: bool,
    refresh_millihertz: Option<u32>,
    adapter_time: Duration,
    device_time: Duration,
}

impl OpenedGpu {
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.gpu.adapter_info
    }
}

impl Renderer {
    pub async fn new(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
        size: (u32, u32),
        atlas: &BlockAtlas,
        vsync: bool,
        refresh_millihertz: Option<u32>,
    ) -> Result<Self, RenderError> {
        check_atlas(atlas)?;
        let opened = Self::connect(instance, surface, size, vsync, refresh_millihertz).await?;
        Self::from_opened(opened, atlas)
    }

    pub async fn connect(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
        size: (u32, u32),
        vsync: bool,
        refresh_millihertz: Option<u32>,
    ) -> Result<OpenedGpu, RenderError> {
        find_gpu(instance, Some(&surface))
            .await?
            .attach(surface, size, vsync, refresh_millihertz)
    }

    pub fn from_opened(opened: OpenedGpu, atlas: &BlockAtlas) -> Result<Self, RenderError> {
        check_atlas(atlas)?;
        let OpenedGpu {
            surface,
            gpu,
            config,
            pacing,
            present_modes,
            size,
            vsync,
            refresh_millihertz,
            adapter_time,
            device_time,
        } = opened;
        let built = Instant::now();
        let mut renderer = Self::build(Some(surface), gpu, config, atlas, size, pacing);
        log::info!(
            "renderer: adapter {:.1} ms, device {:.1} ms, pipelines and buffers {:.1} ms",
            adapter_time.as_secs_f64() * 1000.0,
            device_time.as_secs_f64() * 1000.0,
            built.elapsed().as_secs_f64() * 1000.0
        );
        renderer.worker = Worker::spawn(
            renderer.device.clone(),
            renderer.queue.raw().clone(),
            renderer.gate.clone(),
            renderer.latency.clone(),
        );
        renderer.queue.set_deferred(renderer.worker.is_some());
        renderer.present_modes = present_modes;
        renderer.refresh_millihertz = refresh_millihertz;
        renderer.vsync = vsync;
        Ok(renderer)
    }

    pub async fn offscreen(
        instance: &wgpu::Instance,
        size: (u32, u32),
        atlas: &BlockAtlas,
    ) -> Result<Self, RenderError> {
        check_atlas(atlas)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                ..Default::default()
            })
            .await?;
        let adapter_info = adapter.get_info();
        let (device, queue) = open_device(&adapter).await?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            format: OFFSCREEN_FORMAT,
            width: size.0.max(1),
            height: size.1.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: FRAME_LATENCY,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            color_space: wgpu::SurfaceColorSpace::Auto,
            view_formats: Vec::new(),
        };
        let gpu = Gpu {
            device,
            queue,
            adapter_info,
            multi_draw: multi_draw_supported(&adapter),
        };
        Ok(Self::build(None, gpu, config, atlas, size, None))
    }

    fn build(
        surface: Option<wgpu::Surface<'static>>,
        gpu: Gpu,
        config: wgpu::SurfaceConfiguration,
        atlas: &BlockAtlas,
        size: (u32, u32),
        pacing: Option<Pacing>,
    ) -> Self {
        let Gpu {
            device,
            queue,
            adapter_info,
            multi_draw,
        } = gpu;
        crate::deferred::renderer_opened(adapter_info.backend);
        let gpu_timer = GpuTimer::new(&device, queue.get_timestamp_period());
        let gate = Arc::new(Gate::default());
        let queue = GatedQueue::new(queue, gate.clone());
        let frame_uniforms = FrameUniforms::new(&device);
        let frame_arena = FrameArena::new(&device);
        let format = config.format;
        let device_type = adapter_info.device_type;
        let (
            mut world,
            ui_renderer,
            box_renderer,
            entity_renderer,
            entities_v774_renderer,
            outline,
            sky,
            water_overlay,
            screen_overlay,
            cracks,
            weather_renderer,
            clouds,
            shadow_renderer,
            particles,
            tiles,
            panorama,
        ) = std::thread::scope(|scope| {
            let world = scope.spawn(|| {
                let mut world = WorldRenderer::new(
                    &device,
                    &queue,
                    &frame_uniforms,
                    atlas,
                    format,
                    device_type,
                    multi_draw,
                );
                world.set_occlusion_refresh(OCCLUSION_REFRESH);
                world
            });
            let ui_renderer = scope
                .spawn(|| UiRenderer::new(&device, &queue, &frame_uniforms, format, DEPTH_FORMAT));
            let box_renderer =
                scope.spawn(|| BoxRenderer::new(&device, &frame_uniforms, format, DEPTH_FORMAT));
            let entity_renderer =
                scope.spawn(|| EntityRenderer::new(&device, &frame_uniforms, format, DEPTH_FORMAT));
            let entities_v774_renderer = scope.spawn(|| {
                crate::v774::EntitiesV774::new(&device, &frame_uniforms, format, DEPTH_FORMAT)
            });
            let outline = scope
                .spawn(|| OutlineRenderer::new(&device, &frame_uniforms, format, DEPTH_FORMAT));
            let sky = scope
                .spawn(|| SkyRenderer::new(&device, &queue, &frame_uniforms, format, DEPTH_FORMAT));
            let water_overlay = scope.spawn(|| WaterOverlay::new(&device, format, DEPTH_FORMAT));
            let screen_overlay = scope.spawn(|| ScreenOverlay::new(&device, format, DEPTH_FORMAT));
            let cracks = scope.spawn(|| {
                CrackRenderer::new(
                    &device,
                    &frame_uniforms,
                    &queue,
                    atlas,
                    format,
                    DEPTH_FORMAT,
                )
            });
            let weather_renderer =
                scope.spawn(|| WeatherRenderer::new(&device, &queue, format, DEPTH_FORMAT));
            let clouds = scope.spawn(|| {
                CloudRenderer::new(&device, &queue, &frame_uniforms, format, DEPTH_FORMAT)
            });
            let shadow_renderer = scope.spawn(|| {
                ShadowRenderer::new(&device, &queue, &frame_uniforms, format, DEPTH_FORMAT)
            });
            let particles = scope
                .spawn(|| ParticleRenderer::new(&device, &frame_uniforms, format, DEPTH_FORMAT));
            let tiles =
                scope.spawn(|| TileRenderer::new(&device, &frame_uniforms, format, DEPTH_FORMAT));
            let panorama = scope.spawn(|| PanoramaRenderer::new(&device, &queue, format));
            (
                joined(world),
                joined(ui_renderer),
                joined(box_renderer),
                joined(entity_renderer),
                joined(entities_v774_renderer),
                joined(outline),
                joined(sky),
                joined(water_overlay),
                joined(screen_overlay),
                joined(cracks),
                joined(weather_renderer),
                joined(clouds),
                joined(shadow_renderer),
                joined(particles),
                joined(tiles),
                joined(panorama),
            )
        });
        let mut particles = particles;
        particles.set_atlas(&device, world.atlas_view());
        let mut screen_overlay = screen_overlay;
        screen_overlay.set_atlas(&device, world.atlas_view());
        particles.set_items(&device, &entity_renderer.sheet_view());
        let blur_pipelines = {
            let device = device.clone();
            Deferred::after_first_frame(move || BlurPipelines::new(&device, format, false))
        };
        let mut lod = LodRenderer::new(config.format, DEPTH_FORMAT, multi_draw);
        lod.set_palette(Some(Arc::new(LodPalette::from_atlas(atlas))));
        let depth_view = create_depth_view(&device, config.width, config.height, false);
        world.set_depth(&depth_view, config.width, config.height);
        log::info!("renderer ready, format {:?}", config.format);
        Self {
            surface,
            device,
            queue,
            config,
            world,
            ui: Ui::new(),
            ui_renderer,
            blur_background: false,
            blur_look: BlurLook::default(),
            blur_regions: false,
            background_blur: None,
            blur_pipelines,
            motion_weight: None,
            motion_blur: None,
            v774: false,
            shader_frame: None,
            shaders: None,
            glsl: None,
            shader_failure: None,
            shader_build: None,
            build_inline: false,
            #[cfg(test)]
            built_on: None,
            boxes: Boxes::default(),
            box_renderer,
            entities: EntityMesh::default(),
            entities_v774: crate::v774::EntityMeshV774::default(),
            hand_v774: crate::v774::EntityMeshV774::default(),
            gui_v774: crate::v774::EntityMeshV774::default(),
            gui_v774_at: None,
            hd_capes: Vec::new(),
            gui_entities: EntityMesh::default(),
            hand_entities: EntityMesh::default(),
            entity_renderer,
            entities_v774_renderer,
            outline,
            outline_target: Vec::new(),
            sky,
            water_overlay,
            screen_overlay,
            sky_state: SkyState::default(),
            sky_preview: None,
            weather: WeatherView::default(),
            weather_renderer,
            clouds,
            cloud_settings: CloudSettings::default(),
            cloud_ticks: 0.0,
            cloud_weather: Weather::default(),
            particles,
            particle_batch: ParticleBatch::default(),
            shadows: Shadows::default(),
            shadow_renderer,
            entity_shadows: true,
            view_bobbing: true,
            view_bob: Bobbing::default(),
            view_roll: 0.0,
            view_warp: Mat4::IDENTITY,
            hand_fov_scale: 1.0,
            hand_offset: Mat4::IDENTITY,
            panorama,
            panorama_active: false,
            panorama_plain: false,
            panorama_time: 0.0,
            cracks,
            crack_list: Vec::new(),
            face_crack_list: Vec::new(),
            tiles,
            lod,
            started: Instant::now(),
            depth_view,
            render_scale: render_scale::FULL_PERCENT,
            scaled: None,
            cull_readback: None,
            suspended: size.0 == 0 || size.1 == 0,
            drew_frame: false,
            adapter_info,
            pacing,
            offscreen: None,
            capture_requested: false,
            screenshot: None,
            present_modes: Vec::new(),
            last_timings: RenderTimings::default(),
            last_fog: None,
            hit_colour: ([1.0, 0.0, 0.0], VANILLA_HURT_FLASH),
            frame_uniforms,
            frame_arena,
            gpu_timer,
            gate,
            worker: None,
            presented: 0,
            input_stamps: Vec::new(),
            track_presents: false,
            presents: Vec::new(),
            refresh_millihertz: None,
            vsync: true,
            low_latency: false,
            latency: Arc::new(AtomicBool::new(false)),
            fullscreen: false,
        }
    }

    pub fn vsync(&self) -> bool {
        self.vsync
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        if self.surface.is_none() || self.vsync == vsync {
            return;
        }
        self.vsync = vsync;
        self.config.present_mode =
            choose_present_mode(&self.present_modes, vsync, self.adapter_info.backend);
        log::info!("present mode {:?}", self.config.present_mode);
        self.config.desired_maximum_frame_latency =
            frame_latency(self.config.present_mode, self.low_latency);
        self.pacing = create_pacing(
            &self.device,
            &self.config,
            vsync,
            self.refresh_millihertz,
            self.fullscreen,
            self.low_latency,
        );
        self.reconfigure();
    }

    pub fn low_latency(&self) -> bool {
        self.low_latency
    }

    pub fn set_low_latency(&mut self, low_latency: bool) {
        if self.low_latency == low_latency {
            return;
        }
        self.low_latency = low_latency;
        self.latency.store(low_latency, Ordering::Relaxed);
        self.config.desired_maximum_frame_latency =
            frame_latency(self.config.present_mode, low_latency);
        if let Some(pacing) = &mut self.pacing {
            pacing.in_flight = InFlight::new(frames_in_flight(low_latency));
        }
        if let Some(offscreen) = &mut self.offscreen {
            offscreen.in_flight = InFlight::new(frames_in_flight(low_latency));
        }
        if self.surface.is_some() {
            self.reconfigure();
        }
    }

    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        if self.fullscreen == fullscreen {
            return;
        }
        self.fullscreen = fullscreen;
        if let Some(pacing) = &mut self.pacing {
            pacing.pacer = PresentPacer::new(self.refresh_millihertz, fullscreen);
        }
    }

    pub fn set_render_distance(&mut self, chunks: Option<u32>) {
        self.world.set_render_distance(chunks);
    }

    pub fn set_lod_source(&mut self, source: Option<Arc<dyn SurfaceSource>>) {
        self.lod.set_source(source);
    }

    pub fn set_far_distance(
        &mut self,
        chunks: Option<u32>,
        near_chunks: u32,
        exact_chunks: u32,
        detail: FarDetail,
    ) {
        self.lod.set_config(chunks.map(|chunks| LodConfig {
            chunks,
            near_chunks,
            exact_chunks,
            detail,
        }));
    }

    pub fn lod_stats(&self) -> LodStats {
        self.lod.stats()
    }

    pub fn far_terrain_active(&self) -> bool {
        self.sky_state.dimension == Dimension::Overworld && self.lod.active_chunks().is_some()
    }

    pub fn settle_lod(&mut self, camera: &Camera, timeout: Duration) -> bool {
        self.lod
            .settle(&self.device, &self.queue, camera.position, timeout)
    }

    pub fn set_boss_darken(&mut self, amount: f32) {
        self.world.set_boss_darken(amount);
    }

    pub fn set_brightness(&mut self, gamma: f32) {
        self.world.set_gamma(gamma);
    }

    pub fn set_ambient_light(&mut self, ambient: f32) {
        self.world.set_ambient_light(ambient);
    }

    pub fn present_hold(&mut self, now: Instant) -> Option<Instant> {
        self.pacing.as_mut()?.pacer.hold(now)
    }

    pub fn presented_frames(&self) -> u64 {
        self.presented
    }

    pub fn track_presents(&mut self) {
        self.track_presents = true;
    }

    pub fn mark_input(&mut self, at: Instant) {
        if self.track_presents && self.input_stamps.is_empty() {
            self.input_stamps.push(at);
        }
    }

    pub fn mark_input_now(&mut self) {
        if self.track_presents && self.input_stamps.is_empty() {
            self.input_stamps.push(Instant::now());
        }
    }

    pub fn take_presents(&mut self, mut each: impl FnMut(&Presented)) {
        if let Some(worker) = &self.worker {
            while let Ok(presented) = worker.delays.try_recv() {
                each(&presented);
            }
        }
        for presented in self.presents.drain(..) {
            each(&presented);
        }
    }

    pub fn last_timings(&self) -> RenderTimings {
        self.last_timings
    }

    pub fn set_terrain_settings(&mut self, settings: crate::mesher::TerrainSettings) {
        self.world.set_terrain_settings(settings);
        self.particles
            .set_atlas(&self.device, self.world.atlas_view());
        self.screen_overlay
            .set_atlas(&self.device, self.world.atlas_view());
    }

    pub fn set_gpu_timing(&mut self, enabled: bool) {
        self.gpu_timer.set_enabled(&self.device, enabled);
    }

    pub fn gpu_timing_mode(&self) -> TimingMode {
        self.gpu_timer.mode()
    }

    pub fn gpu_timings(&self) -> GpuTimings {
        self.gpu_timer.timings()
    }

    pub fn reset_gpu_timings(&mut self) {
        self.gpu_timer.reset();
    }

    pub fn set_gpu_sample_every(&mut self, frames: u64) {
        self.gpu_timer.set_sample_every(frames);
    }

    pub fn gpu_frame(&self) -> u64 {
        self.gpu_timer.frame()
    }

    pub fn drain_gpu_frames(&mut self, each: impl FnMut(&GpuFrame)) {
        self.gpu_timer.drain_frames(each);
    }

    pub fn present_mode(&self) -> wgpu::PresentMode {
        self.config.present_mode
    }

    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    pub fn world(&self) -> &WorldRenderer {
        &self.world
    }

    pub fn world_mut(&mut self) -> &mut WorldRenderer {
        &mut self.world
    }

    pub fn set_eye_in_solid(&mut self, solid: bool) {
        self.world.set_eye_in_solid(solid);
    }

    pub fn set_occlusion_culling(&mut self, enabled: bool) {
        self.world.set_occlusion_culling(enabled);
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn ui_mut(&mut self) -> &mut Ui {
        &mut self.ui
    }

    pub fn set_block_atlas(&mut self, atlas: &BlockAtlas) -> Result<(), RenderError> {
        check_atlas(atlas)?;
        let limit = self.device.limits().max_texture_dimension_2d;
        if atlas.image.width > limit || atlas.image.height > limit {
            return Err(RenderError::InvalidAtlas);
        }
        self.world.set_atlas(atlas);
        self.lod
            .set_palette(Some(Arc::new(LodPalette::from_atlas(atlas))));
        self.particles
            .set_atlas(&self.device, self.world.atlas_view());
        self.screen_overlay
            .set_atlas(&self.device, self.world.atlas_view());
        self.cracks = CrackRenderer::new(
            &self.device,
            &self.frame_uniforms,
            &self.queue,
            atlas,
            self.config.format,
            DEPTH_FORMAT,
        );
        Ok(())
    }

    pub fn set_gui_region(&self, x: u32, y: u32, image: &Image) -> bool {
        self.ui_renderer.set_gui_region(&self.queue, x, y, image)
            && self
                .entity_renderer
                .set_gui_region(&self.queue, x, y, image)
    }

    pub fn set_motion_blur(&mut self, weight: Option<f32>) {
        self.motion_weight = weight;
    }

    /// Which way and how far entities cast shadows with the shader pack that runs. `None` if they do not. Those out
    /// of view may then still have a shadow in it.
    pub fn entity_shadow_sweep(&self) -> Option<Vec3> {
        self.glsl.as_ref().and_then(GlslPipeline::entity_sweep)
    }

    /// The title screen can hand this device to a 1.21.11 game and get it back later.
    /// Stock rendering is mandatory there even for a late background completion.
    pub fn set_v774(&mut self, active: bool) {
        self.v774 = active;
        if active {
            self.set_shaders(None);
        }
    }

    /// The shader pack to run over the world; `None` draws without one and frees its targets.
    ///
    /// A new pack's pipelines are made on another thread; this also installs them once they are ready, so the client
    /// calls it every frame before it builds the frame's meshes.
    pub fn set_shaders(&mut self, frame: Option<ShaderFrame>) {
        let frame = frame.filter(|_| !self.v774);
        // Pipelines for anything but the new frame's programs are never installed.
        let wanted = |build: &ShaderBuild| {
            frame
                .as_ref()
                .is_some_and(|frame| Arc::ptr_eq(&frame.programs, &build.programs))
        };
        if self
            .shader_build
            .as_ref()
            .is_some_and(|build| !wanted(build))
        {
            self.shader_build = None;
        }
        self.poll_shaders();
        let same = match (&self.shader_frame, &frame) {
            (None, None) => true,
            (Some(old), Some(new)) => Arc::ptr_eq(&old.programs, &new.programs),
            _ => false,
        };
        let pack_for_pack = self.shader_frame.is_some() && frame.is_some();
        self.shader_frame = frame;
        if same {
        } else if pack_for_pack {
            // Another pack in place of one: the scene targets stay as they are, and the pack drawn now keeps being
            // drawn until the new one's pipelines are installed (`install_shaders`).
            self.rebuild_shaders(self.scene_size());
        } else {
            self.gate.wait_idle();
            self.queue.flush_deferred();
            self.rebuild_scene_targets();
        }
    }

    /// Whether the pipelines of the pack of the last `set_shaders` are still being made; until they are installed,
    /// the pack before it or the stock picture is drawn.
    pub fn shader_building(&self) -> bool {
        self.shader_build.is_some()
    }

    /// Why the pack of the last `set_shaders` does not run.
    pub fn shader_error(&self) -> Option<&str> {
        self.shader_failure.as_ref().map(|(_, _, error)| &**error)
    }

    pub fn set_background_blur(&mut self, enabled: bool) {
        self.blur_background = enabled;
    }

    pub fn set_background_look(&mut self, look: BlurLook) {
        self.blur_look = look;
    }

    pub fn set_region_blur(&mut self, enabled: bool) {
        self.blur_regions = enabled;
    }

    pub fn set_theme_image(&mut self, size: (u32, u32), rgba: &[u8]) -> bool {
        self.ui_renderer
            .set_theme_image(&self.device, &self.queue, size, rgba)
    }

    /// The glyph sheet world labels (name tags) are drawn from.
    pub fn set_label_font(&self, sheet: &Image) -> bool {
        self.entity_renderer.set_label_font(&self.queue, sheet)
    }

    pub fn set_gui_atlas(&self, rgba: &[u8]) -> bool {
        self.entity_renderer.set_font(&self.queue, rgba);
        self.ui_renderer.set_gui(&self.queue, rgba)
    }

    pub fn set_torch_flicker(&mut self, flicker: f32) {
        self.world.set_torch_flicker(flicker);
    }

    pub fn set_fullbright(&mut self, strength: f32) {
        self.world.set_fullbright(strength);
    }

    pub fn set_sky_state(&mut self, state: SkyState) {
        self.sky_state = state;
        self.world.set_end_light(state.dimension == Dimension::End);
        self.world
            .set_nether_faces(state.modern_water_fog && state.dimension == Dimension::Nether);
        self.world.set_night_vision(state.night_vision);
        Self::apply_sun(
            &mut self.world,
            celestial_angle(state.time),
            self.weather,
            state.modern_water_fog,
        );
    }

    /// The sun brightness of the lightmap. 1.8.9 folds the weather into it; the 1.21.11 lightmap
    /// scales the sky light level per channel with the weather (`rain_light`).
    fn apply_sun(world: &mut WorldRenderer, angle: f32, weather: WeatherView, modern: bool) {
        if !modern {
            world.set_sun_brightness(weathered_sun_brightness(angle, weather));
            world.set_sky_scale(0.0, 0.0);
            return;
        }
        let time_only = WeatherView {
            rain: 0.0,
            thunder: 0.0,
            ..weather
        };
        world.set_sun_brightness(weathered_sun_brightness(angle, time_only));
        let (blue, red_green) = crate::daylight::rain_light(weather.rain, weather.thunder);
        world.set_sky_scale(red_green, blue);
    }

    pub fn set_weather(&mut self, weather: WeatherView) {
        self.weather = weather.clamped();
    }

    pub fn set_weather_textures(&mut self, rain: &Image, snow: &Image) -> bool {
        self.weather_renderer.set_textures(rain, snow)
    }

    pub fn set_rain_columns(&mut self, columns: &[RainColumn], radius: i32) {
        self.weather_renderer.set_columns(columns, radius);
    }

    pub fn set_bolts(&mut self, bolts: &[Bolt]) {
        self.weather_renderer.set_bolts(bolts);
    }

    pub fn set_sky_textures(&mut self, sun: &Image, moon_phases: &Image) -> bool {
        self.sky.set_textures(sun, moon_phases)
    }

    pub fn set_pack_sky(&mut self, layers: &[crate::custom_sky::PackLayer]) {
        self.sky.set_pack_layers(layers);
    }

    pub fn set_custom_sky(&mut self, look: Option<crate::custom_sky::CustomSkyLook>) {
        self.sky.set_custom(look);
    }

    pub fn set_sky_preview(&mut self, preview: Option<crate::custom_sky::SkyPreview>) {
        self.sky_preview = preview;
    }

    pub fn set_water_overlay_texture(&mut self, image: &Image) -> bool {
        self.water_overlay
            .set_texture(&self.device, &self.queue, image)
    }

    pub fn set_screen_overlay_textures(&mut self, images: &[Option<Image>; 4]) {
        self.screen_overlay
            .set_textures(&self.device, &self.queue, images);
    }

    pub fn set_freeze_overlay_texture(&mut self, image: &Image) {
        self.screen_overlay
            .set_freeze_texture(&self.device, &self.queue, image);
    }

    pub fn set_camera_overlay_texture(&mut self, image: Option<(&Image, bool)>) {
        self.screen_overlay
            .set_camera_overlay(&self.device, &self.queue, image);
    }

    pub fn set_spyglass_texture(&mut self, image: &Image) {
        self.screen_overlay
            .set_spyglass_texture(&self.device, &self.queue, image);
    }

    pub fn set_nausea_texture(&mut self, image: &Image) {
        self.screen_overlay
            .set_nausea_texture(&self.device, &self.queue, image);
    }

    pub fn set_screen_overlay(&mut self, view: OverlayView) {
        self.screen_overlay.set_view(view);
    }

    pub fn set_water_view(&mut self, view: Option<WaterView>) {
        self.water_overlay.set_view(view);
    }

    pub fn set_cloud_texture(&mut self, image: &Image) -> bool {
        self.clouds.set_mask(image)
    }

    pub fn set_cloud_layer(&mut self, layer: Option<CloudLayer>) {
        self.clouds.set_layer(layer);
    }

    pub fn set_cloud_settings(&mut self, settings: CloudSettings) {
        self.cloud_settings = settings;
    }

    pub fn set_cloud_ticks(&mut self, ticks: f64) {
        self.cloud_ticks = ticks;
    }

    pub fn set_cloud_weather(&mut self, rain: f32, thunder: f32) {
        self.cloud_weather = Weather { rain, thunder };
    }

    pub fn set_entity_shadows(&mut self, enabled: bool) {
        self.entity_shadows = enabled;
    }

    pub fn set_shadow_texture(&mut self, image: &Image) -> bool {
        self.shadow_renderer.set_texture(image)
    }

    pub fn shadows_mut(&mut self) -> &mut Shadows {
        &mut self.shadows
    }

    pub fn set_view_bobbing(&mut self, enabled: bool) {
        self.view_bobbing = enabled;
    }

    pub fn set_view_roll(&mut self, degrees: f32) {
        self.view_roll = degrees;
    }

    pub fn set_view_warp(&mut self, warp: Mat4) {
        self.view_warp = warp;
    }

    pub fn set_view_bob(&mut self, bobbing: Bobbing) {
        self.view_bob = bobbing;
    }

    pub fn set_hand_offset(&mut self, offset: Mat4) {
        self.hand_offset = offset;
    }

    pub fn set_hand_fov_scale(&mut self, scale: f32) {
        self.hand_fov_scale = scale;
    }

    pub fn set_panorama_textures(&mut self, faces: &[Image; 6]) -> bool {
        self.panorama.set_textures(faces)
    }

    pub fn set_panorama(&mut self, active: bool, seconds: f64) {
        self.panorama_active = active;
        self.panorama_plain = false;
        self.panorama_time = seconds;
    }

    /// The 1.21.11 panorama for this frame, or none.
    pub fn set_plain_panorama(&mut self, seconds: Option<f64>) {
        self.panorama_active = seconds.is_some();
        self.panorama_plain = true;
        self.panorama_time = seconds.unwrap_or_default();
    }

    pub fn set_armour_textures(&self, textures: &[Option<Image>]) {
        self.entity_renderer.set_armour(&self.queue, textures);
    }

    pub fn set_mob_textures(&self, textures: &[Option<Image>]) {
        self.entity_renderer.set_mob_textures(&self.queue, textures);
    }

    /// Sets the glint clock for enchanted items, armour and other glints drawn
    /// in the world, the hand and GUI entities.
    pub fn set_glint_time(&mut self, seconds: f32) {
        self.entity_renderer.set_glint_time(seconds);
    }

    pub fn set_glint_texture(&self, image: &Image) -> bool {
        let ui = self.ui_renderer.set_glint(&self.queue, &image.rgba);
        self.entity_renderer.set_glint(&self.queue, image) && ui
    }

    pub fn set_map_art(&self, art: &[Image; 3]) -> bool {
        self.entity_renderer
            .set_map_art(&self.queue, &art[0], &art[1], &art[2])
    }

    pub fn set_map_texture(&self, slot: u16, rgba: &[u8]) -> bool {
        self.entity_renderer.set_map(&self.queue, slot, rgba)
    }

    pub fn set_player_skins(&self, steve: &Image, alex: &Image) -> bool {
        self.entity_renderer.set_skins(&self.queue, steve, alex)
    }

    pub fn set_hd_cape(
        &mut self,
        index: u16,
        base: &Image,
        frames: Image,
        frame: Duration,
    ) -> bool {
        let faces = split_faces(&frames);
        if faces.is_empty()
            || frame.is_zero()
            || !self.entity_renderer.set_hd_cape(&self.queue, index, base)
        {
            return false;
        }
        if let Some(face) = faces.first() {
            self.ui_renderer.set_cape_face(&self.queue, index, face);
        }
        self.hd_capes.retain(|(known, _)| *known != index);
        self.hd_capes.push((
            index,
            HdCape {
                faces,
                frame,
                started: Instant::now(),
                shown: None,
            },
        ));
        true
    }

    fn animate_hd_capes(&mut self, now: Instant) {
        let hold = self.gui_entities.holds_capes();
        for (index, cape) in &mut self.hd_capes {
            if !self.entities.uses_hd_cape(*index) && !self.gui_entities.uses_hd_cape(*index) {
                continue;
            }
            let ticks =
                now.saturating_duration_since(cape.started).as_nanos() / cape.frame.as_nanos();
            let shown = if hold {
                0
            } else {
                (ticks % cape.faces.len() as u128) as usize
            };
            if cape.shown != Some(shown)
                && let Some(face) = cape.faces.get(shown)
            {
                self.entity_renderer
                    .set_hd_cape_front(&self.queue, *index, face);
                cape.shown = Some(shown);
            }
        }
    }

    pub fn set_cosmetic_texture(&self, index: u16, image: &Image) -> bool {
        self.entity_renderer
            .set_cosmetic_texture(&self.queue, index, image)
    }

    pub fn set_skin_slot(&self, slot: u16, image: &Image) -> bool {
        if !self.entity_renderer.set_slot(&self.queue, slot, image) {
            return false;
        }
        if image.height == SKIN_SIZE {
            let (x, y) = skull_gui_origin(slot);
            let bytes = (SKIN_SIZE * SKULL_SKIN_ROWS * 4) as usize;
            self.ui_renderer.write_gui_region(
                &self.queue,
                [x, y, SKIN_SIZE, SKULL_SKIN_ROWS],
                &image.rgba[..bytes],
            );
        }
        true
    }

    pub fn set_server_icon(&self, slot: u16, image: &Image) -> bool {
        image.width == image.height
            && (image.width == ICON_SIZE || image.width == 2 * ICON_SIZE)
            && self.ui_renderer.set_icon(&self.queue, slot, &image.rgba)
    }

    pub fn entities_mut(&mut self) -> &mut EntityMesh {
        &mut self.entities
    }

    pub fn entities_v774_mut(&mut self) -> &mut crate::v774::EntityMeshV774 {
        &mut self.entities_v774
    }

    /// The 1.21.11 model drawn in the GUI (the inventory's player) and where it stands; `None`
    /// hides it. The mesh keeps its quads between frames.
    pub fn gui_v774_mut(&mut self) -> &mut crate::v774::EntityMeshV774 {
        &mut self.gui_v774
    }

    pub fn set_gui_v774_at(&mut self, at: Option<(f32, f32)>) {
        self.gui_v774_at = at;
    }

    pub fn hand_v774_mut(&mut self) -> &mut crate::v774::EntityMeshV774 {
        &mut self.hand_v774
    }

    pub fn write_entity_v774_texture(&self, slot: u16, tex_size: [u32; 2], rgba: &[u8]) -> bool {
        self.entities_v774_renderer
            .write_texture(&self.queue, slot, tex_size, rgba)
    }

    pub fn gui_entities_mut(&mut self) -> &mut EntityMesh {
        &mut self.gui_entities
    }

    pub fn hand_entities_mut(&mut self) -> &mut EntityMesh {
        &mut self.hand_entities
    }

    pub fn set_particle_sheet(&mut self, image: &Image) -> bool {
        self.particles.set_sheet(&self.device, &self.queue, image)
    }

    pub fn set_footprint_texture(&mut self, image: &Image) -> bool {
        self.particles
            .set_footprint(&self.device, &self.queue, image)
    }

    pub fn particle_batch_mut(&mut self) -> &mut ParticleBatch {
        &mut self.particle_batch
    }

    pub fn set_block_animations(&mut self, animator: mako_assets::Animator) {
        self.world.set_animations(animator);
    }

    pub fn advance_block_animations(&mut self, seconds: f64, all: bool) {
        self.world.advance_animations(seconds, all);
    }

    pub fn set_outline(&mut self, target: Option<(Vec3, Vec3)>) {
        self.outline_target.clear();
        self.outline_target.extend(target);
    }

    /// Outlines several boxes at once, at most `MAX_OUTLINE_BOXES`.
    pub fn set_outline_boxes(&mut self, boxes: &[(Vec3, Vec3)]) {
        self.outline_target.clear();
        self.outline_target.extend_from_slice(boxes);
    }

    pub fn set_outline_style(&mut self, style: OutlineStyle) {
        self.outline.set_style(style);
    }

    pub fn set_hit_colour(&mut self, rgb: [f32; 3], strength: f32) {
        self.hit_colour = (rgb, strength);
    }

    pub fn set_cracks(&mut self, cracks: &[Crack]) {
        self.crack_list.clear();
        self.crack_list.extend_from_slice(cracks);
    }

    pub fn set_face_cracks(&mut self, cracks: &[FaceCrack]) {
        self.face_crack_list.clear();
        self.face_crack_list.extend_from_slice(cracks);
    }

    pub fn set_tile_sheet(&self, image: &Image) -> bool {
        self.tiles.set_sheet(&self.queue, image)
    }

    pub fn set_tile_region(&self, rect: mako_assets::SheetRect, image: &Image) -> bool {
        self.tiles.set_region(&self.queue, rect, image)
    }

    pub fn needs_tile_normals(&self) -> bool {
        self.glsl.as_ref().is_some_and(GlslPipeline::draws_tiles)
    }

    pub fn needs_entity_attributes(&self) -> bool {
        self.glsl.as_ref().is_some_and(GlslPipeline::draws_entities)
    }

    pub fn set_static_normals(&mut self, normals: &[[f32; 4]]) {
        self.tiles
            .upload_static_normals(&self.device, &self.queue, normals);
    }

    pub fn set_dynamic_normals(&mut self, normals: &[[f32; 4]]) {
        self.tiles
            .upload_dynamic_normals(&self.device, &self.queue, normals);
    }

    /// `origin` is the integer block the tile vertices (static and the
    /// dynamic ones that follow) are relative to; zero for absolute positions.
    pub fn set_tiles_static(
        &mut self,
        opaque: &[TileVertex],
        beams: &[TileVertex],
        origin: glam::IVec3,
    ) {
        self.tiles
            .upload_static(&self.device, &self.queue, (opaque, beams), origin);
    }

    pub fn set_tiles_dynamic(&mut self, vertices: &[TileVertex]) {
        self.tiles
            .upload_dynamic(&self.device, &self.queue, vertices);
    }

    pub fn boxes_mut(&mut self) -> &mut Boxes {
        &mut self.boxes
    }

    pub fn request_screenshot(&mut self) {
        self.capture_requested = true;
    }

    pub fn take_screenshot(&mut self) -> Option<Screenshot> {
        self.screenshot.take()
    }

    fn read_frame(&self, frame: &wgpu::Texture) -> Option<Screenshot> {
        if !self.config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
            log::warn!("the surface cannot be copied, no screenshot");
            return None;
        }
        let (width, height) = (self.config.width, self.config.height);
        let Some(pixel_bytes) = capture_pixel_bytes(self.config.format) else {
            log::warn!(
                "surface format {:?} is not supported for screenshots",
                self.config.format
            );
            return None;
        };
        let row = width * pixel_bytes as u32;
        let padded =
            row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screenshot"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            frame.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(encoder.finish()));
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        if let Err(error) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            log::warn!("cannot wait for the screenshot copy: {error}");
            return None;
        }
        if !matches!(receiver.recv(), Ok(Ok(()))) {
            log::warn!("cannot map the screenshot buffer");
            return None;
        }
        let Ok(mapped) = buffer.slice(..).get_mapped_range() else {
            log::warn!("cannot read the screenshot buffer");
            return None;
        };
        let mut rgba = Vec::with_capacity((row * height) as usize);
        for line in mapped.chunks(padded as usize).take(height as usize) {
            for pixel in line[..row as usize].chunks_exact(pixel_bytes) {
                rgba.extend_from_slice(&capture_pixel(self.config.format, pixel));
            }
        }
        drop(mapped);
        buffer.unmap();
        Some(Screenshot {
            width,
            height,
            rgba,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            self.suspended = true;
            return;
        }
        self.suspended = false;
        if width == self.config.width && height == self.config.height {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.reconfigure();
    }

    fn reconfigure(&mut self) {
        self.gate.wait_idle();
        self.queue.flush_deferred();
        if let Some(surface) = &self.surface {
            surface.configure(&self.device, &self.config);
        }
        self.rebuild_scene_targets();
        if let Some(pacing) = &mut self.pacing {
            pacing.unpresented = create_unpresented_view(&self.device, &self.config);
        }
        self.offscreen = None;
    }

    pub fn set_render_scale(&mut self, percent: u8) {
        let percent = render_scale::clamp_percent(percent);
        if percent == self.render_scale {
            return;
        }
        self.render_scale = percent;
        self.gate.wait_idle();
        self.queue.flush_deferred();
        self.rebuild_scene_targets();
    }

    /// Which full-screen post passes would run this frame, as `POST_*` bits, for frame recordings.
    pub fn post_parts(&self) -> u8 {
        let mut parts = 0;
        if self.motion_weight.is_some() {
            parts |= POST_MOTION_BLUR;
        }
        if self.panorama_active {
            parts |= POST_PANORAMA;
        }
        if self.blur_background {
            parts |= POST_MENU_BLUR;
        }
        if self.blur_regions && self.ui.has_blur() {
            parts |= POST_HUD_BLUR;
        }
        if self.render_scale < render_scale::FULL_PERCENT {
            parts |= POST_RENDER_SCALE;
        }
        if (self.shaders.is_some() || self.glsl.is_some()) && !self.panorama_active {
            parts |= POST_SHADERS;
        }
        parts
    }

    pub fn render_scale(&self) -> u8 {
        self.render_scale
    }

    pub fn scene_size(&self) -> (u32, u32) {
        self.scaled
            .as_ref()
            .map_or_else(|| self.size(), ScaledScene::size)
    }

    fn rebuild_scene_targets(&mut self) {
        self.scaled = None;
        self.motion_blur = None;
        let pack = self.shader_frame.is_some();
        let depth = self.depth_view.texture();
        let copy = pack && self.render_scale >= render_scale::FULL_PERCENT;
        if (depth.width(), depth.height()) != self.size()
            || depth.usage().contains(wgpu::TextureUsages::COPY_SRC) != copy
        {
            self.depth_view =
                create_depth_view(&self.device, self.config.width, self.config.height, copy);
        }
        if self.render_scale < render_scale::FULL_PERCENT {
            let size = render_scale::scaled_size(self.size(), self.render_scale);
            let depth = create_depth_view(&self.device, size.0, size.1, pack);
            self.scaled = Some(ScaledScene::new(
                &self.device,
                self.config.format,
                size,
                depth,
            ));
        }
        let (width, height) = self.scene_size();
        let depth = self
            .scaled
            .as_ref()
            .map_or(&self.depth_view, |scaled| &scaled.depth);
        self.world.set_depth(depth, width, height);
        self.rebuild_shaders((width, height));
    }

    fn rebuild_shaders(&mut self, size: (u32, u32)) {
        let programs = self
            .shader_frame
            .as_ref()
            .map(|frame| frame.programs.clone());
        if let Some(programs) = &programs {
            if let Some(shaders) = self.shaders.as_mut().filter(|s| s.runs(programs)) {
                shaders.resize(&self.device, size);
                return;
            }
            if let Some(glsl) = self.glsl.as_mut().filter(|glsl| glsl.runs(programs)) {
                match glsl.resize(&self.device, size) {
                    Ok(()) => return,
                    // Not a reason to give up on the pack: it is made again, for this size.
                    Err(error) => log::warn!("shader pack {} is rebuilt: {error}", programs.name),
                }
            }
        }
        let Some(programs) = programs else {
            self.drop_shaders();
            self.shader_build = None;
            self.shader_failure = None;
            return;
        };
        let failed = self.shader_failure.as_ref();
        if failed.is_some_and(|(failed, at, _)| Arc::ptr_eq(failed, &programs) && *at == size) {
            // A pack that does not build leaves the stock picture, not the one before it.
            self.drop_shaders();
            return;
        }
        // Another pack keeps being drawn until this one is installed, and is dropped then; it follows the size.
        if let Some(shaders) = &mut self.shaders {
            shaders.resize(&self.device, size);
        }
        if let Some(Err(error)) = self
            .glsl
            .as_mut()
            .map(|glsl| glsl.resize(&self.device, size))
        {
            log::warn!("the shader pack before is dropped early: {error}");
            self.drop_shaders();
        }
        self.shader_failure = None;
        // The size is fixed once they arrive.
        let building = self.shader_build.as_ref();
        if building.is_some_and(|build| Arc::ptr_eq(&build.programs, &programs)) {
            return;
        }
        self.start_shader_build(programs, size);
    }

    /// Frees the running pack and everything stock renderers keep for it.
    fn drop_shaders(&mut self) {
        self.shaders = None;
        if self.glsl.take().is_some() {
            self.world.clear_pack_resources();
            self.sky.clear_pack();
            self.entity_renderer.set_pack(&self.queue, false);
        }
        self.tiles.clear_normals();
    }

    fn start_shader_build(&mut self, programs: Arc<ProgramSet>, size: (u32, u32)) {
        let device = self.device.clone();
        let queue = self.queue.recording();
        let format = self.config.format;
        let layouts = OwnedLayouts {
            world: self.world.layout().clone(),
            entities: self.entity_renderer.layout().clone(),
            sky: self.sky.layout().clone(),
            clouds: self.clouds.layout().clone(),
            tiles: self.tiles.layout().clone(),
            weather: self.weather_renderer.layout().clone(),
            particles: self.particles.layout().clone(),
            cracks: self.cracks.as_ref().map(|cracks| cracks.layout().clone()),
        };
        let (send, made) = mpsc::channel();
        let job = {
            let (programs, queue) = (programs.clone(), queue.clone());
            move || {
                let built = build_shaders(&device, &queue, format, size, &programs, &layouts);
                let _ = send.send((thread::current().id(), built));
            }
        };
        let build = ShaderBuild {
            programs,
            size,
            queue,
            started: Instant::now(),
            made,
        };
        if self.build_inline {
            job();
        } else if let Err(error) = thread::Builder::new()
            .name("shader-pipelines".into())
            .spawn(job)
        {
            let error = format!("cannot start building the pipelines: {error}");
            self.drop_shaders();
            self.shader_failure = Some((build.programs, size, error));
            return;
        }
        self.shader_build = Some(build);
        if self.build_inline {
            self.wait_for_shaders();
        }
    }

    /// Installs the pipelines of the pack once they are made, without waiting for them.
    pub fn poll_shaders(&mut self) {
        let Some(build) = &self.shader_build else {
            return;
        };
        let made = match build.made.try_recv() {
            Ok(made) => made,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => (
                thread::current().id(),
                Err("the pipeline thread stopped".to_owned()),
            ),
        };
        if let Some(build) = self.shader_build.take() {
            self.install_shaders(build, made);
        }
    }

    /// Waits for the pipelines being made and installs them. How long installing took, if there were any.
    pub fn wait_for_shaders(&mut self) -> Option<Duration> {
        let mut installed = None;
        while let Some(build) = self.shader_build.take() {
            let made = build.made.recv().unwrap_or_else(|_| {
                (
                    thread::current().id(),
                    Err("the pipeline thread stopped".to_owned()),
                )
            });
            let started = Instant::now();
            self.install_shaders(build, made);
            installed = Some(started.elapsed());
        }
        installed
    }

    fn install_shaders(
        &mut self,
        build: ShaderBuild,
        (_thread, made): (thread::ThreadId, Result<BuiltShaders, String>),
    ) {
        #[cfg(test)]
        {
            self.built_on = Some(_thread);
        }
        let ready = build.started.elapsed();
        let started = Instant::now();
        let size = self.scene_size();
        let name = build.programs.name.clone();
        let made = made.and_then(|built| match built {
            BuiltShaders::Glsl(mut glsl) if build.size != size => glsl
                .resize(&self.device, size)
                .map(|()| BuiltShaders::Glsl(glsl)),
            BuiltShaders::Wgsl(mut shaders) if build.size != size => {
                shaders.resize(&self.device, size);
                Ok(BuiltShaders::Wgsl(shaders))
            }
            built => Ok(built),
        });
        match made {
            Ok(built) => {
                // The pack drawn until now goes only here, so that a switch shows no stock frames in between.
                self.drop_shaders();
                self.queue.absorb(&build.queue);
                match built {
                    BuiltShaders::Glsl(glsl) => {
                        if let Some(table) = glsl.entity_table() {
                            self.world.set_entity_table(Some(table));
                        }
                        self.entity_renderer
                            .set_pack(&self.queue, glsl.draws_entities());
                        if glsl.draws_sky() {
                            self.sky.prepare_pack();
                        }
                        self.glsl = Some(*glsl);
                    }
                    BuiltShaders::Wgsl(shaders) => self.shaders = Some(*shaders),
                }
                log::info!(
                    "shader pack {name}: ready {ready:?} after the request, installed on the render thread in {:?}",
                    started.elapsed()
                );
            }
            Err(error) if build.size != size => {
                // Made for an older size: try again rather than give up on the pack.
                log::warn!("shader pack {name} is rebuilt for the new size: {error}");
                self.start_shader_build(build.programs, size);
            }
            Err(error) => {
                log::error!("shader pack {name} does not build: {error}");
                // The stock picture with the error, rather than a pack that is no longer the one picked.
                self.drop_shaders();
                self.shader_failure = Some((build.programs, size, error));
            }
        }
    }

    fn draw_frame(
        &mut self,
        camera: &Camera,
        view: &wgpu::TextureView,
    ) -> (wgpu::CommandEncoder, Option<Readback>) {
        self.gpu_timer.begin_frame();
        let mut encoder = self.encode_frame(camera, view);
        if !std::mem::replace(&mut self.drew_frame, true) {
            crate::deferred::first_frame_drawn();
        }
        let readback = self.gpu_timer.finish(&mut encoder);
        (encoder, Readback::join(self.cull_readback.take(), readback))
    }

    fn encode_frame(&mut self, camera: &Camera, view: &wgpu::TextureView) -> wgpu::CommandEncoder {
        let t_prepare = Instant::now();
        let full_blur = self.blur_background;
        let blur = if full_blur || (self.blur_regions && self.ui.has_blur()) {
            let size = self.size();
            if self
                .background_blur
                .as_ref()
                .is_none_or(|blur| blur.size() != size)
            {
                let blur = BackgroundBlur::new(
                    &self.device,
                    self.config.format,
                    size,
                    self.blur_pipelines.clone(),
                );
                self.ui_renderer.set_backdrop(&self.device, blur.blurred());
                self.background_blur = Some(blur);
            }
            let look = if full_blur {
                self.blur_look
            } else {
                BlurLook::default()
            };
            if let Some(blur) = self.background_blur.as_mut() {
                blur.set_look(&self.queue, look);
            }
            self.background_blur.as_ref()
        } else {
            None
        };
        let motion = self
            .motion_weight
            .filter(|_| blur.is_none() && !self.panorama_active);
        match motion {
            Some(_) => {
                let size = self.size();
                let source = self.scaled.as_ref().map(|scaled| &scaled.color);
                if self.motion_blur.as_ref().is_none_or(|motion| {
                    motion.size() != size || motion.reads_source() != source.is_some()
                }) {
                    self.motion_blur = Some(MotionBlur::new(
                        &self.device,
                        self.config.format,
                        size,
                        source,
                    ));
                }
            }
            None => self.motion_blur = None,
        }
        let scene_view = match (&self.motion_blur, blur) {
            (Some(motion), _) => motion.scene.as_ref().unwrap_or(view),
            (None, Some(blur)) => &blur.scene,
            (None, None) => view,
        };
        let scaled = self.scaled.as_ref();
        let scene_size = scaled.map_or((self.config.width, self.config.height), ScaledScene::size);
        let (unshaded_view, world_depth) = match scaled {
            Some(scaled) => (&scaled.color, &scaled.depth),
            None => (scene_view, &self.depth_view),
        };
        let shader_scene = self
            .shaders
            .as_ref()
            .filter(|_| !self.panorama_active)
            .map(|shaders| shaders.scene_color().clone());
        let world_view = shader_scene.as_ref().unwrap_or(unshaded_view);
        let run_glsl = self.glsl.is_some() && !self.panorama_active;
        let running = self.glsl.as_ref().filter(|_| run_glsl);
        let rules = running.and_then(GlslPipeline::blob_shadow_rules);
        let blob_shadows = self.entity_shadows && draws_blob_shadows(rules);
        let aspect = self.config.width as f32 / self.config.height as f32;
        let bob = view_roll(self.view_roll)
            * camera_bob(self.view_bobbing, self.view_bob)
            * self.view_warp;
        let far = world_far(self.world.render_distance());
        let cull_view_proj = camera.view_proj_reaching(aspect, bob, far);
        let view_proj = camera.relative_view_proj_reaching(aspect, bob, far);
        let origin = camera.render_origin();
        self.frame_uniforms.set_origin(origin);
        self.world.set_relative_view(Some(RelativeView {
            view_proj,
            origin,
            eye: camera.eye_offset(),
        }));
        // Far terrain has a depth range of its own, which packs could make no sense of.
        let far_chunks = (self.sky_state.dimension == Dimension::Overworld && !run_glsl)
            .then(|| self.lod.active_chunks())
            .flatten();
        let sky_state = SkyState {
            look: camera.forward().to_array(),
            ..self.sky_state
        };
        let environment = Environment::with_weather(
            sky_state,
            match far_chunks {
                Some(_) => Some(self.world.render_distance().unwrap_or(0).max(32)),
                None => self.world.render_distance(),
            },
            self.weather,
        );
        let sun = weathered_sun_brightness(environment.angle, environment.weather);
        Self::apply_sun(
            &mut self.world,
            environment.angle,
            environment.weather,
            self.sky_state.modern_water_fog,
        );
        if let (Some(shaders), Some(frame), Some(_)) =
            (&mut self.shaders, &self.shader_frame, &shader_scene)
        {
            let (view, proj) = camera.relative_view_and_proj(aspect, bob, far);
            shaders.prepare(
                &self.queue,
                &FrameState {
                    view,
                    proj,
                    feet: frame.feet,
                    origin,
                    seconds: self.started.elapsed().as_secs_f64(),
                    world_time: self.sky_state.time,
                    celestial_angle: environment.angle,
                    fog: environment.fog,
                    rain: environment.weather.rain,
                    strength: frame.strength,
                    debug_view: frame.debug_view,
                },
            );
        }
        let mut shadow_view = None;
        if let (Some(glsl), Some(frame), true) = (&mut self.glsl, &self.shader_frame, run_glsl) {
            let (view, proj) = camera.relative_view_and_proj(aspect, bob, far);
            let [sun, moon] = self.sky.body_views().clone();
            let [normals, specular] = self.world.companions(glsl.reads_companions());
            shadow_view = glsl.prepare(
                &self.device,
                &self.queue,
                &GlslFrame {
                    view,
                    proj,
                    hand_view: view_roll(self.view_roll)
                        * self.hand_offset
                        * hand_bob_correction(self.view_bobbing, self.view_bob),
                    hand_proj: hand_projection_fov(aspect, HAND_FOV_DEGREES * self.hand_fov_scale),
                    feet: frame.feet,
                    origin,
                    eye: camera.eye_offset(),
                    seconds: self.started.elapsed().as_secs_f64(),
                    world_time: self.sky_state.time,
                    environment: &environment,
                    medium: self.sky_state.medium,
                    night_vision: self.sky_state.night_vision,
                    blindness: self.sky_state.blindness,
                    render_chunks: self.world.render_distance(),
                    strength: frame.strength,
                    debug_view: frame.debug_view,
                    player: frame.player,
                },
                &self.world.lighting(),
                Sources {
                    atlas: self.world.atlas_view().clone(),
                    normals,
                    specular,
                    sheet: self.entity_renderer.pack_sheet().clone(),
                    tiles: self.tiles.sheet_view().clone(),
                    sun,
                    moon,
                    weather: self.weather_renderer.views().cloned(),
                    particles: self.particles.views().clone(),
                },
            );
        }
        // The fog eye is relative to the render origin, like every world
        // position the shaders compare it with.
        let fog_eye = camera.eye_offset();
        let fog = match far_chunks {
            Some(chunks) => environment.fog_uniform_to(fog_eye, chunks as f32 * 16.0),
            None => environment.fog_uniform(fog_eye),
        }
        .with_hit(self.hit_colour.0, self.hit_colour.1);
        if self
            .last_fog
            .is_none_or(|last| bytemuck::bytes_of(&last) != bytemuck::bytes_of(&fog))
        {
            self.last_fog = Some(fog);
            self.world.set_fog(&fog);
            self.box_renderer.set_fog(&self.queue, &fog);
            self.entity_renderer.set_fog(&self.queue, &fog);
            self.entities_v774_renderer.set_fog(&self.queue, &fog);
            self.tiles.set_fog(&self.queue, &fog);
            self.lod.set_fog(&self.queue, &fog);
        }
        let [lit, gamma, ambient, _] = self.world.light_params();
        self.water_overlay.prepare(&self.queue);
        self.screen_overlay.prepare(
            &self.queue,
            &hand_projection_fov(aspect, HAND_FOV_DEGREES * self.hand_fov_scale),
        );
        self.tiles.prepare(
            &mut self.frame_uniforms,
            &view_proj,
            [lit, gamma, ambient, self.started.elapsed().as_secs_f32()],
            self.world.light_extra(),
        );
        self.sky.prepare(
            &mut self.frame_uniforms,
            &camera.sky_view_proj_with(aspect, SKY_NEAR, SKY_FAR, bob),
            &environment,
            self.sky_state.time,
            self.started.elapsed().as_secs_f32(),
        );
        self.sky.prepare_preview(
            self.sky_preview,
            self.sky_state.time,
            self.started.elapsed().as_secs_f32(),
            (self.config.width, self.config.height),
        );
        self.clouds.prepare(
            &mut self.frame_uniforms,
            &view_proj,
            camera.position,
            &environment,
            self.cloud_ticks,
            self.cloud_settings,
            self.cloud_weather,
        );
        self.weather_renderer.prepare(
            &view_proj,
            (camera.eye_offset(), origin.as_vec3()),
            environment.weather,
            sun,
            self.sky_state.dimension == Dimension::Overworld,
        );
        if blob_shadows {
            self.shadow_renderer.prepare(
                &mut self.frame_uniforms,
                &mut self.frame_arena,
                &view_proj,
                &self.shadows,
            );
        }
        self.world
            .prepare(&mut self.frame_uniforms, &cull_view_proj, camera.position);
        if let Some((view_proj, reach)) = shadow_view {
            self.world.prepare_shadow(&view_proj, reach);
        }
        let lod_draw = match far_chunks {
            Some(chunks) => {
                let half_fov = ((camera.fov_y * 0.5).tan() * aspect).atan();
                self.lod.update(
                    &self.device,
                    &self.queue,
                    camera.position,
                    camera.forward(),
                    half_fov,
                );
                let reach = chunks as f32 * 16.0 * 1.5;
                self.lod.prepare(
                    &self.queue,
                    camera.eye(),
                    &camera.relative_view_proj(bob, lod_projection(camera.fov_y, aspect)),
                    &camera
                        .relative_view_proj(bob, lod_cull_projection(camera.fov_y, aspect, reach)),
                    self.world.light_params(),
                );
                self.lod.has_tiles()
            }
            None => false,
        };
        self.box_renderer.prepare(
            &self.device,
            &mut self.frame_uniforms,
            &mut self.frame_arena,
            &view_proj,
            &self.boxes,
        );
        self.entity_renderer.prepare(
            &self.device,
            &self.queue,
            &mut self.frame_uniforms,
            &mut self.frame_arena,
            &view_proj,
            &self.entities,
        );
        self.entities_v774_renderer.prepare(
            &mut self.frame_uniforms,
            &mut self.frame_arena,
            &view_proj,
            &self.entities_v774,
        );
        self.entities_v774_renderer.prepare_hand(
            &mut self.frame_uniforms,
            &mut self.frame_arena,
            &hand_projection_fov(aspect, HAND_FOV_DEGREES * self.hand_fov_scale),
            &self.hand_v774,
        );
        self.particles.prepare(
            &mut self.frame_uniforms,
            &mut self.frame_arena,
            camera,
            &view_proj,
            [self.world.light_params(), self.world.light_extra()],
            &fog,
            &self.particle_batch,
        );
        if let Some(cracks) = &mut self.cracks {
            cracks.prepare(
                &mut self.frame_uniforms,
                &mut self.frame_arena,
                &view_proj,
                &self.crack_list,
                &self.face_crack_list,
                run_glsl,
            );
        }
        self.outline.prepare(
            &mut self.frame_uniforms,
            &view_proj,
            scene_size,
            &self.outline_target,
        );
        let (gui_width, gui_height) = self.ui.size();
        let gui_projection = Mat4::orthographic_rh(
            0.0,
            gui_width,
            gui_height,
            0.0,
            -GUI_DEPTH_RANGE,
            GUI_DEPTH_RANGE,
        );
        self.entity_renderer.prepare_gui(
            &self.device,
            &self.queue,
            &mut self.frame_uniforms,
            &mut self.frame_arena,
            &gui_projection,
            &self.gui_entities,
        );
        match self.gui_v774_at {
            Some((x, y)) => self.entities_v774_renderer.prepare_gui(
                &mut self.frame_uniforms,
                &mut self.frame_arena,
                &(gui_projection * Mat4::from_translation(Vec3::new(x, y, 0.0))),
                &self.gui_v774,
            ),
            None => self.entities_v774_renderer.prepare_gui(
                &mut self.frame_uniforms,
                &mut self.frame_arena,
                &gui_projection,
                &crate::v774::EntityMeshV774::default(),
            ),
        }
        self.entity_renderer.prepare_hand(
            &self.device,
            &self.queue,
            &mut self.frame_uniforms,
            &mut self.frame_arena,
            &(hand_projection_fov(aspect, HAND_FOV_DEGREES * self.hand_fov_scale)
                * view_roll(self.view_roll)
                * self.hand_offset
                * hand_bob_correction(self.view_bobbing, self.view_bob)),
            &self.hand_entities,
        );
        let gui_layer = self.entity_renderer.has_gui()
            || self.entities_v774_renderer.has_gui()
            || self.sky.has_preview();
        let preview_target = (self.config.width, self.config.height);
        let merge_overlay = blur.is_none()
            && motion.is_none()
            && scaled.is_none()
            && shader_scene.is_none()
            && !run_glsl
            // The panorama is a post pass: without one it was never drawn.
            && !self.panorama_active;
        self.ui_renderer.prepare(
            &self.device,
            &self.queue,
            &mut self.frame_uniforms,
            &mut self.frame_arena,
            &mut self.ui,
        );
        self.frame_uniforms.flush(&self.queue);
        self.frame_arena.flush(&self.device, &self.queue);

        self.last_timings.prepare = t_prepare.elapsed();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let timer = &self.gpu_timer;
        timer.start(&mut encoder);
        let clear = wgpu::Color {
            r: f64::from(environment.fog[0]),
            g: f64::from(environment.fog[1]),
            b: f64::from(environment.fog[2]),
            a: 1.0,
        };
        let world_depth_end = if shader_scene.is_some() {
            wgpu::StoreOp::Store
        } else {
            wgpu::StoreOp::Discard
        };
        let gpu_culled = self.world.culls_on_gpu();
        let split = self.world.culls_this_frame() && self.world.cull_splits();
        if self.world.culls_this_frame() {
            self.cull_readback = self.world.cull_early(&mut encoder);
            timer.mark_encoder(&mut encoder, Section::Cull);
        }
        let mut glsl = self.glsl.as_mut().filter(|_| run_glsl);
        if let Some(glsl) = &mut glsl {
            let late = glsl.draw_world(
                &mut encoder,
                &mut Parts {
                    world: &mut self.world,
                    sky: &self.sky,
                    boxes: &self.box_renderer,
                    shadows: blob_shadows.then_some(&self.shadow_renderer),
                    entities: &self.entity_renderer,
                    entities_v774: &self.entities_v774_renderer,
                    tiles: &self.tiles,
                    cracks: self.cracks.as_ref(),
                    outline: &self.outline,
                    weather: &self.weather_renderer,
                    clouds: &self.clouds,
                    particles: &self.particles,
                    water_overlay: &self.water_overlay,
                    screen_overlay: &self.screen_overlay,
                    timer,
                },
                world_depth,
                environment.fog,
            );
            if split {
                self.cull_readback = late;
            }
        } else {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("world"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: world_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: world_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(if lod_draw { 0.0 } else { 1.0 }),
                        store: if split {
                            wgpu::StoreOp::Store
                        } else {
                            world_depth_end
                        },
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: timer.pass_writes(if split {
                    Section::TerrainCutout
                } else {
                    Section::World
                }),
                ..Default::default()
            });
            if lod_draw {
                self.sky.draw(&mut pass);
                timer.mark(&mut pass, Section::Sky);
                self.lod.draw(&mut pass);
                self.entity_renderer.reset_depth(&mut pass);
                timer.mark(&mut pass, Section::FarTerrain);
            }
            self.world.draw_opaque(&mut pass);
            timer.mark(&mut pass, Section::TerrainOpaque);
            self.world.draw_cutout(&mut pass);
            timer.mark(&mut pass, Section::TerrainCutout);
            if split {
                drop(pass);
                self.cull_readback = self.world.cull_late(&mut encoder);
                timer.mark_encoder(&mut encoder, Section::Cull);
                pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("world late"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: world_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: world_depth,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: world_depth_end,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: timer.pass_writes(Section::World),
                    ..Default::default()
                });
                self.world.draw_late(&mut pass);
                timer.mark(&mut pass, Section::TerrainCutout);
            } else if gpu_culled {
                self.world.draw_late(&mut pass);
                timer.mark(&mut pass, Section::TerrainCutout);
            }
            if !lod_draw {
                self.sky.draw_behind(&mut pass);
                timer.mark(&mut pass, Section::Sky);
            }
            self.box_renderer.draw(&mut pass);
            if blob_shadows {
                self.shadow_renderer.draw(&mut pass);
            }
            // 1.21.11 bodies first: its name tags live in the shared entity
            // pass and their see-through layer has to land on top of them.
            self.entities_v774_renderer.draw(&mut pass);
            self.entity_renderer.draw(&mut pass);
            timer.mark(&mut pass, Section::Entities);
            self.tiles.draw_opaque(&mut pass);
            if let Some(cracks) = &self.cracks {
                cracks.draw(&mut pass);
            }
            self.outline.draw(&mut pass);
            timer.mark(&mut pass, Section::BlockEntities);
            self.entities_v774_renderer.draw_water_masks(&mut pass);
            self.world.draw_translucent(&mut pass);
            timer.mark(&mut pass, Section::Translucent);
            self.weather_renderer.draw(&mut pass);
            timer.mark(&mut pass, Section::Weather);
            self.clouds.draw(&mut pass);
            timer.mark(&mut pass, Section::Clouds);
            self.particles.draw(&mut pass);
            self.tiles.draw_beams(&mut pass);
            timer.mark(&mut pass, Section::Particles);
            if shader_scene.is_some() {
                // Last, so that it is only in `depthtex0` and changes nothing in the picture.
                self.world.draw_translucent_depth(&mut pass);
                timer.mark(&mut pass, Section::Translucent);
            }
            if merge_overlay {
                if self.entity_renderer.has_hand() || self.entities_v774_renderer.has_hand() {
                    self.entity_renderer.reset_depth(&mut pass);
                    self.entity_renderer.draw_hand(&mut pass);
                    self.entities_v774_renderer.draw_hand(&mut pass);
                }
                self.water_overlay.draw(&mut pass);
                self.screen_overlay.draw(&mut pass);
                timer.mark(&mut pass, Section::Hand);
                if gui_layer {
                    self.ui_renderer.draw_before_models_in_depth_pass(&mut pass);
                    self.sky.draw_preview(&mut pass, preview_target);
                    self.entity_renderer.reset_depth(&mut pass);
                    self.entity_renderer.draw_gui(&mut pass);
                    self.entities_v774_renderer.draw_gui(&mut pass);
                    self.ui_renderer.draw_after_models_in_depth_pass(&mut pass);
                } else {
                    self.ui_renderer.draw_in_depth_pass(&mut pass);
                }
                timer.mark(&mut pass, Section::Hud);
            }
        }
        if merge_overlay {
            return encoder;
        }
        let mut shaders = self.shaders.as_mut().filter(|_| shader_scene.is_some());
        if let Some(shaders) = &mut shaders {
            shaders.keep_depth(&mut encoder, world_depth);
        }
        if glsl.is_none()
            && (self.entity_renderer.has_hand()
                || self.entities_v774_renderer.has_hand()
                || self.water_overlay.is_active()
                || self.screen_overlay.is_active())
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hand"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: world_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: world_depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: timer.pass_writes(Section::Hand),
                ..Default::default()
            });
            if self.entity_renderer.has_hand() {
                self.entity_renderer.draw_hand(&mut pass);
            }
            self.entities_v774_renderer.draw_hand(&mut pass);
            self.water_overlay.draw(&mut pass);
            self.screen_overlay.draw(&mut pass);
            timer.mark(&mut pass, Section::Hand);
        }
        let shaded = shaders.is_some() || glsl.is_some();
        if let Some(shaders) = shaders {
            shaders.draw(&mut encoder, unshaded_view);
        }
        if let Some(glsl) = glsl {
            glsl.draw(&mut encoder, unshaded_view);
        }
        let motion_reads_scaled = motion.is_some()
            && self
                .motion_blur
                .as_ref()
                .is_some_and(MotionBlur::reads_source);
        if let Some(scaled) = scaled
            && !motion_reads_scaled
        {
            scaled.draw(&mut encoder, scene_view);
        }
        // The HUD under a menu is part of what the full screen blur blurs.
        let hud_under_blur =
            full_blur && blur.is_some() && !gui_layer && self.ui_renderer.has_blur_split();
        if hud_under_blur {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud under blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.ui_renderer.draw_under_blur(&mut pass);
        }
        let post = shaded
            || motion.is_some()
            || self.panorama_active
            || blur.is_some()
            || scaled.is_some();
        if let (Some(motion), Some(weight)) = (&mut self.motion_blur, motion) {
            motion.draw(&mut encoder, &self.queue, view, weight);
        }
        if self.panorama_active {
            self.panorama.draw(
                &mut encoder,
                view,
                self.size(),
                &if self.panorama_plain {
                    panorama::plain_view_proj(self.panorama_time, aspect)
                } else {
                    panorama::view_proj(self.panorama_time, aspect)
                },
                self.panorama_plain,
                &self.queue,
            );
        }
        if let Some(blur) = blur {
            blur.draw(
                &mut encoder,
                view,
                full_blur,
                self.blur_regions && self.ui.has_blur(),
            );
        }
        let timer = &self.gpu_timer;
        if post {
            timer.mark_encoder(&mut encoder, Section::Post);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: timer.pass_writes(Section::Hud),
                ..Default::default()
            });
            if gui_layer {
                self.ui_renderer.draw_before_models(&mut pass);
            } else if hud_under_blur {
                self.ui_renderer.draw_over_blur(&mut pass);
            } else {
                self.ui_renderer.draw(&mut pass);
            }
            timer.mark(&mut pass, Section::Hud);
        }
        if gui_layer {
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("gui models"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: timer.pass_writes(Section::Hud),
                    ..Default::default()
                });
                self.sky.draw_preview(&mut pass, preview_target);
                self.entity_renderer.draw_gui(&mut pass);
                self.entities_v774_renderer.draw_gui(&mut pass);
                timer.mark(&mut pass, Section::Hud);
            }
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ui over models"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: timer.pass_writes(Section::Hud),
                ..Default::default()
            });
            self.ui_renderer.draw_after_models(&mut pass);
            timer.mark(&mut pass, Section::Hud);
        }
        encoder
    }

    pub fn render(&mut self, camera: &Camera) -> bool {
        profiling::scope!("render");
        threads::sample(FrameThread::Main);
        if self.suspended {
            return false;
        }
        self.animate_hd_capes(Instant::now());
        let Some(surface) = &self.surface else {
            self.render_offscreen(camera);
            return true;
        };
        let mut now = Instant::now();
        if let Some(pacing) = &mut self.pacing {
            pacing.pacer.reached(now);
            if let Some(due) = pacing.pacer.spin_until(now) {
                while Instant::now() < due {
                    std::hint::spin_loop();
                }
                now = Instant::now();
            }
        }
        let skip_present = self
            .pacing
            .as_ref()
            .is_some_and(|pacing| !pacing.pacer.due(now));
        let t0 = Instant::now();
        let (frame, suboptimal) = if skip_present {
            (None, false)
        } else {
            let slept = match &self.worker {
                Some(worker) => worker.presenting.wait_idle(),
                None => self.gate.wait_idle(),
            };
            if slept {
                threads::slept(FrameThread::Main);
            }
            match surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) => (Some(frame), false),
                wgpu::CurrentSurfaceTexture::Suboptimal(frame) => (Some(frame), true),
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                    self.reconfigure();
                    return false;
                }
                _ => return false,
            }
        };
        let view = match (&frame, &self.pacing) {
            (Some(frame), _) => frame.texture.create_view(&Default::default()),
            (None, Some(pacing)) => pacing.unpresented.clone(),
            (None, None) => return false,
        };
        let t1 = Instant::now();
        self.last_timings.acquire = t1 - t0;
        let (encoder, readback) = self.draw_frame(camera, &view);
        let t2 = Instant::now();
        self.last_timings.encode = (t2 - t1).saturating_sub(self.last_timings.prepare);
        let capture = frame.is_some() && self.capture_requested;
        let inputs = take_inputs(&mut self.input_stamps, frame.is_some());
        if let (Some(worker), false) = (&self.worker, capture) {
            if frame.is_some() {
                self.presented += 1;
                if let Some(pacing) = &mut self.pacing {
                    pacing.pacer.presented(now);
                }
            }
            if self.gate.wait_below(queued_frames(self.low_latency)) {
                threads::slept(FrameThread::Main);
            }
            let spare = worker.spares.try_recv().unwrap_or_default();
            let job = Job {
                encoder,
                writes: self.queue.take_deferred(spare),
                frame,
                limit_in_flight: self.pacing.is_some(),
                track: self.track_presents,
                inputs,
                readback,
            };
            if !worker.send(&self.gate, job) {
                log::error!("the render thread stopped");
                self.worker = None;
                self.queue.set_deferred(false);
            }
            let stats = self.worker.as_ref().map(|w| w.stats.snapshot());
            let (finish, submit, present) = stats.unwrap_or_default();
            self.last_timings.finish = finish;
            self.last_timings.submit = submit;
            self.last_timings.present = present;
            self.last_timings.wait = self.gate.take_blocked()
                + self
                    .worker
                    .as_ref()
                    .map_or(Duration::ZERO, |w| w.presenting.take_blocked());
            if suboptimal {
                self.reconfigure();
            }
            return true;
        }
        let commands = encoder.finish();
        self.last_timings.finish = t2.elapsed();
        self.gate.wait_idle();
        self.queue.flush_deferred();
        let submission = self.queue.submit(Some(commands));
        if let Some(readback) = readback {
            readback.map();
        }
        let t3 = Instant::now();
        self.last_timings.submit = t3 - t2;
        self.last_timings.present = Duration::ZERO;
        self.last_timings.wait = Duration::ZERO;
        if let Some(frame) = frame {
            if std::mem::take(&mut self.capture_requested) {
                self.screenshot = self.read_frame(&frame.texture);
            }
            self.queue.present(frame);
            let returned = Instant::now();
            if self.track_presents {
                self.presents.push(Presented {
                    submitted: t3,
                    returned,
                    inputs,
                });
            }
            self.presented += 1;
            self.last_timings.present = returned - t3;
            if let Some(pacing) = &mut self.pacing {
                pacing.pacer.presented(now);
            }
        }
        if let Some(pacing) = &mut self.pacing
            && let Some(oldest) = pacing.in_flight.push(submission)
        {
            let t4 = Instant::now();
            let _ = self.device.poll(wgpu::PollType::Wait {
                submission_index: Some(oldest),
                timeout: None,
            });
            self.last_timings.wait = t4.elapsed();
        }
        if suboptimal {
            self.reconfigure();
        }
        true
    }

    fn render_offscreen(&mut self, camera: &Camera) {
        let offscreen = self.offscreen.get_or_insert_with(|| Offscreen {
            view: create_unpresented_view(&self.device, &self.config),
            in_flight: InFlight::new(frames_in_flight(self.low_latency)),
        });
        let view = offscreen.view.clone();
        let t1 = Instant::now();
        self.last_timings.acquire = Duration::ZERO;
        let (encoder, readback) = self.draw_frame(camera, &view);
        let t2 = Instant::now();
        self.last_timings.encode = (t2 - t1).saturating_sub(self.last_timings.prepare);
        let commands = encoder.finish();
        self.last_timings.finish = t2.elapsed();
        self.gate.wait_idle();
        self.queue.flush_deferred();
        let submission = self.queue.submit(Some(commands));
        if let Some(readback) = readback {
            readback.map();
        }
        let t3 = Instant::now();
        self.last_timings.submit = t3 - t2;
        self.last_timings.present = Duration::ZERO;
        self.last_timings.wait = Duration::ZERO;
        if let Some(oldest) = self
            .offscreen
            .as_mut()
            .and_then(|offscreen| offscreen.in_flight.push(submission))
        {
            let _ = self.device.poll(wgpu::PollType::Wait {
                submission_index: Some(oldest),
                timeout: None,
            });
            self.last_timings.wait = t3.elapsed();
        }
    }

    pub fn capture(&mut self, camera: &Camera) -> Result<Image, RenderError> {
        self.gate.wait_idle();
        self.queue.flush_deferred();
        let (width, height) = (self.config.width, self.config.height);
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let (mut encoder, readback) = self.draw_frame(camera, &view);
        let row = width * 4;
        let padded =
            row.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture readback"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            extent,
        );
        self.queue.submit(Some(encoder.finish()));
        if let Some(readback) = readback {
            readback.map();
        }
        let slice = buffer.slice(..);

        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|_| RenderError::Readback)?;
        receiver
            .recv()
            .map_err(|_| RenderError::Readback)?
            .map_err(|_| RenderError::Readback)?;
        let mapped = slice
            .get_mapped_range()
            .map_err(|_| RenderError::Readback)?;
        let swap = matches!(
            self.config.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let mut rgba = Vec::with_capacity((row * height) as usize);
        for line in mapped.chunks(padded as usize).take(height as usize) {
            for &[c0, g, c2, _] in line[..row as usize].as_chunks::<4>().0 {
                let (r, b) = if swap { (c2, c0) } else { (c0, c2) };
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        drop(mapped);
        buffer.unmap();
        Ok(Image {
            width,
            height,
            rgba,
        })
    }
}

fn create_unpresented_view(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("unpresented frames"),
            size: wgpu::Extent3d {
                width: config.width,
                height: config.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

fn capture_pixel_bytes(format: wgpu::TextureFormat) -> Option<usize> {
    match format {
        wgpu::TextureFormat::Rgba8Unorm
        | wgpu::TextureFormat::Rgba8UnormSrgb
        | wgpu::TextureFormat::Bgra8Unorm
        | wgpu::TextureFormat::Bgra8UnormSrgb => Some(4),
        wgpu::TextureFormat::Rgba16Float => Some(8),
        _ => None,
    }
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits >> 15 == 1 { -1.0 } else { 1.0 };
    let exponent = i32::from((bits >> 10) & 0x1f);
    let fraction = f32::from(bits & 0x3ff);
    let magnitude = match exponent {
        0 => fraction * 2f32.powi(-24),
        31 if fraction == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        _ => (1.0 + fraction / 1024.0) * 2f32.powi(exponent - 15),
    };
    sign * magnitude
}

fn capture_pixel(format: wgpu::TextureFormat, bytes: &[u8]) -> [u8; 4] {
    match format {
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => {
            [bytes[2], bytes[1], bytes[0], 255]
        }
        wgpu::TextureFormat::Rgba16Float => {
            let channel = |i: usize| {
                let value = half_to_f32(u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]));
                (value.clamp(0.0, 1.0) * 255.0).round() as u8
            };
            [channel(0), channel(1), channel(2), 255]
        }
        _ => [bytes[0], bytes[1], bytes[2], 255],
    }
}

/// Pipelines of a pack that are being made on another thread.
struct ShaderBuild {
    programs: Arc<ProgramSet>,
    /// The scene size they are made for.
    size: (u32, u32),
    /// What making them writes, handed over to the real queue when they are installed.
    queue: GatedQueue,
    started: Instant,
    made: mpsc::Receiver<(thread::ThreadId, Result<BuiltShaders, String>)>,
}

enum BuiltShaders {
    Glsl(Box<GlslPipeline>),
    Wgsl(Box<ShaderPipeline>),
}

/// The bind group layouts of the stock renderers, for another thread.
struct OwnedLayouts {
    world: wgpu::BindGroupLayout,
    entities: wgpu::BindGroupLayout,
    sky: wgpu::BindGroupLayout,
    clouds: wgpu::BindGroupLayout,
    tiles: wgpu::BindGroupLayout,
    weather: wgpu::BindGroupLayout,
    particles: wgpu::BindGroupLayout,
    cracks: Option<wgpu::BindGroupLayout>,
}

fn build_shaders(
    device: &wgpu::Device,
    queue: &GatedQueue,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    programs: &Arc<ProgramSet>,
    layouts: &OwnedLayouts,
) -> Result<BuiltShaders, String> {
    let Some(pack) = &programs.glsl else {
        return ShaderPipeline::new(device, format, size, programs.clone())
            .map(|shaders| BuiltShaders::Wgsl(Box::new(shaders)));
    };
    let stock = StockLayouts {
        world: &layouts.world,
        entities: &layouts.entities,
        sky: &layouts.sky,
        clouds: &layouts.clouds,
        tiles: &layouts.tiles,
        weather: &layouts.weather,
        particles: &layouts.particles,
        cracks: layouts.cracks.as_ref(),
    };
    GlslPipeline::new((device, queue), format, size, (programs, pack), &stock)
        .map(|glsl| BuiltShaders::Glsl(Box::new(glsl)))
}

fn create_depth_view(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    copy: bool,
) -> wgpu::TextureView {
    let mut usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    usage.set(wgpu::TextureUsages::COPY_SRC, copy);
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    #[test]
    fn hd_cape_faces_are_cut_from_the_grid_in_reading_order() {
        let (w, h) = HD_CAPE_FRONT;
        let mut rgba = vec![0u8; (2 * w * 2 * h * 4) as usize];
        for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i as u32 % (2 * w), i as u32 / (2 * w));
            pixel[0] = (x / w + 2 * (y / h)) as u8;
        }
        let faces = split_faces(&Image {
            width: 2 * w,
            height: 2 * h,
            rgba,
        });
        assert_eq!(faces.len(), 4);
        for (index, face) in faces.iter().enumerate() {
            assert_eq!(face.len(), (w * h * 4) as usize);
            assert!(face.as_chunks::<4>().0.iter().all(|p| p[0] == index as u8));
        }
        assert!(
            split_faces(&Image {
                width: w,
                height: h,
                rgba: Vec::new()
            })
            .is_empty()
        );
    }

    use super::*;
    use crate::shader_pack::Pass;
    use crate::shader_pipeline::fixtures;
    use wgpu::Backend;
    use wgpu::PresentMode::{Fifo, FifoRelaxed, Immediate, Mailbox};

    #[test]
    fn release_builds_skip_indirect_validation_on_every_backend() {
        let indirect = wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL;
        assert_eq!(instance_flags().contains(indirect), cfg!(debug_assertions));
    }

    #[test]
    fn no_vsync_prefers_mailbox_then_immediate_then_fifo() {
        assert_eq!(
            choose_present_mode(
                &[Immediate, Mailbox, Fifo, FifoRelaxed],
                false,
                Backend::Vulkan
            ),
            Mailbox
        );
        assert_eq!(
            choose_present_mode(&[Mailbox, Fifo, Immediate], false, Backend::Vulkan),
            Mailbox
        );
        assert_eq!(
            choose_present_mode(&[Immediate, Fifo, FifoRelaxed], false, Backend::Vulkan),
            Immediate
        );
        assert_eq!(
            choose_present_mode(&[Mailbox, Fifo], false, Backend::Vulkan),
            Mailbox
        );
        assert_eq!(choose_present_mode(&[Fifo], false, Backend::Vulkan), Fifo);
    }

    #[test]
    fn dx12_no_vsync_prefers_immediate_because_mailbox_waits_for_the_display() {
        let all = [Immediate, Mailbox, Fifo, FifoRelaxed];
        assert_eq!(choose_present_mode(&all, false, Backend::Dx12), Immediate);
        assert_eq!(
            choose_present_mode(&[Mailbox, Fifo], false, Backend::Dx12),
            Mailbox
        );
        assert_eq!(choose_present_mode(&[Fifo], false, Backend::Dx12), Fifo);
        assert_eq!(choose_present_mode(&[], false, Backend::Dx12), Fifo);
    }

    #[test]
    fn vsync_choice_is_the_same_on_every_backend() {
        let all = [Immediate, Mailbox, Fifo, FifoRelaxed];
        for backend in [Backend::Dx12, Backend::Vulkan, Backend::Gl] {
            assert_eq!(choose_present_mode(&all, true, backend), FifoRelaxed);
            assert_eq!(choose_present_mode(&[Mailbox, Fifo], true, backend), Fifo);
        }
    }

    #[test]
    fn vulkan_and_gl_no_vsync_keep_mailbox_first() {
        let all = [Immediate, Mailbox, Fifo, FifoRelaxed];
        for backend in [Backend::Vulkan, Backend::Gl] {
            assert_eq!(choose_present_mode(&all, false, backend), Mailbox);
            assert_eq!(
                choose_present_mode(&[Immediate, Fifo], false, backend),
                Immediate
            );
        }
    }

    #[test]
    fn low_latency_shortens_the_swapchain_only_with_vsync() {
        assert_eq!(frame_latency(Fifo, true), LOW_LATENCY_FRAME_LATENCY);
        assert_eq!(frame_latency(FifoRelaxed, true), LOW_LATENCY_FRAME_LATENCY);
        assert_eq!(frame_latency(Mailbox, true), FRAME_LATENCY);
        assert_eq!(frame_latency(Immediate, true), FRAME_LATENCY);
        for mode in [Fifo, FifoRelaxed, Mailbox, Immediate] {
            assert_eq!(frame_latency(mode, false), FRAME_LATENCY);
        }
    }

    #[test]
    fn surface_format_prefers_eight_bit_over_wide_formats() {
        use wgpu::TextureFormat::{
            Bgra8Unorm, Bgra8UnormSrgb, Rgb10a2Unorm, Rgba8Unorm, Rgba16Float,
        };
        assert_eq!(
            choose_surface_format(&[Rgba16Float, Rgb10a2Unorm, Rgba8Unorm, Bgra8Unorm]),
            Some(Bgra8Unorm)
        );
        assert_eq!(
            choose_surface_format(&[Bgra8UnormSrgb, Rgba16Float, Rgba8Unorm]),
            Some(Rgba8Unorm)
        );
        assert_eq!(
            choose_surface_format(&[Bgra8UnormSrgb, Rgba16Float]),
            Some(Rgba16Float)
        );
        assert_eq!(choose_surface_format(&[Bgra8UnormSrgb]), None);
    }

    #[test]
    fn vsync_prefers_fifo_relaxed_then_fifo() {
        assert_eq!(
            choose_present_mode(
                &[Immediate, Mailbox, Fifo, FifoRelaxed],
                true,
                Backend::Vulkan
            ),
            FifoRelaxed
        );
        assert_eq!(
            choose_present_mode(&[Mailbox, Fifo], true, Backend::Vulkan),
            Fifo
        );
    }

    #[test]
    fn windows_tries_dx12_first_and_the_environment_wins() {
        use wgpu::Backends;
        assert_eq!(
            preferred_backends(None, true),
            [Backends::DX12, Backends::all()]
        );
        assert_eq!(preferred_backends(None, false), [Backends::all()]);
        assert_eq!(
            preferred_backends(Some(Backends::VULKAN), true),
            [Backends::VULKAN]
        );
    }

    #[test]
    fn directx_12_is_not_tried_again_after_finding_no_adapter() {
        use wgpu::Backends;

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: Backends::empty(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let missing = pollster::block_on(instance.request_adapter(&Default::default()))
            .map(drop)
            .map_err(RenderError::Adapter)
            .expect_err("an instance without backends has no adapter");
        assert!(!EarlyGpu::worth_retrying(Backends::DX12, Some(&missing)));
        assert!(EarlyGpu::worth_retrying(Backends::all(), Some(&missing)));
        let surface = RenderError::UnsupportedSurface;
        assert!(EarlyGpu::worth_retrying(Backends::DX12, Some(&surface)));
        assert!(EarlyGpu::worth_retrying(Backends::DX12, None));
    }

    #[test]
    fn a_saved_backend_is_tried_first_and_the_defaults_stay_as_fallback() {
        use wgpu::Backends;
        let windows = || preferred_backends(None, true);
        assert_eq!(
            with_preferred(Backends::VULKAN, windows()),
            [Backends::VULKAN, Backends::DX12, Backends::all()]
        );
        assert_eq!(
            with_preferred(Backends::DX12, windows()),
            [Backends::DX12, Backends::all()]
        );
        assert_eq!(
            with_preferred(Backends::GL, preferred_backends(None, false)),
            [Backends::GL, Backends::all()]
        );
    }

    #[test]
    fn an_empty_list_falls_back_to_fifo() {
        assert_eq!(choose_present_mode(&[], false, Backend::Vulkan), Fifo);
        assert_eq!(choose_present_mode(&[], true, Backend::Vulkan), Fifo);
    }

    #[test]
    fn input_stamps_wait_for_a_frame_that_is_presented() {
        let first = Instant::now();
        let second = first + Duration::from_millis(1);
        let mut stamps = vec![first];
        assert!(take_inputs(&mut stamps, false).is_empty());
        stamps.push(second);
        assert_eq!(take_inputs(&mut stamps, true), [first, second]);
        assert!(stamps.is_empty());
    }

    fn test_renderer(backends: wgpu::Backends) -> Option<Renderer> {
        let mut flags = wgpu::InstanceFlags::from_build_config();
        if backends == wgpu::Backends::NOOP {
            // Its storage buffer alignment of 1 makes wgpu-core panic when it validates indirect draws.
            flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            flags,
            backend_options: wgpu::BackendOptions {
                noop: wgpu::NoopBackendOptions {
                    enable: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let atlas = crate::checker_atlas();
        let mut renderer =
            pollster::block_on(Renderer::offscreen(&instance, (64, 48), &atlas)).ok()?;
        renderer.build_inline = true;
        Some(renderer)
    }

    fn shader_frame(programs: Arc<ProgramSet>) -> Option<ShaderFrame> {
        Some(ShaderFrame {
            programs,
            strength: 1.0,
            debug_view: false,
            feet: glam::DVec3::new(0.0, 64.0, 0.0),
            player: Default::default(),
        })
    }

    #[test]
    fn stock_and_final_only_skip_geometry_attributes() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no renderer")?;
        for frame in [None, shader_frame(final_only()?), None] {
            let active = frame.is_some();
            renderer.set_shaders(frame);
            assert!(!renderer.needs_tile_normals());
            assert!(!renderer.needs_entity_attributes());
            assert!(!renderer.world().needs_block_ids());
            assert_eq!(renderer.post_parts() & POST_SHADERS != 0, active);
            assert_eq!(
                renderer
                    .depth_view
                    .texture()
                    .usage()
                    .contains(wgpu::TextureUsages::COPY_SRC),
                active
            );
        }
        Ok(())
    }

    #[test]
    fn pack_pipelines_are_made_on_another_thread() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no renderer")?;
        renderer.build_inline = false;
        let camera = furnish(&mut renderer);
        let first = plain_glsl("first", "", "gl_FragColor = color;", &[])?;
        let second = plain_glsl("second", "", "gl_FragColor = color;", &[])?;
        renderer.set_shaders(shader_frame(first));
        // Nothing of the pack yet: the stock picture until its pipelines are there.
        assert!(renderer.glsl.is_none() && renderer.shader_build.is_some());
        assert!(!renderer.needs_entity_attributes() && !renderer.world().needs_block_ids());
        assert!(renderer.capture(&camera).is_ok());
        // A newer pack replaces the one being made, which is never installed.
        renderer.set_shaders(shader_frame(second.clone()));
        assert!(renderer.wait_for_shaders().is_some());
        let glsl = renderer.glsl.as_ref().ok_or("not installed")?;
        assert!(glsl.runs(&second));
        assert_ne!(renderer.built_on, Some(thread::current().id()));
        assert!(renderer.capture(&camera).is_ok());
        // A late result for a pack that was turned off meanwhile is dropped.
        renderer.set_shaders(shader_frame(final_only()?));
        renderer.set_shaders(None);
        assert!(renderer.shader_build.is_none() && renderer.glsl.is_none());
        assert_eq!(renderer.wait_for_shaders(), None);
        Ok(())
    }

    #[test]
    fn a_failed_pack_is_tried_again_at_another_size() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no renderer")?;
        let pack = final_only()?;
        renderer.set_shaders(shader_frame(pack.clone()));
        assert!(renderer.glsl.is_some());
        // As if making it had failed at this size: it stays off until something changes.
        let size = renderer.scene_size();
        renderer.drop_shaders();
        renderer.shader_failure = Some((pack.clone(), size, "out of memory".to_owned()));
        renderer.set_shaders(shader_frame(pack.clone()));
        assert!(renderer.glsl.is_none() && renderer.shader_error().is_some());
        renderer.resize(80, 40);
        assert!(renderer.glsl.is_some() && renderer.shader_error().is_none());
        // A result made for the size before a resize is fitted to the new one.
        renderer.build_inline = false;
        renderer.set_shaders(None);
        renderer.set_shaders(shader_frame(pack));
        renderer.resize(96, 64);
        renderer.wait_for_shaders();
        assert!(renderer.glsl.is_some() && renderer.shader_error().is_none());
        assert!(renderer.capture(&Camera::new(Vec3::ZERO, 0.0, 0.0)).is_ok());
        Ok(())
    }

    #[test]
    fn v774_disables_running_and_late_packs() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no renderer")?;
        let pack = final_only()?;
        renderer.set_shaders(shader_frame(pack.clone()));
        assert!(renderer.glsl.is_some());
        renderer.set_v774(true);
        renderer.set_shaders(shader_frame(pack.clone()));
        renderer.set_shaders(shader_frame(fixtures::set(&[(
            Pass::Final,
            fixtures::PLAIN,
        )])));
        assert!(
            renderer.glsl.is_none()
                && renderer.shaders.is_none()
                && renderer.shader_frame.is_none()
        );
        assert!(renderer.capture(&Camera::new(Vec3::ZERO, 0., 0.)).is_ok());
        // Nor does a pack whose pipelines were still being made.
        renderer.set_v774(false);
        renderer.build_inline = false;
        renderer.set_shaders(shader_frame(pack.clone()));
        renderer.set_v774(true);
        assert!(renderer.shader_build.is_none());
        assert_eq!(renderer.wait_for_shaders(), None);
        assert!(renderer.glsl.is_none());
        renderer.set_v774(false);
        renderer.set_shaders(shader_frame(pack));
        renderer.wait_for_shaders();
        assert!(renderer.glsl.is_some());
        Ok(())
    }

    #[test]
    fn a_shader_pack_draws_with_every_other_post_pass() {
        let Some(mut renderer) = test_renderer(wgpu::Backends::NOOP) else {
            panic!("no noop renderer");
        };
        let camera = Camera::new(Vec3::new(0.0, 65.6, 0.0), 0.3, 0.1);
        let pack = fixtures::set(&[
            (Pass::Composite(0), fixtures::PLAIN),
            (Pass::Composite(1), fixtures::PLAIN),
            (Pass::Composite(2), fixtures::PLAIN),
            (Pass::Final, fixtures::PLAIN),
        ]);
        renderer.set_shaders(shader_frame(pack));
        assert_eq!(renderer.shader_error(), None);
        for (scale, motion, blur) in [
            (100, false, false),
            (100, true, false),
            (100, false, true),
            (50, false, false),
            (50, true, false),
            (50, false, true),
        ] {
            renderer.set_render_scale(scale);
            renderer.set_motion_blur(motion.then_some(0.5));
            renderer.set_background_blur(blur);
            assert!(renderer.capture(&camera).is_ok());
            assert!(renderer.shaders.is_some());
        }
        renderer.resize(80, 40);
        assert!(renderer.capture(&camera).is_ok());
        renderer.set_shaders(None);
        assert!(renderer.shaders.is_none());
        assert!(renderer.capture(&camera).is_ok());
    }

    #[test]
    fn a_broken_shader_pack_falls_back_to_the_stock_picture() {
        let Some(mut renderer) = test_renderer(wgpu::Backends::NOOP) else {
            panic!("no noop renderer");
        };
        let camera = Camera::new(Vec3::new(0.0, 65.6, 0.0), 0.3, 0.1);
        let broken = fixtures::set(&[(Pass::Final, "fn fs_main(")]);
        renderer.set_shaders(shader_frame(broken));
        assert!(renderer.shaders.is_none());
        assert!(
            renderer
                .shader_error()
                .is_some_and(|e| e.starts_with("final: "))
        );
        renderer.resize(80, 40);
        assert!(renderer.shader_error().is_some());
        assert!(renderer.capture(&camera).is_ok());
        let fixed = fixtures::set(&[(Pass::Final, fixtures::PLAIN)]);
        renderer.set_shaders(shader_frame(fixed));
        assert_eq!(renderer.shader_error(), None);
        assert!(renderer.shaders.is_some());
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn a_shader_pack_shows_real_pixels() {
        let Some(mut renderer) = test_renderer(wgpu::Backends::VULKAN) else {
            panic!("no Vulkan adapter");
        };
        let camera = Camera::new(Vec3::new(0.0, 65.6, 0.0), 0.3, 0.1);
        let mut shot = |frame| {
            renderer.set_shaders(frame);
            match renderer.capture(&camera) {
                Ok(image) => image.rgba,
                Err(error) => panic!("{error}"),
            }
        };
        let stock = shot(None);
        let plain = fixtures::set(&[
            (Pass::Composite(0), fixtures::PLAIN),
            (Pass::Final, fixtures::PLAIN),
        ]);
        let shown = shot(shader_frame(plain));
        let off = stock.iter().zip(&shown).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(off.is_some_and(|off| off <= 1), "{off:?}");
        let corners = fixtures::set(&[(
            Pass::Final,
            "@fragment fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
                let near = textureSample(depthtex1, nearest_sampler, uv);
                return vec4<f32>(uv, near, 1.0);
            }",
        )]);
        let shown = shot(shader_frame(corners));
        let (first, last) = (&shown[..3], &shown[shown.len() - 4..shown.len() - 1]);
        assert!(first[0] < 8 && first[1] < 8 && first[2] == 255, "{first:?}");
        assert!(last[0] > 247 && last[1] > 247, "{last:?}");
        assert_eq!(shot(None), stock);
    }

    const VARYINGS: &str = "#version 120
varying vec2 uv; varying vec2 lm; varying vec4 tint; varying vec3 normal; varying float block;
";
    const VERTEX: &str = "#version 120
attribute vec4 mc_Entity;
varying vec2 uv; varying vec2 lm; varying vec4 tint; varying vec3 normal; varying float block;
void main() {
    gl_Position = ftransform();
    uv = (gl_TextureMatrix[0] * gl_MultiTexCoord0).xy;
    lm = (gl_TextureMatrix[1] * gl_MultiTexCoord1).xy;
    tint = gl_Color;
    normal = gl_NormalMatrix * gl_Normal;
    block = mc_Entity.x;
}";
    const LIT: &str =
        "uniform sampler2D texture; uniform sampler2D lightmap; uniform sampler2D noisetex;
void main() {
    vec4 color = texture2D(texture, uv) * tint;
    color.rgb *= texture2D(lightmap, lm).rgb;
    color.r += texture2D(noisetex, uv).r * 0.00001;
";
    const SCREEN_VERTEX: &str = "#version 120
varying vec2 uv;
void main() { gl_Position = ftransform(); uv = gl_MultiTexCoord0.xy; }";
    const FINAL: &str = "#version 120
varying vec2 uv; uniform sampler2D colortex0;
void main() { gl_FragColor = texture2D(colortex0, uv); }";

    fn final_only() -> Result<Arc<ProgramSet>, String> {
        let files = [("final.vsh", SCREEN_VERTEX), ("final.fsh", FINAL)];
        crate::glsl::fixtures::load("final-only", &files)
    }

    /// Draws everything it can and changes nothing. `extra` goes before the main function of the lit program and
    /// `outputs` to its end.
    fn plain_glsl(
        name: &str,
        extra: &str,
        outputs: &str,
        more: &[(&str, &str)],
    ) -> Result<Arc<ProgramSet>, String> {
        let lit = format!("{VARYINGS}{extra}{LIT}{outputs}\n}}");
        let mut files = vec![
            ("gbuffers_basic.vsh", VERTEX),
            (
                "gbuffers_basic.fsh",
                "#version 120\nvarying vec4 tint; void main() { gl_FragColor = tint; }",
            ),
            ("gbuffers_textured_lit.vsh", VERTEX),
            ("gbuffers_textured_lit.fsh", &lit),
            ("final.vsh", SCREEN_VERTEX),
            ("final.fsh", FINAL),
        ];
        files.extend_from_slice(more);
        crate::glsl::fixtures::load(name, &files)
    }

    /// Grass, glass, water and a flower in front of the camera, a player, and an arm.
    fn furnish(renderer: &mut Renderer) -> Camera {
        use mako_world::{BlockState, Column, ColumnPos, SectionPos, World};
        let mut world = World::new();
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            world.insert_column(ColumnPos { x, z }, Column::empty());
        }
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            world.set_block(x, 63, z, BlockState::new(2, 0));
        }
        for (x, y, id) in [
            (7, 64, 2),
            (8, 63, 9),
            (9, 63, 9),
            (8, 64, 20),
            (9, 64, 38),
            (10, 64, 50),
        ] {
            world.set_block(x, y, 9, BlockState::new(id, 0));
        }
        let mut mesher = crate::mesher::Mesher::new();
        for y in 3..=4 {
            let pos = SectionPos { x: 0, y, z: 0 };
            let mesh = mesher.mesh_section(&world, pos);
            renderer.world_mut().update_section(pos, mesh);
        }
        let camera = Camera::new(Vec3::new(8.5, 65.6, 13.5), 0.0, -0.35);
        let entities = renderer.entities_mut();
        entities.set_origin(camera.render_origin());
        entities.clear_for_pack(true);
        let arm = crate::entities::HandArm {
            model: mako_world::SkinModel::Classic,
            skin: None,
            textured: false,
            sleeve: false,
            light: glam::Mat3::IDENTITY,
        };
        entities.hand_arm(Mat4::from_translation(Vec3::new(-2.0, 0.0, -5.0)), &arm);
        renderer.hand_entities_mut().clear_for_pack(true);
        renderer
            .hand_entities_mut()
            .hand_arm(Mat4::from_translation(Vec3::new(0.8, -0.6, -1.5)), &arm);
        renderer.set_render_distance(Some(8));
        let image = |side: u32, texel: [u8; 4]| Image {
            width: side,
            height: side,
            rgba: texel.repeat((side * side) as usize),
        };
        let mut clouds = image(256, [255; 4]);
        for (n, texel) in clouds.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            texel[3] = if (n / 4 + n / 1024) % 2 == 0 { 255 } else { 0 };
        }
        assert!(renderer.set_cloud_texture(&clouds));
        let moon = Image {
            height: 64,
            rgba: [200, 200, 220, 255].repeat(128 * 64),
            ..image(128, [0; 4])
        };
        assert!(renderer.set_sky_textures(&image(32, [255, 240, 80, 255]), &moon));
        renderer.set_sky_state(SkyState {
            time: 3000.0,
            ..SkyState::default()
        });
        camera
    }

    #[test]
    fn a_glsl_pack_draws_everything_with_every_other_post_pass() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?;
        let camera = furnish(&mut renderer);
        let composite = "#version 120
varying vec2 uv;
uniform sampler2D colortex0; uniform sampler2D colortex1; uniform sampler2D colortex3;
uniform sampler2D depthtex0; uniform sampler2D depthtex1; uniform sampler2D depthtex2;
void main() {
    float depth = texture2D(depthtex0, uv).r + texture2D(depthtex1, uv).r + texture2D(depthtex2, uv).r;
    /* DRAWBUFFERS:03 */
    gl_FragData[0] = texture2D(colortex0, uv) + texture2D(colortex1, uv) * depth;
    gl_FragData[1] = texture2D(colortex3, uv);
}";
        let settings = "const int colortex0Format = R11F_G11F_B10F;
const int colortex1Format = RGBA16F;
const int colortex2Format = RGB8;
const bool colortex3Clear = false;
";
        let outputs = "/* DRAWBUFFERS:012 */
    gl_FragData[0] = color;
    gl_FragData[1] = vec4(normal * 0.5 + 0.5, block);";
        let more = [
            ("composite.vsh", SCREEN_VERTEX),
            ("composite.fsh", composite),
            ("composite2.vsh", SCREEN_VERTEX),
            ("composite2.fsh", composite),
            ("block.properties", "block.100=grass"),
        ];
        let plain = "gl_FragColor = color;";
        for pack in [
            plain_glsl("everything", settings, outputs, &more)?,
            plain_glsl("plain", "", plain, &[])?,
            final_only()?,
        ] {
            // The pack's id for grass, the block's own, or none where Mako draws the terrain.
            let grass = match pack.name.as_str() {
                "everything" => Some(100 << 4),
                "plain" => Some(2 << 4),
                _ => None,
            };
            renderer.set_shaders(shader_frame(pack));
            assert_eq!(renderer.shader_error(), None);
            for (scale, motion, blur) in [
                (100, false, false),
                (50, true, false),
                (50, false, true),
                (100, false, false),
            ] {
                renderer.set_render_scale(scale);
                renderer.set_motion_blur(motion.then_some(0.5));
                renderer.set_background_blur(blur);
                assert!(renderer.capture(&camera).is_ok());
                assert!(renderer.glsl.is_some() && renderer.shaders.is_none());
            }
            assert_eq!(renderer.post_parts() & POST_SHADERS, POST_SHADERS);
            let table = renderer.glsl.as_ref().and_then(GlslPipeline::entity_table);
            assert_eq!(table.map(|table| table[2 << 4]), grass);
            renderer.set_panorama(true, 0.0);
            assert!(renderer.capture(&camera).is_ok());
            renderer.set_panorama(false, 0.0);
            renderer.resize(80, 40);
            assert!(renderer.capture(&camera).is_ok());
            renderer.resize(64, 48);
        }
        // WGSL packs still take their own way.
        renderer.set_shaders(shader_frame(fixtures::set(&[(
            Pass::Final,
            fixtures::PLAIN,
        )])));
        assert!(renderer.glsl.is_none() && renderer.shaders.is_some());
        assert!(renderer.capture(&camera).is_ok());
        renderer.set_shaders(None);
        assert!(renderer.capture(&camera).is_ok());
        Ok(())
    }

    /// Uses every stage of a frame and every kind of texture.
    fn staged_glsl() -> Result<Arc<ProgramSet>, String> {
        let shadow = "#version 120
varying vec4 tint; varying vec2 uv; uniform sampler2D texture; uniform int renderStage;
/* DRAWBUFFERS:01 */
void main() {
    gl_FragData[0] = texture2D(texture, uv) * tint;
    gl_FragData[1] = vec4(float(renderStage == MC_RENDER_STAGE_TERRAIN_TRANSLUCENT));
}";
        let shadow_composite = "#version 120
varying vec2 uv; uniform sampler2D shadowcolor0; uniform sampler2D shadowtex1;
/* DRAWBUFFERS:1 */
void main() { gl_FragData[0] = texture2D(shadowcolor0, uv) + texture2D(shadowtex1, uv).r; }";
        let screen = "#version 120
const int colortex9Format = RGBA32F; const int colortex12Format = R32F; const int colortex0Format = RGBA16F;
const bool colortex9Clear = false; const int shadowMapResolution = 512; const int shadowcolor1Format = RG16F;
const bool shadowHardwareFiltering0 = true; const float sunPathRotation = -30.0;
varying vec2 uv; uniform sampler2D colortex0; uniform sampler2D colortex9; uniform sampler2D colortex12;
uniform sampler2D depthtex0; uniform sampler2D depthtex1;
uniform sampler2DShadow shadowtex0; uniform sampler2D shadowtex1; uniform sampler2D shadowcolor0; uniform sampler2D shadowcolor1;
/* RENDERTARGETS: 0,9,12 */
void main() {
    float lit = shadow2D(shadowtex0, vec3(uv, 0.5)).r + texture2D(shadowtex1, uv).r;
    gl_FragData[0] = texture2D(colortex0, uv) + lit * texture2D(shadowcolor0, uv) * texture2D(shadowcolor1, uv);
    gl_FragData[1] = texture2D(colortex9, uv) + texture2D(depthtex0, uv).r;
    gl_FragData[2] = texture2D(colortex12, uv) + texture2D(depthtex1, uv).r;
}";
        let properties =
            "blend.composite.colortex0=SRC_ALPHA ONE ONE ZERO\nblend.gbuffers_textured_lit=off
separateAo=true\noldLighting=false\noldHandLight=false";
        let more = [
            ("shadow.vsh", VERTEX),
            ("shadow.fsh", shadow),
            ("shadowcomp.vsh", SCREEN_VERTEX),
            ("shadowcomp.fsh", shadow_composite),
            ("prepare.vsh", SCREEN_VERTEX),
            ("prepare.fsh", screen),
            ("deferred.vsh", SCREEN_VERTEX),
            ("deferred.fsh", screen),
            ("deferred1.vsh", SCREEN_VERTEX),
            ("deferred1.fsh", screen),
            ("composite.vsh", SCREEN_VERTEX),
            ("composite.fsh", screen),
            ("composite15.vsh", SCREEN_VERTEX),
            ("composite15.fsh", screen),
            ("shaders.properties", properties),
        ];
        let outputs = "/* RENDERTARGETS: 0,9 */
    gl_FragData[0] = color; gl_FragData[1] = vec4(normal, block);";
        plain_glsl("staged", "", outputs, &more)
    }

    #[test]
    fn a_glsl_pack_runs_every_stage_of_a_frame() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?;
        renderer.world_mut().draw_directly_for_tests();
        run_staged(renderer)
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn a_graphics_adapter_runs_every_stage_of_a_frame() -> Result<(), String> {
        run_staged(test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?)
    }

    fn run_staged(mut renderer: Renderer) -> Result<(), String> {
        let camera = furnish(&mut renderer);
        let pack = staged_glsl()?;
        let compiled = pack.glsl.as_ref().ok_or("no GLSL")?;
        assert!(compiled.uses_shadows());
        renderer.set_shaders(shader_frame(pack));
        assert_eq!(renderer.shader_error(), None);
        for size in [(64, 48), (80, 40)] {
            renderer.resize(size.0, size.1);
            for _ in 0..3 {
                assert!(renderer.capture(&camera).is_ok());
            }
            assert!(renderer.glsl.is_some());
        }
        Ok(())
    }

    #[test]
    fn a_glsl_pack_reads_mip_levels() -> Result<(), String> {
        run_mipmapped(test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?).map(|_| ())
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn the_last_mip_level_is_the_average_of_the_screen() -> Result<(), String> {
        let renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        let (plain, mipmapped) = run_mipmapped(renderer)?;
        let average = |image: &Image, channel: usize| {
            let texels = image.rgba.as_chunks::<4>().0.iter();
            let count = texels.len() as f32;
            texels.map(|texel| f32::from(texel[channel])).sum::<f32>() / count
        };
        for channel in 0..3 {
            let expected = average(&plain, channel);
            assert!(expected > 10.0, "the screen is black");
            for texel in mipmapped.rgba.as_chunks::<4>().0 {
                let found = f32::from(texel[channel]);
                assert!((found - expected).abs() < 3.0, "{found} is not {expected}");
            }
        }
        Ok(())
    }

    /// The screen as it is, and as two passes in a row that only read the last mip level leave it.
    fn run_mipmapped(mut renderer: Renderer) -> Result<(Image, Image), String> {
        let camera = furnish(&mut renderer);
        renderer.resize(64, 64);
        renderer.set_shaders(shader_frame(plain_glsl(
            "unmipped",
            "const int colortex0Format = RGBA16F;\n",
            "gl_FragColor = color;",
            &[],
        )?));
        assert_eq!(renderer.shader_error(), None);
        let plain = settled(&mut renderer, &camera)?;
        let last_level = "#version 120
const int colortex0Format = RGBA16F; const bool gcolorMipmapEnabled = true;
varying vec2 uv; uniform sampler2D colortex0;
void main() { gl_FragColor = texture2DLod(colortex0, uv, 6.0); }";
        let more = [
            ("composite.vsh", SCREEN_VERTEX),
            ("composite.fsh", last_level),
            ("final.fsh", last_level),
        ];
        let pack = plain_glsl("mipped", "", "gl_FragColor = color;", &more)?;
        renderer.set_shaders(shader_frame(pack));
        assert_eq!(renderer.shader_error(), None);
        let mipmapped = settled(&mut renderer, &camera)?;
        for size in [(80, 40), (1, 1)] {
            renderer.resize(size.0, size.1);
            assert!(renderer.capture(&camera).is_ok());
        }
        assert!(renderer.glsl.is_some());
        Ok((plain, mipmapped))
    }

    /// A floor of grass at y 60 around the block (8, 8), with some blocks of `id` above it at `y`.
    fn floor_below(renderer: &mut Renderer, id: u16, y: i32) {
        use mako_world::{BlockState, Column, ColumnPos, SectionPos, World};
        let mut world = World::new();
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            world.insert_column(ColumnPos { x, z }, Column::empty());
        }
        for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
            world.set_block(x, 60, z, BlockState::new(2, 0));
            if (7..=9).contains(&x) && (7..=9).contains(&z) {
                world.set_block(x, y, z, BlockState::new(id, 0));
            }
        }
        let mut mesher = crate::mesher::Mesher::new();
        for y in 3..=4 {
            let pos = SectionPos { x: 0, y, z: 0 };
            let mesh = mesher.mesh_section(&world, pos);
            renderer.world_mut().update_section(pos, mesh);
        }
        renderer.set_render_distance(Some(8));
        renderer.set_sky_state(SkyState {
            time: 6000.0,
            ..SkyState::default()
        });
    }

    /// The color where the block at `at` is on the screen.
    fn pixel(image: &Image, camera: &Camera, at: Vec3) -> Result<[u8; 3], String> {
        let (width, height) = (image.width as f32, image.height as f32);
        let clip = camera.view_proj(width / height).project_point3(at);
        let (x, y) = ((clip.x * 0.5 + 0.5) * width, (0.5 - clip.y * 0.5) * height);
        let index = (y as usize * image.width as usize + x as usize) * 4;
        match image.rgba.get(index..index + 3) {
            Some([r, g, b]) => Ok([*r, *g, *b]),
            _ => Err(format!("{at} is not on the screen")),
        }
    }

    fn settled(renderer: &mut Renderer, camera: &Camera) -> Result<Image, String> {
        // The first frame of two-phase culling draws everything late.
        let first = renderer.capture(camera);
        first.map_err(|error| error.to_string())?;
        let second = renderer.capture(camera);
        second.map_err(|error| error.to_string())
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn the_depth_of_water_is_in_the_right_depth_textures() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        renderer.resize(320, 240);
        floor_below(&mut renderer, 9, 63);
        let camera = Camera::new(Vec3::new(8.5, 66.62, 11.5), 0.0, -0.8);
        // The distance along the view axis, 16 blocks being white.
        let glsl = "#version 120
varying vec2 uv; uniform sampler2D depthtex0; uniform sampler2D depthtex1; uniform sampler2D depthtex2;
float far_away(float depth) { return 0.05 / max(1.0 - depth, 0.00001) / 16.0; }
void main() {
    gl_FragColor = vec4(far_away(texture2D(depthtex0, uv).r), far_away(texture2D(depthtex1, uv).r),
        far_away(texture2D(depthtex2, uv).r), 1.0);
}";
        let wgsl = "@fragment fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
            let depth = textureSample(depthtex0, nearest_sampler, uv);
            return vec4<f32>(vec3<f32>(0.05 / max(1.0 - depth, 0.00001) / 16.0), 1.0);
        }";
        let last = [("final.vsh", SCREEN_VERTEX), ("final.fsh", glsl)];
        let packs = [
            ("wgsl", fixtures::set(&[(Pass::Final, wgsl)])),
            (
                "glsl without water",
                crate::glsl::fixtures::load("depths", &last)?,
            ),
            (
                "glsl",
                plain_glsl("water", "", "gl_FragColor = color;", &last)?,
            ),
        ];
        let distance = |at: Vec3| {
            let along = (at - camera.position).dot(camera.forward());
            along / 16.0 * 255.0
        };
        let surface = Vec3::new(8.5, 63.89, 8.5);
        // Where the same ray meets the floor.
        let ray = surface - camera.position;
        let floor = camera.position + ray * ((camera.position.y - 61.0) / -ray.y);
        let (near, far) = (distance(surface), distance(floor));
        assert!(far - near > 20.0);
        for (name, pack) in packs {
            renderer.set_shaders(shader_frame(pack));
            assert_eq!(renderer.shader_error(), None, "{name}");
            let image = settled(&mut renderer, &camera)?;
            let shown = pixel(&image, &camera, surface)?.map(f32::from);
            println!("{name}: {shown:?}, water {near}, floor {far}");
            let solid = if name == "wgsl" { near } else { far };
            for (shown, expected) in shown.into_iter().zip([near, solid, near]) {
                assert!((shown - expected).abs() < 4.0, "{name}: {shown} {expected}");
            }
        }
        Ok(())
    }

    /// Marks the solid terrain in `colortex4`, and shows what `composite1` makes of that and of the depths.
    fn marked_glsl() -> Result<Arc<ProgramSet>, String> {
        let gbuffer = |mark: &str| {
            format!(
                "{VARYINGS}uniform sampler2D texture;
/* DRAWBUFFERS:024 */
void main() {{
    gl_FragData[0] = vec4(texture2D(texture, uv).rgb * tint.rgb, 1.0);
    gl_FragData[1] = vec4(normal * 0.5 + 0.5, 1.0);
    gl_FragData[2] = vec4(0.0, {mark}, 0.0, 1.0);
}}"
            )
        };
        let screen = |buffers: &str, value: &str| {
            format!(
                "#version 120
varying vec2 uv; uniform sampler2D texture; uniform sampler2D gaux1;
uniform sampler2D depthtex0; uniform sampler2D depthtex1;
float mark = texture2D(gaux1, uv).g;
float all = texture2D(depthtex0, uv).r, solid = texture2D(depthtex1, uv).r;
/* DRAWBUFFERS:{buffers} */
void main() {{ gl_FragData[0] = {value}; }}"
            )
        };
        let same = "texture2D(texture, uv) + vec4(mark + all + solid) * 0.00001";
        let shown = "vec4(step(0.9, mark), step(solid, 0.99999), step(all + 0.00001, solid), 1.0)";
        let last = "#version 120
varying vec2 uv; uniform sampler2D colortex5; void main() { gl_FragColor = texture2D(colortex5, uv); }";
        let files = [
            ("gbuffers_terrain.vsh", VERTEX),
            ("gbuffers_terrain.fsh", &gbuffer("1.0")),
            ("gbuffers_water.vsh", VERTEX),
            ("gbuffers_water.fsh", &gbuffer("0.05")),
            ("deferred.vsh", SCREEN_VERTEX),
            ("deferred.fsh", &screen("0", same)),
            ("composite.vsh", SCREEN_VERTEX),
            ("composite.fsh", &screen("3", same)),
            ("composite1.vsh", SCREEN_VERTEX),
            ("composite1.fsh", &screen("5", shown)),
            ("final.vsh", SCREEN_VERTEX),
            ("final.fsh", last),
        ];
        crate::glsl::fixtures::load("marked", &files)
    }

    #[test]
    fn opaque_terrain_data_reaches_the_composites() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?;
        let camera = furnish(&mut renderer);
        renderer.set_shaders(shader_frame(marked_glsl()?));
        assert_eq!(renderer.shader_error(), None);
        assert!(renderer.capture(&camera).is_ok());
        let glsl = renderer.glsl.as_ref().ok_or("no pipeline")?;
        crate::glsl::fixtures::check_opaque_data(glsl)
    }

    /// Shows a chest whose front looks at the camera with a pack that draws nothing but the normals of block
    /// entities, times their color. Returns what is on the screen in the middle of that front.
    fn chest_front(
        renderer: &mut Renderer,
        name: &str,
        properties: &str,
    ) -> Result<[u8; 3], String> {
        use crate::tile_mesh::{StaticMesh, TileBuilder};
        use mako_world::{BlockState, Column, ColumnPos, World};
        renderer.resize(320, 240);
        floor_below(renderer, 2, 60);
        let mut world = World::new();
        world.insert_column(ColumnPos { x: 0, z: 0 }, Column::empty());
        world.set_block(8, 64, 8, BlockState::new(54, 3));
        let rect = mako_assets::SheetRect {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
        };
        let builder = TileBuilder::new(mako_assets::TileSheet {
            image: Image {
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            },
            rects: [("chest/normal".to_owned(), rect)].into_iter().collect(),
            font_widths: [5; 256],
        });
        let camera = Camera::new(Vec3::new(8.5, 64.6, 12.5), 0.0, 0.0);
        let mut mesh = StaticMesh::default();
        let mut normals = Vec::new();
        builder.build_static_with_normals(
            &world,
            (&mut mesh, &mut normals),
            (camera.position.to_array(), glam::IVec3::ZERO),
            (None, |_: mako_assets::SheetRect, _: &Image| false),
            |_, _| None,
        );
        assert_eq!(mesh.opaque.len(), 36 * 3);
        renderer.set_tiles_static(&mesh.opaque, &mesh.beams, mesh.origin);

        let vertex = "#version 120
varying vec4 tint; varying vec3 normal;
void main() { gl_Position = ftransform(); tint = gl_Color; normal = gl_Normal; }";
        let fragment = "#version 120
varying vec4 tint; varying vec3 normal;
/* DRAWBUFFERS:05 */
void main() {
    gl_FragData[0] = vec4(1.0);
    gl_FragData[1] = vec4((normal * 0.5 + 0.5) * tint.rgb, 1.0);
}";
        let last = FINAL.replace("colortex0", "colortex5");
        let files = [
            ("gbuffers_block.vsh", vertex),
            ("gbuffers_block.fsh", fragment),
            ("final.vsh", SCREEN_VERTEX),
            ("final.fsh", &last),
            ("shaders.properties", properties),
        ];
        let pack = crate::glsl::fixtures::load(name, &files)?;
        renderer.set_shaders(shader_frame(pack));
        assert_eq!(renderer.shader_error(), None);
        assert!(renderer.needs_tile_normals());
        renderer.set_static_normals(&normals);
        let image = settled(renderer, &camera)?;
        let glsl = renderer.glsl.as_ref().ok_or("no pipeline")?;
        crate::glsl::fixtures::check_block_entities(glsl);
        pixel(&image, &camera, Vec3::new(8.3, 64.3, 8.9375))
    }

    #[test]
    fn a_chest_goes_through_the_block_program() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?;
        chest_front(&mut renderer, "chest", "")?;
        Ok(())
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn a_chest_has_its_normal_and_shade_in_the_second_buffer() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        // South, with the shade of that side or without. Block entities are lit like entities (as on main), so that
        // side has the entity shade, not the 0.8 of a block's side.
        let south = crate::player_model::entity_shade(Vec3::Z);
        let shaded = |full: f32| (full * south).round() as u8;
        for (properties, expected) in [
            (
                "oldLighting=true",
                [shaded(128.0), shaded(128.0), shaded(255.0)],
            ),
            ("oldLighting=false", [128, 128, 255]),
        ] {
            let shown = chest_front(&mut renderer, "chest-shown", properties)?;
            let near = shown.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2);
            assert!(near, "{properties}: {shown:?}");
        }
        Ok(())
    }

    /// The checkered atlas with a row for the stages of cracks: a dark one and nothing next to each other.
    fn cracked_atlas() -> BlockAtlas {
        let mut atlas = crate::checker_atlas();
        let (width, height) = (atlas.image.width, atlas.image.height);
        let tall = height + 16;
        for rect in atlas.tiles.values_mut() {
            rect.v0 *= height as f32 / tall as f32;
            rect.v1 *= height as f32 / tall as f32;
        }
        for at in 0..16 * width {
            let dark = (at % width) % 16 < 8;
            let texel = if dark { [40, 40, 40, 255] } else { [0; 4] };
            atlas.image.rgba.extend_from_slice(&texel);
        }
        atlas.image.height = tall;
        for stage in 0..crate::crack::STAGES as u32 {
            let at = |texel: f32, side: u32| texel / side as f32;
            let (x, y) = ((stage * 16) as f32, height as f32);
            let rect = mako_assets::UvRect {
                u0: at(x + 0.5, width),
                v0: at(y + 0.5, tall),
                u1: at(x + 15.5, width),
                v1: at(y + 15.5, tall),
            };
            atlas.tiles.insert(format!("destroy_stage_{stage}"), rect);
        }
        atlas
    }

    /// Adds cracks, rain, snow, lightning and particles of every kind to what [`furnish`] made.
    fn stir(renderer: &mut Renderer) -> Result<Camera, String> {
        use crate::particles::ParticleInstance;
        let atlas = cracked_atlas();
        let set = renderer.set_block_atlas(&atlas);
        set.map_err(|error| error.to_string())?;
        let camera = furnish(renderer);
        // It would be in front of the particles.
        renderer.hand_entities_mut().clear();
        let picture = |texel: [u8; 4]| Image {
            width: 16,
            height: 16,
            rgba: texel.repeat(16 * 16),
        };
        let rain = picture([90, 110, 230, 200]);
        assert!(renderer.set_weather_textures(&rain, &picture([250, 250, 250, 200])));
        renderer.set_weather(WeatherView {
            rain: 1.0,
            ..WeatherView::default()
        });
        let column = |x, z, snow| RainColumn {
            x,
            z,
            top: 64,
            snow,
            sky: 15,
            block: 0,
        };
        renderer.set_rain_columns(&[column(5, 9, false), column(11, 9, true)], 10);
        renderer.set_cracks(&[Crack {
            block: [7, 64, 9],
            min: Vec3::new(7.0, 64.0, 9.0),
            max: Vec3::new(8.0, 65.0, 10.0),
            stage: 7,
            model: None,
        }]);
        assert!(renderer.set_particle_sheet(&picture([240, 60, 60, 255])));
        assert!(renderer.set_footprint_texture(&picture([60, 240, 60, 255])));
        let tile = atlas.tiles.get("stone").ok_or("no stone")?;
        let particle = |x: f32, uv, light| ParticleInstance {
            position: [x, 64.4, 11.0],
            half_size: 0.2,
            uv,
            color: [255; 4],
            light,
        };
        let whole = [0.0, 0.0, 1.0, 1.0];
        let batch = renderer.particle_batch_mut();
        batch.sheet = vec![particle(8.0, whole, ParticleInstance::FULL_BRIGHT)];
        let stone = [tile.u0, tile.v0, tile.u1, tile.v1];
        batch.blocks = vec![particle(8.5, stone, ParticleInstance::lit(15, 0))];
        let icon = crate::particles::item_icon_uv([0.0, 0.0, 16.0]);
        batch.items = vec![particle(9.0, icon, ParticleInstance::lit(15, 0))];
        let flat = ParticleInstance::flat(ParticleInstance::lit(15, 0));
        batch.footprints = vec![particle(9.5, whole, flat)];
        Ok(camera)
    }

    /// Cracks, weather and particles go to buffer 0 and to 5, 6 and 7, which are red only if `renderStage` is right.
    fn special_glsl(name: &str, properties: &str) -> Result<Arc<ProgramSet>, String> {
        let program = |stage: &str, own: u8| {
            format!(
                "{VARYINGS}uniform sampler2D texture; uniform sampler2D lightmap; uniform int renderStage;
/* DRAWBUFFERS:0{own} */
void main() {{
    vec4 color = texture2D(texture, uv) * tint;
    gl_FragData[0] = vec4(color.rgb * texture2D(lightmap, lm).rgb, color.a);
    gl_FragData[1] = vec4(float(renderStage == {stage}), normal.x, 0.0, 1.0);
}}"
            )
        };
        let cracks = program("MC_RENDER_STAGE_DESTROY", 5);
        let weather = program("MC_RENDER_STAGE_RAIN_SNOW", 6);
        let particles = program("MC_RENDER_STAGE_PARTICLES", 7);
        let last = "#version 120
varying vec2 uv; uniform sampler2D colortex5; uniform sampler2D colortex6; uniform sampler2D colortex7;
void main() {
    gl_FragColor = vec4(texture2D(colortex5, uv).r, texture2D(colortex6, uv).r, texture2D(colortex7, uv).r, 1.0);
}";
        let files = [
            ("gbuffers_damagedblock.vsh", VERTEX),
            ("gbuffers_damagedblock.fsh", &cracks),
            ("gbuffers_weather.vsh", VERTEX),
            ("gbuffers_weather.fsh", &weather),
            ("gbuffers_particles.vsh", VERTEX),
            ("gbuffers_particles.fsh", &particles),
            ("final.vsh", SCREEN_VERTEX),
            ("final.fsh", last),
            ("shaders.properties", properties),
        ];
        crate::glsl::fixtures::load(name, &files)
    }

    const NO_CRACK_BLEND: &str = "blend.gbuffers_damagedblock.colortex5=off\n";

    #[test]
    fn cracks_weather_and_particles_go_through_their_programs() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?;
        let camera = stir(&mut renderer)?;
        crate::glsl::fixtures::check_special_shapes(renderer.particles.layout());
        renderer.set_bolts(&[Bolt {
            pos: [8.0, 64.0, 0.0],
            age: 0.0,
            seed: 1,
        }]);
        renderer.set_weather(WeatherView {
            rain: 1.0,
            flash: 1.0,
            ..WeatherView::default()
        });
        for (name, properties, weather) in [
            ("special", "", true),
            ("special-dry", "weather=false\n", false),
        ] {
            renderer.set_shaders(shader_frame(special_glsl(name, properties)?));
            assert_eq!(renderer.shader_error(), None);
            settled(&mut renderer, &camera)?;
            let glsl = renderer.glsl.as_ref().ok_or("no pipeline")?;
            crate::glsl::fixtures::check_special(glsl, weather);
        }
        // The programs that stand in for them, with a colortex0 that Mako cannot draw to, and none at all.
        let hdr = "const int colortex0Format = RGBA16F;\n";
        for pack in [
            plain_glsl("special-stand-in", hdr, "gl_FragColor = color;", &[])?,
            final_only()?,
        ] {
            renderer.set_shaders(shader_frame(pack));
            assert_eq!(renderer.shader_error(), None);
            settled(&mut renderer, &camera)?;
        }
        Ok(())
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn cracks_weather_and_particles_show_where_they_are() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        renderer.resize(320, 240);
        let camera = stir(&mut renderer)?;
        // The dark half of the crack on the south face, both kinds of weather, and all four particles.
        let places = [
            (Vec3::new(7.25, 64.8, 10.0), 0),
            (Vec3::new(5.5, 66.0, 9.5), 1),
            (Vec3::new(11.5, 66.0, 9.5), 1),
            (Vec3::new(8.0, 64.4, 11.0), 2),
            (Vec3::new(8.5, 64.4, 11.0), 2),
            (Vec3::new(9.5, 64.4, 11.0), 2),
        ];
        for (name, weather) in [("shown", true), ("shown-dry", false)] {
            let properties = format!("{NO_CRACK_BLEND}weather={weather}\n");
            renderer.set_shaders(shader_frame(special_glsl(name, &properties)?));
            assert_eq!(renderer.shader_error(), None);
            let image = settled(&mut renderer, &camera)?;
            for (at, channel) in places {
                let shown = pixel(&image, &camera, at)?[channel];
                let expected = if channel == 1 && !weather { 0 } else { 255 };
                assert_eq!(shown, expected, "{name} {at} {channel}");
            }
            // Nothing of the crack where its texture is empty.
            let empty = pixel(&image, &camera, Vec3::new(7.75, 64.8, 10.0))?;
            assert_eq!(empty[0], 0);
        }
        // Without programs of their own they look as Mako draws them.
        renderer.set_shaders(None);
        let stock = settled(&mut renderer, &camera)?;
        let pack = plain_glsl("special-plain", "", "gl_FragColor = color;", &[])?;
        renderer.set_shaders(shader_frame(pack));
        assert_eq!(renderer.shader_error(), None);
        let shown = settled(&mut renderer, &camera)?;
        for (at, _) in places {
            let (a, b) = (pixel(&stock, &camera, at)?, pixel(&shown, &camera, at)?);
            let near = a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 24);
            assert!(near, "{at}: {a:?} {b:?}");
        }
        Ok(())
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn composites_tell_terrain_from_water_and_texture_is_upright() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        renderer.resize(320, 240);
        floor_below(&mut renderer, 9, 63);
        let camera = Camera::new(Vec3::new(8.5, 66.62, 11.5), 0.0, -0.8);
        renderer.set_shaders(shader_frame(marked_glsl()?));
        assert_eq!(renderer.shader_error(), None);
        let image = settled(&mut renderer, &camera)?;
        let floor = pixel(&image, &camera, Vec3::new(11.5, 61.0, 8.5))?;
        assert_eq!(floor, [255, 255, 0]);
        let water = pixel(&image, &camera, Vec3::new(8.5, 63.89, 8.5))?;
        assert_eq!(water, [0, 255, 255]);

        renderer.set_shaders(shader_frame(final_only()?));
        let expected = settled(&mut renderer, &camera)?;
        let alias = FINAL.replace("colortex0", "texture");
        let files = [("final.vsh", SCREEN_VERTEX), ("final.fsh", &alias)];
        let alias = crate::glsl::fixtures::load("alias", &files)?;
        renderer.set_shaders(shader_frame(alias));
        assert_eq!(renderer.shader_error(), None);
        let shown = settled(&mut renderer, &camera)?;
        assert!(difference(&expected, &shown, 0.0) < 0.1);
        Ok(())
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn shadows_fall_where_the_sun_does_not_reach() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        renderer.resize(320, 240);
        let camera = Camera::new(Vec3::new(8.5, 66.62, 15.5), 0.0, -0.6);
        let last = "#version 120
const bool shadowHardwareFiltering0 = true; const int shadowMapResolution = 2048;
const float shadowDistance = 64.0; const float sunPathRotation = 0.0;
varying vec2 uv; uniform sampler2D depthtex1; uniform sampler2D shadowtex0; uniform sampler2D shadowtex1;
uniform sampler2D shadowcolor0;
uniform mat4 gbufferProjectionInverse; uniform mat4 gbufferModelViewInverse;
uniform mat4 shadowModelView; uniform mat4 shadowProjection;
void main() {
    vec4 at = gbufferProjectionInverse * vec4(vec3(uv, texture2D(depthtex1, uv).r) * 2.0 - 1.0, 1.0);
    at = shadowProjection * shadowModelView * gbufferModelViewInverse * vec4(at.xyz / at.w, 1.0);
    vec3 place = at.xyz / at.w * 0.5 + 0.5;
    place.z -= 0.001;
    float solid = step(place.z, texture2D(shadowtex1, place.xy).r);
    gl_FragColor = vec4(shadow2D(shadowtex0, place).r, solid, texture2D(shadowcolor0, place.xy).b, 1.0);
}";
        let shadow = "#version 120
uniform int renderStage;
void main() { gl_FragColor = vec4(vec3(renderStage == MC_RENDER_STAGE_TERRAIN_TRANSLUCENT ? 0.0 : 0.5), 1.0); }";
        let outputs = "gl_FragColor = color;";
        let pack = |extra: &str| {
            let more = [
                ("shadow.vsh", VERTEX),
                ("shadow.fsh", shadow),
                ("final.vsh", SCREEN_VERTEX),
                ("final.fsh", last),
                ("shaders.properties", extra),
            ];
            plain_glsl("shadows", "", outputs, &more)
        };
        let (below, beside) = (Vec3::new(8.5, 61.0, 8.5), Vec3::new(11.5, 61.0, 8.5));
        let near = |shown: [u8; 3], expected: [u8; 3]| {
            shown.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2)
        };
        // Stone, then stained glass, which is translucent. The camera looks below both of them.
        for (id, extra, expected) in [
            (1, "", [0, 0, 128]),
            (95, "", [0, 255, 0]),
            (95, "shadowTranslucent=false", [255, 255, 128]),
            (1, "shadowTerrain=false", [255, 255, 255]),
        ] {
            floor_below(&mut renderer, id, 66);
            renderer.set_shaders(shader_frame(pack(extra)?));
            assert_eq!(renderer.shader_error(), None);
            let mut camera = camera;
            camera.position.y = 64.0;
            let image = settled(&mut renderer, &camera)?;
            let shown = pixel(&image, &camera, below)?;
            assert!(near(shown, expected), "{id} {extra}: {shown:?}");
            let lit = pixel(&image, &camera, beside)?;
            assert!(lit[0] > 253 && lit[1] > 253, "{id} {extra}: {lit:?}");
        }
        Ok(())
    }

    /// Shows what `shadowtex0` has at the place of each pixel in red, and `shown` in green and blue.
    fn casting_glsl(lit: &str) -> Result<Arc<ProgramSet>, String> {
        let last = "#version 120
const int shadowMapResolution = 2048; const float shadowDistance = 32.0; const float sunPathRotation = 0.0;
varying vec2 uv; uniform sampler2D colortex0; uniform sampler2D depthtex0; uniform sampler2D shadowtex0;
uniform mat4 gbufferProjectionInverse; uniform mat4 gbufferModelViewInverse;
uniform mat4 shadowModelView; uniform mat4 shadowProjection;
void main() {
    vec4 at = gbufferProjectionInverse * vec4(vec3(uv, texture2D(depthtex0, uv).r) * 2.0 - 1.0, 1.0);
    at = shadowProjection * shadowModelView * gbufferModelViewInverse * vec4(at.xyz / at.w, 1.0);
    vec3 place = at.xyz / at.w * 0.5 + 0.5;
    float open = step(place.z - 0.001, texture2D(shadowtex0, place.xy).r);
    gl_FragColor = vec4(open, texture2D(colortex0, uv).gb, 1.0);
}";
        let shadow = "#version 120
varying vec2 uv; varying vec4 tint; uniform sampler2D texture;
void main() { gl_FragColor = texture2D(texture, uv) * tint; }";
        let more = [
            ("shadow.vsh", VERTEX),
            ("shadow.fsh", shadow),
            ("final.vsh", SCREEN_VERTEX),
            ("final.fsh", last),
        ];
        plain_glsl("casting", "", lit, &more)
    }

    /// A slab of an entity in the dark, four blocks above the floor at (8.5, 61, 8.5).
    fn hovering(renderer: &mut Renderer, camera: &Camera) {
        let lamp = crate::Lamp {
            rgb: [0.06; 3],
            block: 5,
            sky: 10,
        };
        let entities = renderer.entities_mut();
        entities.clear_for_pack(true);
        entities.set_origin(camera.render_origin());
        let at = Vec3::new(8.5, 65.0, 8.5) - camera.render_origin().as_vec3();
        // Its front is up.
        entities.bobber(at, Vec3::X * 10.0, Vec3::NEG_Z * 10.0, lamp);
    }

    #[test]
    fn entities_are_ready_before_the_shadow_map_is_drawn() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?;
        floor_below(&mut renderer, 2, 60);
        let camera = Camera::new(Vec3::new(8.5, 63.0, 12.5), 0.0, -0.4);
        hovering(&mut renderer, &camera);
        assert_eq!(renderer.entity_shadow_sweep(), None);
        renderer.set_shaders(shader_frame(casting_glsl("gl_FragColor = color;")?));
        assert_eq!(renderer.shader_error(), None);
        renderer
            .capture(&camera)
            .map_err(|error| error.to_string())?;
        let glsl = renderer.glsl.as_ref().ok_or("no pipeline")?;
        assert!(glsl.draws_entities());
        // Two quads.
        assert_eq!(renderer.entity_renderer.pack_indices(), 12);
        crate::glsl::fixtures::check_entity_caster(renderer.entity_renderer.layout());
        let sweep = renderer.entity_shadow_sweep().ok_or("no shadows")?;
        assert!(sweep.y < 0.0 && (sweep.length() - 32.0).abs() < 1e-3);
        renderer.set_shaders(None);
        assert_eq!(renderer.entity_shadow_sweep(), None);
        Ok(())
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn entities_have_their_own_light_and_a_shadow() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        renderer.resize(320, 240);
        floor_below(&mut renderer, 2, 60);
        let camera = Camera::new(Vec3::new(8.5, 68.0, 12.5), 0.0, -0.9);
        hovering(&mut renderer, &camera);
        renderer.set_shaders(shader_frame(casting_glsl(
            "gl_FragColor = vec4(tint.r, lm, 1.0);",
        )?));
        assert_eq!(renderer.shader_error(), None);
        let image = settled(&mut renderer, &camera)?;
        let entity = pixel(&image, &camera, Vec3::new(8.5, 65.0, 8.2))?;
        println!("entity {entity:?}");
        // As for terrain: the middle of the texel of the lightmap.
        for (shown, level) in entity[1..].iter().zip([5.0, 10.0]) {
            let expected = (level * 16.0 + 8.0) / 256.0 * 255.0;
            assert!((f32::from(*shown) - expected).abs() < 3.0, "{entity:?}");
        }
        let mut camera = camera;
        camera.position.y = 64.0;
        let image = settled(&mut renderer, &camera)?;
        let below = pixel(&image, &camera, Vec3::new(8.5, 61.0, 8.5))?;
        let beside = pixel(&image, &camera, Vec3::new(11.0, 61.0, 8.5))?;
        println!("below {below:?}, beside {beside:?}");
        assert!(below[0] < 2 && beside[0] > 253, "{below:?} {beside:?}");
        Ok(())
    }

    /// The stock test atlas, where every normal is `normal` and there is no specular one.
    fn atlas_with_normals(normal: [u8; 4]) -> BlockAtlas {
        let mut atlas = crate::atlas::checker_atlas();
        atlas.image.rgba.as_chunks_mut::<4>().0.fill(normal);
        for (name, uv) in atlas.tiles.clone() {
            atlas.tiles.insert(format!("{name}_n"), uv);
        }
        atlas
    }

    /// Red, green / blue, white: its first row is at v = 0.
    fn picture() -> Result<Vec<u8>, String> {
        let rgba = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255; 4],
        ];
        mako_assets::encode_png(&Image {
            width: 2,
            height: 2,
            rgba: rgba.concat(),
        })
        .map_err(|error| error.to_string())
    }

    /// `lit` is the terrain's `gl_FragColor` and `last` that of `final`, which has a picture as `gaux2`.
    fn pictured_glsl(name: &str, lit: &str, last: &str) -> Result<Arc<ProgramSet>, String> {
        let lit = format!(
            "{VARYINGS}const int noiseTextureResolution = 64;
uniform sampler2D texture; uniform sampler2D normals; uniform sampler2D specular; uniform sampler2D noisetex;
void main() {{ gl_FragColor = {lit}; }}"
        );
        let last = format!(
            "#version 120
varying vec2 uv; uniform sampler2D colortex0; uniform sampler2D gaux2; uniform sampler2D depthtex1;
uniform sampler2D normals; uniform sampler2D specular; uniform sampler2D noisetex;
void main() {{ gl_FragColor = {last}; }}"
        );
        let properties = "texture.composite.gaux2=tex/a.png\ntexture.composite.depthtex1=tex/b.png
texture.gbuffers.noisetex=tex/b.png\n";
        let picture = picture()?;
        let files: [(&str, &[u8]); 8] = [
            ("gbuffers_terrain.vsh", VERTEX.as_bytes()),
            ("gbuffers_terrain.fsh", lit.as_bytes()),
            ("final.vsh", SCREEN_VERTEX.as_bytes()),
            ("final.fsh", last.as_bytes()),
            ("shaders.properties", properties.as_bytes()),
            ("tex/a.png", &picture),
            ("tex/b.png", &picture),
            (
                "tex/b.png.mcmeta",
                br#"{"texture":{"blur":true,"clamp":true}}"#,
            ),
        ];
        crate::glsl::fixtures::load_bytes(name, &files)
    }

    const ALL_LIT: &str = "texture2D(texture, uv) * texture2D(normals, uv) + texture2D(specular, uv) + texture2D(noisetex, uv)";
    const ALL_LAST: &str = "texture2D(colortex0, uv) + texture2D(gaux2, uv) + texture2D(depthtex1, uv) \
        + texture2D(normals, uv) + texture2D(specular, uv) + texture2D(noisetex, uv)";

    #[test]
    fn a_glsl_pack_reads_its_pictures_and_the_companions_of_the_atlas() -> Result<(), String> {
        use crate::glsl::fixtures::check_images;
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?;
        let camera = furnish(&mut renderer);
        renderer.set_shaders(shader_frame(pictured_glsl("pictured", ALL_LIT, ALL_LAST)?));
        assert_eq!(renderer.shader_error(), None);
        assert!(renderer.capture(&camera).is_ok());
        let glsl = renderer.glsl.as_ref().ok_or("not running")?;
        check_images(glsl, Some(64), &[(2, 2), (2, 2)], [false, false]);

        renderer
            .set_block_atlas(&atlas_with_normals([128, 128, 255, 255]))
            .map_err(|error| error.to_string())?;
        assert!(renderer.capture(&camera).is_ok());
        let glsl = renderer.glsl.as_ref().ok_or("not running")?;
        check_images(glsl, Some(64), &[(2, 2), (2, 2)], [true, false]);
        assert_eq!(renderer.shader_error(), None);
        Ok(())
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn pictures_and_companions_look_as_they_should() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        let camera = furnish(&mut renderer);
        let normal = [10, 200, 30, 255];
        renderer
            .set_block_atlas(&atlas_with_normals(normal))
            .map_err(|error| error.to_string())?;
        let mut shot = |name: &str, lit: &str, last: &str| -> Result<Image, String> {
            renderer.set_shaders(shader_frame(pictured_glsl(name, lit, last)?));
            if let Some(error) = renderer.shader_error() {
                return Err(error.to_owned());
            }
            renderer
                .capture(&camera)
                .map_err(|error| error.to_string())?;
            let shown = renderer.capture(&camera);
            shown.map_err(|error| error.to_string())
        };
        let at = |image: &Image, x: f32, y: f32| -> [u8; 3] {
            let x = (image.width as f32 * x) as usize;
            let y = (image.height as f32 * y) as usize;
            let i = (y * image.width as usize + x) * 4;
            [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]]
        };
        // v = 0 is at the bottom of the screen. Sharp and repeated, as `a.png` has no `.mcmeta`.
        let tiled = shot(
            "tiled",
            "vec4(1.0)",
            "vec4(texture2D(gaux2, uv * 2.0).rgb, 1.0)",
        )?;
        for (x, y) in [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.5, 0.5)] {
            assert_eq!(at(&tiled, x + 0.1, y + 0.4), [255, 0, 0]);
            assert_eq!(at(&tiled, x + 0.4, y + 0.4), [0, 255, 0]);
            assert_eq!(at(&tiled, x + 0.1, y + 0.1), [0, 0, 255]);
            assert_eq!(at(&tiled, x + 0.4, y + 0.1), [255, 255, 255]);
        }
        // Smooth and clamped, also in the place of a depth texture.
        let smooth = shot(
            "smooth",
            "vec4(1.0)",
            "vec4(texture2D(depthtex1, uv * 2.0).rgb, 1.0)",
        )?;
        assert_eq!(at(&smooth, 0.9, 0.1), [255, 255, 255]);
        let middle = at(&smooth, 0.25, 0.98);
        assert!(middle[0].abs_diff(128) < 24 && middle[1].abs_diff(128) < 24);
        // Without an atlas there is nothing but the defaults.
        let flat = shot(
            "flat",
            "vec4(1.0)",
            "texture2D(normals, uv) + texture2D(specular, uv)",
        )?;
        assert_eq!(at(&flat, 0.5, 0.5), [128, 128, 255]);
        let ground = shot(
            "ground",
            "vec4(texture2D(normals, uv).rgb, 1.0)",
            "texture2D(colortex0, uv)",
        )?;
        assert_eq!(at(&ground, 0.5, 0.9), normal[..3]);
        Ok(())
    }

    #[test]
    fn a_pack_keeps_being_drawn_until_the_next_is_installed() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no renderer")?;
        let camera = furnish(&mut renderer);
        let first = plain_glsl("first", "", "gl_FragColor = color;", &[])?;
        let second = plain_glsl("second", "", "gl_FragColor = color;", &[])?;
        renderer.set_shaders(shader_frame(first.clone()));
        assert!(renderer.glsl.as_ref().is_some_and(|glsl| glsl.runs(&first)));
        assert!(!renderer.shader_building());
        // Another pack: the first is drawn while the second is made, and goes when the second is installed.
        renderer.build_inline = false;
        renderer.set_shaders(shader_frame(second.clone()));
        assert!(renderer.shader_building());
        assert!(renderer.glsl.as_ref().is_some_and(|glsl| glsl.runs(&first)));
        assert!(renderer.capture(&camera).is_ok());
        renderer.resize(96, 64);
        assert!(
            renderer.glsl.as_ref().is_some_and(|glsl| glsl.runs(&first)),
            "it follows the size"
        );
        assert!(renderer.capture(&camera).is_ok());
        assert!(renderer.wait_for_shaders().is_some());
        assert!(
            renderer
                .glsl
                .as_ref()
                .is_some_and(|glsl| glsl.runs(&second))
        );
        assert!(!renderer.shader_building());
        // A pack that does not build leaves the stock picture with its error, not the pack before.
        let mut broken =
            mako_shaderpack::CompiledPack::clone(second.glsl.as_ref().ok_or("no GLSL")?);
        for program in &mut broken.programs {
            if program.program == mako_shaderpack::Program::Final {
                program.fragment_wgsl += "\nfn broken() -> f32 { return 1u; }\n";
            }
        }
        let broken = Arc::new(ProgramSet {
            glsl: Some(crate::shader_pack::GlslPack::new(broken)),
            ..ProgramSet::clone(&second)
        });
        renderer.set_shaders(shader_frame(broken));
        assert!(
            renderer.glsl.is_some(),
            "the pack before is drawn while it is made"
        );
        renderer.wait_for_shaders();
        assert!(renderer.glsl.is_none() && renderer.shader_error().is_some());
        assert!(renderer.capture(&camera).is_ok());
        // None, and 1.21.11, take a pack away at once, also one that is being replaced.
        renderer.build_inline = true;
        renderer.set_shaders(shader_frame(first.clone()));
        renderer.build_inline = false;
        renderer.set_shaders(shader_frame(second.clone()));
        renderer.set_shaders(None);
        assert!(renderer.glsl.is_none() && !renderer.shader_building());
        renderer.build_inline = true;
        renderer.set_shaders(shader_frame(first.clone()));
        renderer.build_inline = false;
        renderer.set_shaders(shader_frame(second.clone()));
        renderer.set_v774(true);
        renderer.set_shaders(shader_frame(second));
        assert!(renderer.glsl.is_none() && !renderer.shader_building());
        Ok(())
    }

    /// A pack whose final program shows one color.
    fn colored(name: &str, color: &str) -> Result<Arc<ProgramSet>, String> {
        let fragment =
            format!("#version 120\nvoid main() {{ gl_FragColor = vec4({color}, 1.0); }}");
        let files = [
            ("final.vsh", SCREEN_VERTEX),
            ("final.fsh", fragment.as_str()),
        ];
        crate::glsl::fixtures::load(name, &files)
    }

    /// The GPU memory the allocator holds for the renderer's device, where the backend says.
    fn allocated(renderer: &Renderer) -> Option<u64> {
        let report = renderer.device.generate_allocator_report()?;
        Some(report.total_allocated_bytes)
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn the_old_pack_draws_until_the_new_one_installs() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        renderer.resize(320, 240);
        let camera = furnish(&mut renderer);
        let middle = |renderer: &mut Renderer| -> Result<[u8; 3], String> {
            let image = renderer
                .capture(&camera)
                .map_err(|error| error.to_string())?;
            let at = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
            let texel = image.rgba.get(at..at + 3).ok_or("no pixel")?;
            Ok([texel[0], texel[1], texel[2]])
        };
        let stock = middle(&mut renderer)?;
        let red = colored("red", "1.0, 0.0, 0.0")?;
        let green = colored("green", "0.0, 1.0, 0.0")?;
        renderer.set_shaders(shader_frame(red));
        assert_eq!(middle(&mut renderer)?, [255, 0, 0]);
        assert_ne!(stock, [255, 0, 0]);
        renderer.build_inline = false;
        renderer.set_shaders(shader_frame(green.clone()));
        assert!(renderer.shader_building());
        for _ in 0..3 {
            assert_eq!(
                middle(&mut renderer)?,
                [255, 0, 0],
                "the old pack, not stock"
            );
        }
        renderer.wait_for_shaders();
        assert_eq!(middle(&mut renderer)?, [0, 255, 0]);
        renderer.set_shaders(None);
        assert_eq!(middle(&mut renderer)?, stock, "None is at once");

        // How much more GPU memory two packs take while they are both there, for MAKO_TEST_PACKS (or the two above).
        renderer.build_inline = true;
        let size = std::env::var("MAKO_TEST_SIZE").ok();
        let (width, height) = size
            .as_deref()
            .and_then(|size| size.split_once('x'))
            .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .unwrap_or((1920, 1080));
        renderer.resize(width, height);
        let packs = match std::env::var_os("MAKO_TEST_PACKS") {
            Some(dir) => {
                let dir = std::path::Path::new(&dir);
                let names = std::env::var("MAKO_TEST_PACK_NAMES").unwrap_or_default();
                let mut packs = Vec::new();
                for name in names.split(',').filter(|name| !name.is_empty()) {
                    packs.push(crate::glsl::fixtures::load_from(dir, name)?);
                }
                packs
            }
            None => vec![colored("red", "1.0, 0.0, 0.0")?, green],
        };
        let Some(base) = allocated(&renderer) else {
            println!("the backend does not report its memory");
            return Ok(());
        };
        for pair in packs.windows(2) {
            let [old, new] = pair else { continue };
            renderer.build_inline = true;
            renderer.set_shaders(shader_frame(old.clone()));
            middle(&mut renderer)?;
            let one = allocated(&renderer).unwrap_or(0);
            renderer.build_inline = false;
            renderer.set_shaders(shader_frame(new.clone()));
            // Made but not installed: both packs are there.
            let build = renderer.shader_build.take().ok_or("not building")?;
            let made = build.made.recv().map_err(|error| error.to_string())?;
            let both = allocated(&renderer).unwrap_or(0);
            renderer.install_shaders(build, made);
            middle(&mut renderer)?;
            let after = allocated(&renderer).unwrap_or(0);
            let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
            println!(
                "{width}x{height} {} -> {}: stock {:.1} MiB, old pack +{:.1} MiB, both +{:.1} MiB (peak extra {:.1} MiB), new pack +{:.1} MiB",
                old.name,
                new.name,
                mib(base),
                mib(one.saturating_sub(base)),
                mib(both.saturating_sub(base)),
                mib(both.saturating_sub(one)),
                mib(after.saturating_sub(base)),
            );
            renderer.set_shaders(None);
        }
        Ok(())
    }

    #[test]
    fn a_glsl_pack_that_does_not_build_falls_back_to_the_stock_picture() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::NOOP).ok_or("no noop renderer")?;
        let camera = furnish(&mut renderer);
        let good = plain_glsl("good", "", "gl_FragColor = color;", &[])?;
        let mut broken = mako_shaderpack::CompiledPack::clone(good.glsl.as_ref().ok_or("no GLSL")?);
        for program in &mut broken.programs {
            if program.program == mako_shaderpack::Program::Final {
                program.fragment_wgsl += "\nfn broken() -> f32 { return 1u; }\n";
            }
        }
        let broken = Arc::new(ProgramSet {
            glsl: Some(crate::shader_pack::GlslPack::new(broken)),
            ..ProgramSet::clone(&good)
        });
        renderer.set_shaders(shader_frame(broken));
        assert!(renderer.glsl.is_none() && renderer.shaders.is_none());
        let error = renderer.shader_error().ok_or("no error")?;
        assert!(error.starts_with("final: "), "{error}");
        assert!(renderer.capture(&camera).is_ok());
        renderer.set_shaders(shader_frame(good));
        assert_eq!(renderer.shader_error(), None);
        assert!(renderer.glsl.is_some());
        Ok(())
    }

    /// The average difference of a color channel between two pictures, leaving out the topmost part of them.
    fn difference(a: &Image, b: &Image, skipped: f32) -> f32 {
        let start = (a.height as f32 * skipped) as usize * a.width as usize * 4;
        let channels = a.rgba.iter().zip(&b.rgba).skip(start);
        let sum: u32 = channels.map(|(a, b)| u32::from(a.abs_diff(*b))).sum();
        sum as f32 / (a.rgba.len() - start) as f32
    }

    #[test]
    #[ignore = "needs a graphics adapter"]
    fn a_plain_glsl_pack_looks_like_the_stock_picture() -> Result<(), String> {
        let mut renderer = test_renderer(wgpu::Backends::VULKAN).ok_or("no Vulkan adapter")?;
        renderer.resize(320, 240);
        let camera = furnish(&mut renderer);
        let mut up = camera;
        (up.yaw, up.pitch) = (-std::f32::consts::FRAC_PI_2, 0.7);
        let mut shot = |name: &str, frame| {
            let camera = if name.starts_with("up") { &up } else { &camera };
            // As in the game: the pipelines are made on another thread while frames go on.
            renderer.build_inline = false;
            let started = std::time::Instant::now();
            renderer.set_shaders(frame);
            let switch = started.elapsed();
            let waited = std::time::Instant::now();
            let installed = renderer.wait_for_shaders();
            println!(
                "{name}: set_shaders {switch:?} on the render thread, pipelines ready {:?} later, installing {installed:?}",
                waited.elapsed()
            );
            if let Some(error) = renderer.shader_error() {
                return Err(error.to_owned());
            }
            // The first frame of two-phase culling draws everything late.
            renderer
                .capture(camera)
                .map_err(|error| error.to_string())?;
            let image = renderer
                .capture(camera)
                .map_err(|error| error.to_string())?;
            if let Some(dir) = std::env::var_os("MAKO_TEST_SHOTS") {
                let mut out = format!("P6 {} {} 255\n", image.width, image.height).into_bytes();
                out.extend(image.rgba.chunks(4).flat_map(|texel| texel[..3].to_vec()));
                let path = std::path::Path::new(&dir).join(format!("{name}.ppm"));
                std::fs::write(path, out).map_err(|error| error.to_string())?;
            }
            Ok(image)
        };
        let stock = shot("stock", None)?;
        let final_only = final_only()?;
        let passed = shot("final-only", shader_frame(final_only))?;
        assert!(difference(&stock, &passed, 0.0) < 0.1);
        let hdr = "const int colortex0Format = RGBA16F;\n";
        let plain = "gl_FragColor = color;";
        // Packs get unlit entity colors. Reproduce player_model::entity_shade for both
        // arms in furnish: their light matrices are identity, so use the raw normal.
        let arm_vertex = VERTEX.replace(
            "tint = gl_Color;",
            "vec3 n = normalize(gl_Normal);
    float diffuse = max(dot(n, normalize(vec3(0.2, 1.0, -0.7))), 0.0)
                  + max(dot(n, normalize(vec3(-0.2, 1.0, 0.7))), 0.0);
    tint = gl_Color;
    tint.rgb *= min(0.4 + 0.6 * diffuse, 1.0);",
        );
        let arm_fragment = format!("{VARYINGS}{LIT}{plain}\n}}");
        let arms = [
            ("gbuffers_entities.vsh", arm_vertex.as_str()),
            ("gbuffers_entities.fsh", arm_fragment.as_str()),
            ("gbuffers_hand.vsh", arm_vertex.as_str()),
            ("gbuffers_hand.fsh", arm_fragment.as_str()),
        ];
        for (name, extra) in [("plain", ""), ("hdr", hdr)] {
            let shown = shot(name, shader_frame(plain_glsl(name, extra, plain, &arms)?))?;
            // The sky has no fog in this pack, so only what is below it is the same.
            let off = difference(&stock, &shown, 0.4);
            assert!(off < 1.0, "{name}: {off}");
        }
        // Upwards, to the sun and the clouds.
        let above = shot("up-stock", None)?;
        let shown = shot("up-plain", shader_frame(plain_glsl("up", "", plain, &[])?))?;
        let off = difference(&above, &shown, 0.0);
        assert!(off < 20.0, "{off}");
        if let Some(dir) = std::env::var_os("MAKO_TEST_PACKS") {
            let dir = std::path::Path::new(&dir);
            let names = std::env::var("MAKO_TEST_PACK_NAMES").unwrap_or_default();
            for name in names.split(',') {
                let set = crate::glsl::fixtures::load_from(dir, name)?;
                shot(name, shader_frame(set))?;
            }
        }
        assert_eq!(shot("stock-again", None)?.rgba, stock.rgba);
        Ok(())
    }

    #[test]
    fn half_floats_decode() {
        assert_eq!(half_to_f32(0x0000), 0.0);
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0xbc00), -1.0);
        assert!(half_to_f32(0x7c00).is_infinite());
        assert!(half_to_f32(0x7e00).is_nan());
        assert!((half_to_f32(0x0001) - 5.96e-8).abs() < 1e-9);
    }

    #[test]
    fn pixels_convert_per_format() {
        let bgra = wgpu::TextureFormat::Bgra8Unorm;
        assert_eq!(capture_pixel(bgra, &[1, 2, 3, 4]), [3, 2, 1, 255]);
        let rgba = wgpu::TextureFormat::Rgba8Unorm;
        assert_eq!(capture_pixel(rgba, &[1, 2, 3, 4]), [1, 2, 3, 255]);
        let float = wgpu::TextureFormat::Rgba16Float;
        let bytes = [0x00, 0x3c, 0x00, 0x38, 0x00, 0x00, 0x00, 0x3c];
        assert_eq!(capture_pixel(float, &bytes), [255, 128, 0, 255]);
        let overflow = [0x00, 0x7c, 0x00, 0xbc, 0x00, 0x7e, 0, 0];
        assert_eq!(capture_pixel(float, &overflow), [255, 0, 0, 255]);
        assert_eq!(capture_pixel_bytes(float), Some(8));
        assert_eq!(capture_pixel_bytes(wgpu::TextureFormat::R8Unorm), None);
    }
}
