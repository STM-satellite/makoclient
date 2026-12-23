use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::mem::{Discriminant, discriminant};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mako_protocol::client::ServerEvent;
use mako_render::{GpuFrame, PASSES, SECTIONS, TimingMode};
use rustc_hash::FxHashMap;

use crate::framestats::{LOOP_GAP, PHASES};

pub const STAGES: usize = PHASES.len() + 1;
const NETWORK: usize = PHASES.len();
const UNMEASURED: usize = STAGES;
const CAUSES: usize = STAGES + 1;
const TOP: usize = 3;
const RING: usize = 2048;
const MIN_FRAMES: usize = 120;
const SPIKE_FACTOR: f32 = 2.0;
const UNMEASURED_SHARE: f32 = 0.3;
const BUCKET_MS: f32 = 0.1;
const BUCKETS: usize = 2000;
const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_secs(60);
const SPIKE_LINES_PER_SECOND: u32 = 10;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const QUEUE: usize = 256;
const PACKET_TYPES: usize = 256;
const MINUTE_PACKET_TYPES: usize = 8;
const GPU_WAIT_FRAMES: u32 = 16;
const PENDING_SPIKES: usize = 32;

pub fn env_enabled() -> bool {
    std::env::var_os("MAKO_PERF_RECORD").is_some_and(|value| !value.is_empty() && value != "0")
}

pub fn dir() -> Option<PathBuf> {
    crate::menu::config_dir().map(|dir| dir.join("perf"))
}

pub fn stage_name(index: usize) -> &'static str {
    match index {
        NETWORK => "network",
        UNMEASURED => "unmeasured",
        LOOP_GAP => "between frames",
        _ => PHASES.get(index).copied().unwrap_or("unknown"),
    }
}

pub fn median(values: &mut [f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mid = values.len() / 2;
    let (_, middle, _) = values.select_nth_unstable_by(mid, f32::total_cmp);
    *middle
}

pub fn is_spike(total_ms: f32, median_ms: f32) -> bool {
    median_ms > 0.0 && total_ms > median_ms * SPIKE_FACTOR
}

pub fn top_stages(stages: &[f32; STAGES]) -> [(usize, f32); TOP] {
    let mut top = [(0usize, 0.0f32); TOP];
    let mut used = [false; STAGES];
    for slot in &mut top {
        let mut best = (0usize, 0.0f32);
        for (index, &ms) in stages.iter().enumerate() {
            if !used[index] && ms > best.1 {
                best = (index, ms);
            }
        }
        used[best.0] = true;
        *slot = best;
    }
    top
}

pub fn cause(total_ms: f32, stages: &[f32; STAGES]) -> usize {
    let (index, ms) = top_stages(stages)[0];
    if ms < total_ms * UNMEASURED_SHARE {
        UNMEASURED
    } else {
        index
    }
}

#[derive(Debug, Clone)]
pub struct Histogram {
    counts: Vec<u32>,
    total: u64,
    sum_ms: f64,
    max_ms: f32,
    over_sum_ms: f64,
}

impl Default for Histogram {
    fn default() -> Self {
        Self {
            counts: vec![0; BUCKETS + 1],
            total: 0,
            sum_ms: 0.0,
            max_ms: 0.0,
            over_sum_ms: 0.0,
        }
    }
}

impl Histogram {
    pub fn add(&mut self, ms: f32) {
        let index = ((ms / BUCKET_MS) as usize).min(BUCKETS);
        if let Some(count) = self.counts.get_mut(index) {
            *count = count.saturating_add(1);
        }
        self.total += 1;
        self.sum_ms += f64::from(ms);
        self.max_ms = self.max_ms.max(ms);
        if index == BUCKETS {
            self.over_sum_ms += f64::from(ms);
        }
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn max_ms(&self) -> f32 {
        self.max_ms
    }

    pub fn mean_ms(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.sum_ms / self.total as f64
        }
    }

    fn bucket_ms(&self, index: usize) -> f64 {
        if index >= BUCKETS {
            let count = self.counts.get(BUCKETS).copied().unwrap_or(0);
            if count == 0 {
                f64::from(BUCKET_MS) * BUCKETS as f64
            } else {
                self.over_sum_ms / f64::from(count)
            }
        } else {
            (index as f64 + 0.5) * f64::from(BUCKET_MS)
        }
    }

    pub fn quantile_ms(&self, q: f64) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        let target = ((q * self.total as f64).ceil() as u64).max(1);
        let mut seen = 0u64;
        for (index, &count) in self.counts.iter().enumerate() {
            seen += u64::from(count);
            if seen >= target {
                return self.bucket_ms(index);
            }
        }
        self.bucket_ms(BUCKETS)
    }

    pub fn low_fps(&self, share: f64) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        let want = ((self.total as f64 * share).ceil() as u64).max(1);
        let mut taken = 0u64;
        let mut sum = 0.0;
        for (index, &count) in self.counts.iter().enumerate().rev() {
            if count == 0 {
                continue;
            }
            let take = u64::from(count).min(want - taken);
            sum += take as f64 * self.bucket_ms(index);
            taken += take;
            if taken >= want {
                break;
            }
        }
        if sum <= 0.0 {
            0.0
        } else {
            taken as f64 * 1000.0 / sum
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub seconds: f64,
    pub frames: u64,
    pub average_fps: f64,
    pub median_ms: f64,
    pub low_1_fps: f64,
    pub low_01_fps: f64,
    pub worst_ms: f64,
    pub spikes: u64,
    pub causes: [u32; CAUSES],
}

impl Summary {
    pub fn build(hist: &Histogram, seconds: f64, spikes: u64, causes: [u32; CAUSES]) -> Self {
        let mean = hist.mean_ms();
        Self {
            seconds,
            frames: hist.total(),
            average_fps: if mean > 0.0 { 1000.0 / mean } else { 0.0 },
            median_ms: hist.quantile_ms(0.5),
            low_1_fps: hist.low_fps(0.01),
            low_01_fps: hist.low_fps(0.001),
            worst_ms: f64::from(hist.max_ms()),
            spikes,
            causes,
        }
    }

    fn write_json(&self, out: &mut String) {
        let _ = write!(
            out,
            "{{\"kind\":\"summary\",\"seconds\":{:.1},\"frames\":{},\"avg_fps\":{:.1},\"median_ms\":{:.2},\"low1_fps\":{:.1},\"low01_fps\":{:.1},\"worst_ms\":{:.2},\"spikes\":{},\"spike_causes\":{{",
            self.seconds,
            self.frames,
            self.average_fps,
            self.median_ms,
            self.low_1_fps,
            self.low_01_fps,
            self.worst_ms,
            self.spikes,
        );
        let mut first = true;
        for (index, &count) in self.causes.iter().enumerate() {
            if count == 0 {
                continue;
            }
            if !first {
                out.push(',');
            }
            first = false;
            let _ = write!(out, "\"{}\":{count}", stage_name(index));
        }
        out.push_str("}}");
    }
}

fn write_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GpuInfo {
    pub adapter: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub present_mode: String,
    pub timing: &'static str,
    pub timed: bool,
}

impl GpuInfo {
    pub fn new(
        info: &wgpu::AdapterInfo,
        present_mode: wgpu::PresentMode,
        mode: TimingMode,
        requested: bool,
    ) -> Self {
        let timed = requested && mode != TimingMode::Unsupported;
        Self {
            adapter: info.name.clone(),
            backend: format!("{:?}", info.backend),
            device_type: format!("{:?}", info.device_type),
            driver: format!("{} {}", info.driver, info.driver_info)
                .trim()
                .to_owned(),
            present_mode: format!("{present_mode:?}"),
            timing: if requested {
                mode.name()
            } else {
                "off until restart"
            },
            timed,
        }
    }

    fn write_json(&self, out: &mut String) {
        out.push_str("{\"adapter\":");
        write_text(out, &self.adapter);
        out.push_str(",\"backend\":");
        write_text(out, &self.backend);
        out.push_str(",\"device_type\":");
        write_text(out, &self.device_type);
        out.push_str(",\"driver\":");
        write_text(out, &self.driver);
        out.push_str(",\"present_mode\":");
        write_text(out, &self.present_mode);
        out.push_str(",\"timing\":");
        write_text(out, self.timing);
        out.push('}');
    }
}

fn write_passes(out: &mut String, passes: &[f32; PASSES]) {
    out.push('{');
    let mut first = true;
    for (section, &ms) in SECTIONS.iter().zip(passes) {
        if ms <= 0.0 {
            continue;
        }
        if !first {
            out.push(',');
        }
        first = false;
        let _ = write!(out, "\"{}\":{ms:.3}", section.name());
    }
    out.push('}');
}

fn write_start(out: &mut String, gpu: &GpuInfo) {
    let _ = write!(
        out,
        "{{\"kind\":\"start\",\"client\":\"{}\",\"os\":\"{}\",\"stages\":[",
        env!("MAKO_RELEASE_VERSION"),
        std::env::consts::OS,
    );
    for index in 0..STAGES {
        if index > 0 {
            out.push(',');
        }
        let _ = write!(out, "\"{}\"", stage_name(index));
    }
    out.push_str("],\"gpu\":");
    gpu.write_json(out);
    if gpu.timed {
        out.push_str(",\"gpu_passes\":[");
        for (index, section) in SECTIONS.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{}\"", section.name());
        }
        out.push(']');
    }
    out.push('}');
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct GpuMean {
    frames: u32,
    total_ms: f32,
    passes: [f32; PASSES],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Context {
    pub in_game: bool,
    pub unfocused: bool,
    pub gui_open: bool,
    pub vsync: bool,
    pub fullscreen: u8,
    pub render_distance: u8,
    pub fps_limit: u32,
    pub entities: u32,
    pub players: u32,
    pub chunks_loaded: u32,
    pub mesh_pending: u32,
    pub post: u8,
}

const POST_NAMES: [(u8, &str); 6] = [
    (mako_render::gpu::POST_MOTION_BLUR, "motion_blur"),
    (mako_render::gpu::POST_PANORAMA, "panorama"),
    (mako_render::gpu::POST_MENU_BLUR, "menu_blur"),
    (mako_render::gpu::POST_HUD_BLUR, "hud_blur"),
    (mako_render::gpu::POST_RENDER_SCALE, "render_scale"),
    (mako_render::gpu::POST_SHADERS, "shaders"),
];

impl Context {
    fn write_json(&self, out: &mut String) {
        let fullscreen = match self.fullscreen {
            0 => "windowed",
            1 => "borderless",
            _ => "exclusive",
        };
        let _ = write!(
            out,
            "{{\"gui\":{},\"entities\":{},\"players\":{},\"chunks\":{},\"mesh_pending\":{},\"render_distance\":{},\"fps_limit\":{},\"vsync\":{},\"fullscreen\":\"{fullscreen}\"}}",
            self.gui_open,
            self.entities,
            self.players,
            self.chunks_loaded,
            self.mesh_pending,
            self.render_distance,
            self.fps_limit,
            self.vsync,
        );
        out.pop();
        out.push_str(",\"post\":[");
        let mut first = true;
        for (bit, name) in POST_NAMES {
            if self.post & bit != 0 {
                if !first {
                    out.push(',');
                }
                first = false;
                let _ = write!(out, "\"{name}\"");
            }
        }
        out.push_str("]}");
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Second {
    frames: u32,
    meshes: u32,
    packets: u32,
    draw_calls: u32,
}

#[derive(Clone, Copy)]
struct Spike {
    at: f32,
    total: f32,
    median: f32,
    cause: usize,
    stages: [f32; STAGES],
    context: Context,
    second: Second,
    gpu_frame: u64,
    gpu: Option<GpuFrame>,
    waited: u32,
}

struct Minute {
    at: f32,
    seconds: u32,
    frames: u32,
    median: f32,
    worst: f32,
    stage_mean: [f32; STAGES],
    meshes: u32,
    packets: u32,
    entities_max: u32,
    draw_calls_max: u32,
    packet_types: Vec<(String, u32)>,
    context: Context,
    gpu: Option<GpuMean>,
}

enum Message {
    Spike(Box<Spike>),
    Minute(Box<Minute>),
    Summary(Summary),
}

fn write_stages(out: &mut String, stages: &[f32; STAGES]) {
    out.push('{');
    let mut first = true;
    for (index, &ms) in stages.iter().enumerate() {
        if ms <= 0.0 {
            continue;
        }
        if !first {
            out.push(',');
        }
        first = false;
        let _ = write!(out, "\"{}\":{ms:.2}", stage_name(index));
    }
    out.push('}');
}

impl Spike {
    fn write_json(&self, out: &mut String) {
        let _ = write!(
            out,
            "{{\"kind\":\"spike\",\"t\":{:.1},\"ms\":{:.2},\"median_ms\":{:.2},\"cause\":\"{}\",\"top\":[",
            self.at,
            self.total,
            self.median,
            stage_name(self.cause),
        );
        let mut first = true;
        for (index, ms) in top_stages(&self.stages) {
            if ms <= 0.0 {
                continue;
            }
            if !first {
                out.push(',');
            }
            first = false;
            let _ = write!(out, "[\"{}\",{ms:.2}]", stage_name(index));
        }
        out.push_str("],\"stages\":");
        write_stages(out, &self.stages);
        out.push_str(",\"ctx\":");
        self.context.write_json(out);
        let _ = write!(
            out,
            ",\"sec\":{{\"frames\":{},\"meshes\":{},\"packets\":{},\"draw_calls\":{}}}",
            self.second.frames, self.second.meshes, self.second.packets, self.second.draw_calls,
        );
        if let Some(gpu) = &self.gpu {
            let _ = write!(out, ",\"gpu_ms\":{:.3},\"gpu_passes\":", gpu.total_ms);
            write_passes(out, &gpu.passes);
        }
        out.push('}');
    }
}

impl Minute {
    fn write_json(&self, out: &mut String) {
        let _ = write!(
            out,
            "{{\"kind\":\"minute\",\"t\":{:.1},\"seconds\":{},\"frames\":{},\"median_ms\":{:.2},\"worst_ms\":{:.2},\"stage_mean\":",
            self.at, self.seconds, self.frames, self.median, self.worst,
        );
        write_stages(out, &self.stage_mean);
        let _ = write!(
            out,
            ",\"meshes\":{},\"packets\":{},\"entities_max\":{},\"draw_calls_max\":{},\"packet_types\":{{",
            self.meshes, self.packets, self.entities_max, self.draw_calls_max,
        );
        for (index, (name, count)) in self.packet_types.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let _ = write!(out, "\"{name}\":{count}");
        }
        out.push_str("},\"ctx\":");
        self.context.write_json(out);
        if let Some(gpu) = &self.gpu {
            let _ = write!(
                out,
                ",\"gpu_frames\":{},\"gpu_ms\":{:.3},\"gpu_pass_mean\":",
                gpu.frames, gpu.total_ms
            );
            write_passes(out, &gpu.passes);
        }
        out.push('}');
    }
}

#[derive(Default)]
struct NameWriter {
    name: String,
}

impl fmt::Write for NameWriter {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for c in text.chars() {
            if !(c.is_ascii_alphanumeric() || c == '_') || self.name.len() >= 48 {
                return Err(fmt::Error);
            }
            self.name.push(c);
        }
        Ok(())
    }
}

pub struct PacketCounter {
    enabled: bool,
    index: FxHashMap<Discriminant<ServerEvent>, usize>,
    names: Vec<String>,
    counts: Vec<u32>,
}

impl Default for PacketCounter {
    fn default() -> Self {
        Self {
            enabled: false,
            index: FxHashMap::with_capacity_and_hasher(PACKET_TYPES, Default::default()),
            names: Vec::with_capacity(PACKET_TYPES),
            counts: Vec::with_capacity(PACKET_TYPES),
        }
    }
}

impl PacketCounter {
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn count(&mut self, event: &ServerEvent) {
        if !self.enabled {
            return;
        }
        let key = discriminant(event);
        let slot = match self.index.get(&key) {
            Some(&slot) => slot,
            None => self.add(key, event),
        };
        if let Some(count) = self.counts.get_mut(slot) {
            *count = count.saturating_add(1);
        }
    }

    fn add(&mut self, key: Discriminant<ServerEvent>, event: &ServerEvent) -> usize {
        let mut writer = NameWriter::default();
        let _ = write!(writer, "{event:?}");
        let slot = self.names.len();
        self.names.push(writer.name);
        self.counts.push(0);
        self.index.insert(key, slot);
        slot
    }

    fn drain_into(&mut self, totals: &mut FxHashMap<String, u32>) -> u32 {
        let mut all = 0u32;
        for (name, count) in self.names.iter().zip(self.counts.iter_mut()) {
            if *count == 0 {
                continue;
            }
            all = all.saturating_add(*count);
            match totals.get_mut(name.as_str()) {
                Some(total) => *total = total.saturating_add(*count),
                None => {
                    totals.insert(name.clone(), *count);
                }
            }
            *count = 0;
        }
        all
    }
}

fn top_packets(totals: &FxHashMap<String, u32>) -> Vec<(String, u32)> {
    let mut rows: Vec<(String, u32)> = totals
        .iter()
        .map(|(name, &count)| (name.clone(), count))
        .collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(MINUTE_PACKET_TYPES);
    rows
}

pub struct Recorder {
    sender: Option<SyncSender<Message>>,
    worker: Option<JoinHandle<()>>,
    started: Instant,
    begun: Option<Instant>,
    last_end: Option<Instant>,
    stages: [f32; STAGES],
    ring: Vec<f32>,
    scratch: Vec<f32>,
    head: usize,
    filled: usize,
    median: f32,
    hist: Histogram,
    spikes: u64,
    causes: [u32; CAUSES],
    spike_budget: u32,
    context: Context,
    players: u32,
    draw_calls: u32,
    second_at: Instant,
    second: Second,
    minute_at: Instant,
    minute_seconds: u32,
    minute_frames: u32,
    minute_worst: f32,
    minute_stages: [f64; STAGES],
    minute_meshes: u32,
    minute_packets: u32,
    minute_entities_max: u32,
    minute_draw_calls_max: u32,
    packet_totals: FxHashMap<String, u32>,
    gpu_timed: bool,
    gpu_frame: u64,
    pending: Vec<Spike>,
    minute_gpu_frames: u32,
    minute_gpu_total: f64,
    minute_gpu: [f64; PASSES],
}

impl Recorder {
    pub fn start(dir: PathBuf, now: Instant, gpu: GpuInfo) -> Option<Self> {
        let stamp = jiff::Zoned::now().strftime("%Y-%m-%d-%H%M%S").to_string();
        let path = dir.join(format!("{stamp}.jsonl"));
        let (sender, receiver) = sync_channel(QUEUE);
        let gpu_timed = gpu.timed;
        let worker = std::thread::Builder::new()
            .name("mako-perf".into())
            .spawn(move || run_writer(&path, &receiver, &gpu))
            .map_err(|error| log::warn!("cannot start the performance recording: {error}"))
            .ok()?;
        Some(Self {
            sender: Some(sender),
            worker: Some(worker),
            started: now,
            begun: None,
            last_end: None,
            stages: [0.0; STAGES],
            ring: vec![0.0; RING],
            scratch: vec![0.0; RING],
            head: 0,
            filled: 0,
            median: 0.0,
            hist: Histogram::default(),
            spikes: 0,
            causes: [0; CAUSES],
            spike_budget: SPIKE_LINES_PER_SECOND,
            context: Context::default(),
            players: 0,
            draw_calls: 0,
            second_at: now,
            second: Second::default(),
            minute_at: now,
            minute_seconds: 0,
            minute_frames: 0,
            minute_worst: 0.0,
            minute_stages: [0.0; STAGES],
            minute_meshes: 0,
            minute_packets: 0,
            minute_entities_max: 0,
            minute_draw_calls_max: 0,
            packet_totals: FxHashMap::with_capacity_and_hasher(PACKET_TYPES, Default::default()),
            gpu_timed,
            gpu_frame: 0,
            pending: Vec::with_capacity(PENDING_SPIKES),
            minute_gpu_frames: 0,
            minute_gpu_total: 0.0,
            minute_gpu: [0.0; PASSES],
        })
    }

    pub fn set_gpu_frame(&mut self, frame: u64) {
        self.gpu_frame = frame;
    }

    pub fn gpu(&mut self, frame: &GpuFrame) {
        for spike in &mut self.pending {
            if spike.gpu_frame == frame.frame {
                spike.gpu = Some(*frame);
            }
        }
        if !self.context.in_game || self.context.unfocused {
            return;
        }
        self.minute_gpu_frames = self.minute_gpu_frames.saturating_add(1);
        self.minute_gpu_total += f64::from(frame.total_ms);
        for (sum, &ms) in self.minute_gpu.iter_mut().zip(&frame.passes) {
            *sum += f64::from(ms);
        }
    }

    fn flush_spikes(&mut self, all: bool) {
        let mut index = 0;
        while index < self.pending.len() {
            let spike = &mut self.pending[index];
            spike.waited += 1;
            if all || spike.gpu.is_some() || spike.waited >= GPU_WAIT_FRAMES {
                let spike = self.pending.remove(index);
                self.send(Message::Spike(Box::new(spike)));
            } else {
                index += 1;
            }
        }
    }

    pub fn begin(&mut self, now: Instant) {
        if let Some(last) = self.begun.replace(now) {
            let total = now.saturating_duration_since(last).as_secs_f32() * 1000.0;
            if let Some(end) = self.last_end {
                self.stages[LOOP_GAP] = now.saturating_duration_since(end).as_secs_f32() * 1000.0;
            }
            self.finish_frame(now, total);
        }
        self.stages = [0.0; STAGES];
    }

    pub fn stage(&mut self, index: usize, spent: Duration) {
        if let Some(slot) = self.stages.get_mut(index) {
            *slot += spent.as_secs_f32() * 1000.0;
        }
    }

    pub fn network(&mut self, spent: Duration) {
        self.stage(NETWORK, spent);
    }

    pub fn set_slow(&mut self, players: u32, draw_calls: u32) {
        self.players = players;
        self.draw_calls = draw_calls;
    }

    pub fn end(
        &mut self,
        now: Instant,
        context: Context,
        meshes: u32,
        packets: Option<&mut PacketCounter>,
    ) -> bool {
        self.last_end = Some(now);
        self.context = Context {
            players: self.players,
            ..context
        };
        self.second.meshes = self.second.meshes.saturating_add(meshes);
        self.flush_spikes(false);
        if now.saturating_duration_since(self.second_at) < SECOND {
            return false;
        }
        self.second_at = now;
        self.second.packets =
            packets.map_or(0, |packets| packets.drain_into(&mut self.packet_totals));
        self.second.draw_calls = self.draw_calls;
        self.roll_second(now);
        true
    }

    fn roll_second(&mut self, now: Instant) {
        self.minute_seconds += 1;
        self.minute_meshes = self.minute_meshes.saturating_add(self.second.meshes);
        self.minute_packets = self.minute_packets.saturating_add(self.second.packets);
        self.minute_entities_max = self.minute_entities_max.max(self.context.entities);
        self.minute_draw_calls_max = self.minute_draw_calls_max.max(self.second.draw_calls);
        let sample = self.filled.min(self.scratch.len());
        self.scratch[..sample].copy_from_slice(&self.ring[..sample]);
        self.median = median(&mut self.scratch[..sample]);
        self.spike_budget = SPIKE_LINES_PER_SECOND;
        if now.saturating_duration_since(self.minute_at) >= MINUTE {
            self.send_minute(now);
        }
        self.second = Second::default();
    }

    fn send_minute(&mut self, now: Instant) {
        let frames = self.minute_frames.max(1);
        let mut stage_mean = [0.0f32; STAGES];
        for (mean, sum) in stage_mean.iter_mut().zip(&self.minute_stages) {
            *mean = (sum / f64::from(frames)) as f32;
        }
        let minute = Minute {
            at: now.saturating_duration_since(self.started).as_secs_f32(),
            seconds: self.minute_seconds,
            frames: self.minute_frames,
            median: self.median,
            worst: self.minute_worst,
            stage_mean,
            meshes: self.minute_meshes,
            packets: self.minute_packets,
            entities_max: self.minute_entities_max,
            draw_calls_max: self.minute_draw_calls_max,
            packet_types: top_packets(&self.packet_totals),
            context: self.context,
            gpu: self.gpu_mean(),
        };
        self.send(Message::Minute(Box::new(minute)));
        self.minute_at = now;
        self.minute_seconds = 0;
        self.minute_frames = 0;
        self.minute_worst = 0.0;
        self.minute_stages = [0.0; STAGES];
        self.minute_meshes = 0;
        self.minute_packets = 0;
        self.minute_entities_max = 0;
        self.minute_draw_calls_max = 0;
        self.packet_totals.clear();
        self.minute_gpu_frames = 0;
        self.minute_gpu_total = 0.0;
        self.minute_gpu = [0.0; PASSES];
    }

    fn gpu_mean(&self) -> Option<GpuMean> {
        if self.minute_gpu_frames == 0 {
            return None;
        }
        let frames = f64::from(self.minute_gpu_frames);
        Some(GpuMean {
            frames: self.minute_gpu_frames,
            total_ms: (self.minute_gpu_total / frames) as f32,
            passes: self.minute_gpu.map(|sum| (sum / frames) as f32),
        })
    }

    fn send(&self, message: Message) {
        if let Some(sender) = &self.sender
            && let Err(TrySendError::Disconnected(_)) = sender.try_send(message)
        {
            log::debug!("the performance writer stopped");
        }
    }

    fn finish_frame(&mut self, now: Instant, total: f32) {
        let context = self.context;
        if !context.in_game || context.unfocused {
            return;
        }
        let mut stages = self.stages;
        stages[0] = (stages[0] - stages[NETWORK]).max(0.0);
        self.hist.add(total);
        self.second.frames = self.second.frames.saturating_add(1);
        self.minute_frames = self.minute_frames.saturating_add(1);
        self.minute_worst = self.minute_worst.max(total);
        for (sum, &ms) in self.minute_stages.iter_mut().zip(&stages) {
            *sum += f64::from(ms);
        }
        if self.filled >= MIN_FRAMES && is_spike(total, self.median) {
            self.spikes += 1;
            let cause = cause(total, &stages);
            if let Some(count) = self.causes.get_mut(cause) {
                *count = count.saturating_add(1);
            }
            if self.spike_budget > 0 {
                self.spike_budget -= 1;
                let spike = Spike {
                    at: now.saturating_duration_since(self.started).as_secs_f32(),
                    total,
                    median: self.median,
                    cause,
                    stages,
                    context,
                    second: self.second,
                    gpu_frame: self.gpu_frame,
                    gpu: None,
                    waited: 0,
                };
                if self.gpu_timed && self.pending.len() < PENDING_SPIKES {
                    self.pending.push(spike);
                } else {
                    self.send(Message::Spike(Box::new(spike)));
                }
            }
        }
        if let Some(slot) = self.ring.get_mut(self.head) {
            *slot = total;
        }
        self.head = (self.head + 1) % RING;
        self.filled = (self.filled + 1).min(RING);
    }

    fn summary(&self, now: Instant) -> Summary {
        let seconds = now.saturating_duration_since(self.started).as_secs_f64();
        Summary::build(&self.hist, seconds, self.spikes, self.causes)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.flush_spikes(true);
        let summary = self.summary(Instant::now());
        if let Some(sender) = self.sender.take() {
            let _ = sender.send(Message::Summary(summary));
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn run_writer(path: &Path, receiver: &Receiver<Message>, gpu: &GpuInfo) {
    let opened = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| File::create(path));
    let file = match opened {
        Ok(file) => file,
        Err(error) => {
            log::warn!(
                "cannot write the performance file {}: {error}",
                path.display()
            );
            for _ in receiver {}
            return;
        }
    };
    log::info!("performance recording to {}", path.display());
    let mut out = BufWriter::new(file);
    let mut line = String::with_capacity(2048);
    let mut written = 0u64;
    write_start(&mut line, gpu);
    line.push('\n');
    let _ = out.write_all(line.as_bytes());
    written += line.len() as u64;
    for message in receiver {
        line.clear();
        let is_summary = matches!(message, Message::Summary(_));
        match message {
            Message::Spike(spike) => spike.write_json(&mut line),
            Message::Minute(minute) => minute.write_json(&mut line),
            Message::Summary(summary) => summary.write_json(&mut line),
        }
        line.push('\n');
        if written + line.len() as u64 > MAX_FILE_BYTES && !is_summary {
            continue;
        }
        if out.write_all(line.as_bytes()).is_err() {
            for _ in receiver {}
            return;
        }
        written += line.len() as u64;
        let _ = out.flush();
    }
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    use mako_render::gpu_timing::Section;

    use super::*;

    #[test]
    fn median_picks_the_middle_value() {
        assert_eq!(median(&mut []), 0.0);
        assert_eq!(median(&mut [5.0]), 5.0);
        assert_eq!(median(&mut [9.0, 1.0, 5.0]), 5.0);
        assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), 3.0);
    }

    #[test]
    fn a_frame_is_a_spike_only_above_twice_the_median() {
        assert!(!is_spike(10.0, 0.0));
        assert!(!is_spike(20.0, 10.0));
        assert!(is_spike(20.1, 10.0));
        assert!(!is_spike(5.0, 10.0));
    }

    #[test]
    fn top_stages_are_sorted_and_skip_empty_ones() {
        let mut stages = [0.0; STAGES];
        stages[3] = 4.0;
        stages[7] = 9.0;
        stages[1] = 1.5;
        stages[5] = 0.5;
        let top = top_stages(&stages);
        assert_eq!(top, [(7, 9.0), (3, 4.0), (1, 1.5)]);
        let none = top_stages(&[0.0; STAGES]);
        assert!(none.iter().all(|&(_, ms)| ms == 0.0));
    }

    #[test]
    fn the_cause_is_the_biggest_stage_or_unmeasured() {
        let mut stages = [0.0; STAGES];
        stages[3] = 30.0;
        stages[4] = 2.0;
        assert_eq!(cause(40.0, &stages), 3);
        assert_eq!(cause(200.0, &stages), UNMEASURED);
        assert_eq!(cause(10.0, &[0.0; STAGES]), UNMEASURED);
    }

    #[test]
    fn stage_names_cover_every_stage() {
        assert_eq!(stage_name(0), "game tick");
        assert_eq!(stage_name(NETWORK), "network");
        assert_eq!(stage_name(UNMEASURED), "unmeasured");
        assert_eq!(stage_name(LOOP_GAP), "between frames");
        assert!((0..CAUSES).all(|index| stage_name(index) != "unknown"));
    }

    #[test]
    fn the_histogram_finds_quantiles_and_lows() {
        let mut hist = Histogram::default();
        for _ in 0..990 {
            hist.add(10.0);
        }
        for _ in 0..10 {
            hist.add(50.0);
        }
        assert_eq!(hist.total(), 1000);
        assert!((hist.quantile_ms(0.5) - 10.0).abs() < 0.2);
        assert!((hist.quantile_ms(0.995) - 50.0).abs() < 0.2);
        assert!((hist.low_fps(0.01) - 20.0).abs() < 0.2);
        assert!((hist.low_fps(0.001) - 20.0).abs() < 0.2);
        assert!((hist.mean_ms() - 10.4).abs() < 0.001);
        assert_eq!(hist.max_ms(), 50.0);
    }

    #[test]
    fn frames_over_the_last_bucket_keep_their_real_time() {
        let mut hist = Histogram::default();
        hist.add(1000.0);
        hist.add(3000.0);
        assert!((hist.quantile_ms(1.0) - 2000.0).abs() < 0.001);
        assert!((hist.low_fps(1.0) - 0.5).abs() < 0.001);
    }

    #[test]
    fn an_empty_histogram_gives_zeros() {
        let hist = Histogram::default();
        assert_eq!(hist.quantile_ms(0.5), 0.0);
        assert_eq!(hist.low_fps(0.01), 0.0);
        assert_eq!(hist.mean_ms(), 0.0);
        let summary = Summary::build(&hist, 0.0, 0, [0; CAUSES]);
        assert_eq!(summary.frames, 0);
        assert_eq!(summary.average_fps, 0.0);
    }

    #[test]
    fn the_summary_counts_frames_and_spike_causes() {
        let mut hist = Histogram::default();
        for _ in 0..100 {
            hist.add(8.0);
        }
        let mut causes = [0u32; CAUSES];
        causes[3] = 2;
        causes[UNMEASURED] = 1;
        let summary = Summary::build(&hist, 12.5, 3, causes);
        assert_eq!(summary.frames, 100);
        assert_eq!(summary.spikes, 3);
        assert!((summary.average_fps - 125.0).abs() < 0.01);
        assert!((summary.median_ms - 8.0).abs() < 0.2);
        let mut text = String::new();
        summary.write_json(&mut text);
        assert!(text.contains("\"kind\":\"summary\""));
        assert!(text.contains("\"frames\":100"));
        assert!(text.contains("\"build: mesh\":2"));
        assert!(text.contains("\"unmeasured\":1"));
    }

    #[test]
    fn a_spike_line_names_the_top_stages_and_what_was_happening() {
        let mut stages = [0.0; STAGES];
        stages[3] = 30.0;
        stages[5] = 4.0;
        let spike = Spike {
            at: 12.0,
            total: 40.0,
            median: 8.0,
            cause: cause(40.0, &stages),
            stages,
            context: Context {
                in_game: true,
                entities: 120,
                players: 40,
                fullscreen: 1,
                vsync: true,
                ..Context::default()
            },
            second: Second {
                frames: 100,
                meshes: 7,
                packets: 900,
                draw_calls: 300,
            },
            gpu_frame: 0,
            gpu: None,
            waited: 0,
        };
        let mut text = String::new();
        spike.write_json(&mut text);
        assert!(text.starts_with("{\"kind\":\"spike\""));
        assert!(text.contains("\"cause\":\"build: mesh\""));
        assert!(text.contains("\"top\":[[\"build: mesh\",30.00],[\"uploads\",4.00]]"));
        assert!(text.contains("\"players\":40"));
        assert!(text.contains("\"fullscreen\":\"borderless\""));
        assert!(text.contains("\"draw_calls\":300"));
        assert!(!text.contains("server"));
    }

    #[test]
    fn the_recorder_counts_spikes_from_the_window_median() {
        let dir = tempfile::tempdir().expect("temp dir");
        let t0 = Instant::now();
        let mut recorder =
            Recorder::start(dir.path().to_path_buf(), t0, GpuInfo::default()).expect("recorder");
        let mut packets = PacketCounter::default();
        let context = Context {
            in_game: true,
            ..Context::default()
        };
        let mut at = t0;
        let mut frame = |recorder: &mut Recorder, ms: u64| {
            recorder.begin(at);
            recorder.stage(3, Duration::from_millis(ms));
            at += Duration::from_millis(ms);
            recorder.end(at, context, 0, Some(&mut packets));
        };
        for _ in 0..400 {
            frame(&mut recorder, 8);
        }
        for _ in 0..3 {
            frame(&mut recorder, 40);
            for _ in 0..5 {
                frame(&mut recorder, 8);
            }
        }
        recorder.begin(at);
        assert_eq!(recorder.spikes, 3);
        assert_eq!(recorder.causes[3], 3);
        assert!(recorder.hist.total() > 400);
        let summary = recorder.summary(at);
        assert_eq!(summary.spikes, 3);
        drop(recorder);
        let file = std::fs::read_dir(dir.path())
            .expect("dir")
            .next()
            .expect("file")
            .expect("entry")
            .path();
        let text = std::fs::read_to_string(file).expect("read");
        assert!(text.lines().next().is_some_and(|l| l.contains("\"start\"")));
        assert!(
            text.lines()
                .last()
                .is_some_and(|l| l.contains("\"summary\""))
        );
        assert_eq!(text.matches("\"kind\":\"spike\"").count(), 3);
    }

    #[test]
    fn frames_outside_a_world_or_without_focus_are_ignored() {
        let dir = tempfile::tempdir().expect("temp dir");
        let t0 = Instant::now();
        let mut recorder =
            Recorder::start(dir.path().to_path_buf(), t0, GpuInfo::default()).expect("recorder");
        let mut packets = PacketCounter::default();
        let mut at = t0;
        for context in [
            Context::default(),
            Context {
                in_game: true,
                unfocused: true,
                ..Context::default()
            },
        ] {
            for _ in 0..10 {
                recorder.begin(at);
                at += Duration::from_millis(8);
                recorder.end(at, context, 0, Some(&mut packets));
            }
        }
        recorder.begin(at);
        assert_eq!(recorder.hist.total(), 0);
    }

    fn passes_with(section: Section, ms: f32) -> [f32; PASSES] {
        let mut passes = [0.0; PASSES];
        passes[section as usize] = ms;
        passes
    }

    fn json(text: &str) -> serde_json::Value {
        serde_json::from_str(text).expect("valid json")
    }

    #[test]
    fn the_start_line_names_the_gpu_and_its_passes() {
        let gpu = GpuInfo {
            adapter: "AMD \"Radeon\" \\ RX".into(),
            backend: "Dx12".into(),
            device_type: "DiscreteGpu".into(),
            driver: "24.1\n".into(),
            present_mode: "Immediate".into(),
            timing: "per section",
            timed: true,
        };
        let mut text = String::new();
        write_start(&mut text, &gpu);
        let start = json(&text);
        assert_eq!(start["kind"], "start");
        assert_eq!(start["gpu"]["adapter"], "AMD \"Radeon\" \\ RX");
        assert_eq!(start["gpu"]["driver"], "24.1\n");
        assert_eq!(start["gpu"]["backend"], "Dx12");
        assert_eq!(start["gpu"]["present_mode"], "Immediate");
        assert_eq!(start["gpu"]["timing"], "per section");
        assert_eq!(start["gpu_passes"][0], "gpu culling");
        assert_eq!(start["gpu_passes"].as_array().map(Vec::len), Some(PASSES));
        assert_eq!(start["stages"][0], "game tick");

        let untimed = GpuInfo {
            timing: "unsupported",
            ..GpuInfo::default()
        };
        text.clear();
        write_start(&mut text, &untimed);
        let start = json(&text);
        assert_eq!(start["gpu"]["timing"], "unsupported");
        assert!(start.get("gpu_passes").is_none());
    }

    #[test]
    fn spike_and_minute_lines_carry_gpu_pass_times() {
        let spike = Spike {
            at: 3.0,
            total: 20.0,
            median: 2.0,
            cause: UNMEASURED,
            stages: [0.0; STAGES],
            context: Context::default(),
            second: Second::default(),
            gpu_frame: 7,
            gpu: Some(GpuFrame {
                frame: 7,
                total_ms: 1.25,
                passes: passes_with(Section::TerrainOpaque, 0.75),
            }),
            waited: 0,
        };
        let mut text = String::new();
        spike.write_json(&mut text);
        let line = json(&text);
        assert_eq!(line["gpu_ms"], 1.25);
        assert_eq!(line["gpu_passes"]["terrain opaque"], 0.75);
        assert_eq!(line["gpu_passes"].as_object().map(|m| m.len()), Some(1));
        assert_eq!(line["sec"]["draw_calls"], 0);

        let minute = Minute {
            at: 60.0,
            seconds: 60,
            frames: 600,
            median: 2.0,
            worst: 9.0,
            stage_mean: [0.0; STAGES],
            meshes: 0,
            packets: 0,
            entities_max: 0,
            draw_calls_max: 0,
            packet_types: Vec::new(),
            context: Context::default(),
            gpu: Some(GpuMean {
                frames: 590,
                total_ms: 1.5,
                passes: passes_with(Section::Translucent, 0.5),
            }),
        };
        text.clear();
        minute.write_json(&mut text);
        let line = json(&text);
        assert_eq!(line["gpu_frames"], 590);
        assert_eq!(line["gpu_ms"], 1.5);
        assert_eq!(line["gpu_pass_mean"]["translucent"], 0.5);

        let plain = Minute {
            gpu: None,
            ..minute
        };
        text.clear();
        plain.write_json(&mut text);
        let line = json(&text);
        assert!(line.get("gpu_pass_mean").is_none());
        assert!(line.get("gpu_ms").is_none());
    }

    #[test]
    fn spikes_wait_for_their_gpu_frame_and_minutes_average_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let t0 = Instant::now();
        let gpu = GpuInfo {
            timed: true,
            ..GpuInfo::default()
        };
        let mut recorder = Recorder::start(dir.path().to_path_buf(), t0, gpu).expect("recorder");
        let mut packets = PacketCounter::default();
        let context = Context {
            in_game: true,
            ..Context::default()
        };
        let mut at = t0;
        let mut id = 0u64;
        let mut frame = |recorder: &mut Recorder, ms: u64| {
            id += 1;
            recorder.begin(at);
            recorder.stage(3, Duration::from_millis(ms));
            recorder.set_gpu_frame(id);
            at += Duration::from_millis(ms);
            recorder.end(at, context, 0, Some(&mut packets));
            id
        };
        for _ in 0..400 {
            frame(&mut recorder, 8);
        }
        let slow = frame(&mut recorder, 40);
        frame(&mut recorder, 8);
        assert_eq!(recorder.pending.len(), 1);
        recorder.gpu(&GpuFrame {
            frame: slow,
            total_ms: 6.5,
            passes: passes_with(Section::Translucent, 4.0),
        });
        frame(&mut recorder, 8);
        assert!(recorder.pending.is_empty());
        frame(&mut recorder, 40);
        for _ in 0..=GPU_WAIT_FRAMES {
            frame(&mut recorder, 8);
        }
        assert!(recorder.pending.is_empty());
        assert_eq!(recorder.minute_gpu_frames, 1);
        let mean = recorder.gpu_mean().expect("gpu mean");
        assert_eq!(mean.total_ms, 6.5);
        assert_eq!(mean.passes[Section::Translucent as usize], 4.0);
        drop(recorder);
        let file = std::fs::read_dir(dir.path())
            .expect("dir")
            .next()
            .expect("file")
            .expect("entry")
            .path();
        let text = std::fs::read_to_string(file).expect("read");
        let spikes: Vec<serde_json::Value> = text
            .lines()
            .filter(|line| line.contains("\"kind\":\"spike\""))
            .map(json)
            .collect();
        assert_eq!(spikes.len(), 2);
        assert_eq!(spikes[0]["gpu_ms"], 6.5);
        assert_eq!(spikes[0]["gpu_passes"]["translucent"], 4.0);
        assert!(spikes[1].get("gpu_passes").is_none());
    }
}
