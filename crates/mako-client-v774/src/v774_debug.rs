//! The F3 debug screen of the 1.21.11 client: a gray translucent line
//! background behind each line, the player state on the left and the block
//! under the crosshair on the right.

use mako_render::{Ui, Weight, rgb, rgba};
use winit::keyboard::KeyCode;

use crate::keybinds::Bind;
use crate::v774_settings::{BindCategory, ModernBind, ModernOptions};

const TEXT_SIZE: f32 = 8.0;
const MARGIN: f32 = 2.0;
const TEXT_COLOR: u32 = 0xdddddd;
const BACKGROUND: u32 = 0x505050;
const BACKGROUND_ALPHA: f32 = 0.56;
pub const VERSION: &str = "Minecraft 1.21.11 (Mako Client)";
pub const BIOME_REGISTRY: &str = "minecraft:worldgen/biome";

/// The block under the crosshair as the debug screen lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub block: [i32; 3],
    pub state_name: String,
}

pub struct Snapshot {
    pub fps: u32,
    /// The frame limit; `None` for unlimited.
    pub fps_limit: Option<u32>,
    pub vsync: bool,
    /// `off`, `fast` or `fancy`.
    pub clouds: &'static str,
    pub biome_blend: u8,
    /// Resident memory and total memory of the machine, in MB, when known.
    pub memory: Option<(u64, u64)>,
    pub dimension: String,
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub target: Option<Target>,
    /// The graphics adapter and the window, for the right column.
    pub gpu: Option<GpuInfo>,
    /// The integrated server's average tick time in ms and the packets per second the client sent
    /// and received; `None` when the game is not on its own server.
    pub server: Option<(f32, (u32, u32))>,
    /// Window pixels per GUI pixel.
    pub gui_scale: f32,
    /// `<cores>x <model>` of the processor, when known.
    pub cpu: Option<String>,
}

/// What the right column says about the graphics adapter.
pub struct GpuInfo {
    pub display: (u32, u32),
    /// The adapter's vendor, as the Display line names it.
    pub vendor: String,
    /// The adapter's name, with its driver in parentheses when it has one.
    pub name: String,
    /// The graphics API and its driver, as the OpenGL line gives them.
    pub api: String,
}

/// The processor line of this machine, read once (`<cores>x <model name>`).
pub fn read_cpu() -> Option<String> {
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    let name = info
        .lines()
        .find_map(|l| l.strip_prefix("model name"))?
        .split_once(':')?
        .1
        .trim()
        .to_string();
    let cores = info.lines().filter(|l| l.starts_with("processor")).count();
    Some(format!("{cores}x {name}"))
}

#[derive(Debug, Default, PartialEq)]
pub struct Lines {
    pub left: Vec<String>,
    pub right: Vec<(String, u32)>,
}

/// Name of the horizontal direction a yaw faces, with the axis it points
/// along (yaw 0 faces south, positive Z).
pub fn facing(yaw: f32) -> &'static str {
    match ((yaw.rem_euclid(360.0) + 45.0) / 90.0) as i32 % 4 {
        0 => "south (Towards positive Z)",
        1 => "west (Towards negative X)",
        2 => "north (Towards negative Z)",
        _ => "east (Towards positive X)",
    }
}

fn wrapped(degrees: f32) -> f32 {
    let wrapped = degrees.rem_euclid(360.0);
    if wrapped >= 180.0 {
        wrapped - 360.0
    } else {
        wrapped
    }
}

/// `Chunk: <chunk x> <section> <chunk z> [<x> <z> in r.<rx>.<rz>.mca]`, the position's chunk and the
/// region file that holds it (real 1.21.11 frame, oracle run 50525203301).
pub fn chunk_line(block: [i32; 3]) -> String {
    let [x, y, z] = block;
    let (cx, cz) = (x.div_euclid(16), z.div_euclid(16));
    format!(
        "Chunk: {} {} {} [{} {} in r.{}.{}.mca]",
        cx,
        y.div_euclid(16),
        cz,
        cx.rem_euclid(32),
        cz.rem_euclid(32),
        cx.div_euclid(32),
        cz.div_euclid(32)
    )
}

/// `Section-relative: 00 04 00`, the position inside its 16 block section, two digits each.
pub fn section_line(block: [i32; 3]) -> String {
    let [x, y, z] = block.map(|v| v.rem_euclid(16));
    format!("Section-relative: {x:02} {y:02} {z:02}")
}

/// Splits `minecraft:oak_stairs[facing=east,half=bottom]` into the block name
/// and its property pairs.
pub fn split_state(name: &str) -> (&str, Vec<(&str, &str)>) {
    let Some((block, rest)) = name.split_once('[') else {
        return (name, Vec::new());
    };
    let pairs = rest
        .trim_end_matches(']')
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .collect();
    (block, pairs)
}

pub fn build(snapshot: &Snapshot) -> Lines {
    let [x, y, z] = snapshot.position;
    let block = [x, y, z].map(|v| v.floor() as i32);
    let limit = snapshot
        .fps_limit
        .map_or_else(|| "inf".to_string(), |limit| limit.to_string());
    let mut left = vec![
        format!(
            "{} fps T: {limit}{}",
            snapshot.fps,
            if snapshot.vsync { " vsync" } else { "" }
        ),
        String::new(),
        format!(" {}-clouds B: {}", snapshot.clouds, snapshot.biome_blend),
        // Row 3 is the real client's `Filtering:` line; there is no such filtering mode here.
        String::new(),
        String::new(),
    ];
    // Row 5 memory; rows 6 and 7 are the JVM's allocation rate and allocated lines, which have no
    // equivalent in a Rust process, so they stay empty and keep the rows below where the real
    // client has them.
    left.push(snapshot.memory.map_or_else(String::new, |(used, total)| {
        format!("Mem: {}% {used}/{total}MB", used * 100 / total.max(1))
    }));
    left.extend([String::new(), String::new(), String::new()]);
    left.extend([
        format!("XYZ: {x:.3} / {y:.5} / {z:.3}"),
        format!("Block: {} {} {}", block[0], block[1], block[2]),
        chunk_line(block),
        format!(
            "Facing: {} ({:.1} / {:.1})",
            facing(snapshot.yaw),
            wrapped(snapshot.yaw),
            snapshot.pitch
        ),
        format!("{} FC: 0", snapshot.dimension),
        section_line(block),
        String::new(),
        String::new(),
        "Debug charts: [F3+1] Profiler hidden; [F3+2] FPS + TPS hidden; [F3+3] Ping hidden"
            .to_string(),
        "To edit: press [F3+F6]".to_string(),
    ]);
    let mut right = vec![(VERSION.to_string(), TEXT_COLOR)];
    // Rows: 1 blank, 2 the server, 3 blank, 4 the runtime line the real client fills with its Java
    // version (left out here: there is no Java), then CPU on row 5.
    if snapshot.cpu.is_some() || snapshot.gpu.is_some() || snapshot.server.is_some() {
        right.push((String::new(), TEXT_COLOR));
        right.push((
            snapshot.server.map_or_else(String::new, |(ms, (tx, rx))| {
                format!("Integrated server @ {ms:.1}/50.0 ms, {tx} tx, {rx} rx")
            }),
            TEXT_COLOR,
        ));
        right.push((String::new(), TEXT_COLOR));
        right.push((String::new(), TEXT_COLOR));
    }
    if let Some(cpu) = &snapshot.cpu {
        right.push((format!("CPU: {cpu}"), TEXT_COLOR));
    }
    if let Some(gpu) = &snapshot.gpu {
        right.push((
            format!(
                "Display: {}x{} ({})",
                gpu.display.0, gpu.display.1, gpu.vendor
            ),
            TEXT_COLOR,
        ));
        right.push((gpu.name.clone(), TEXT_COLOR));
        right.push((gpu.api.clone(), TEXT_COLOR));
    }
    // The real default debug screen lists no targeted block, even with a block under the
    // crosshair (oracle run 50528887089, scenario `11_debug_target`); the snapshot keeps it.
    Lines { left, right }
}

/// Frames per second over the last full second.
#[derive(Debug, Default)]
pub struct FpsCounter {
    frames: u32,
    elapsed: f32,
    shown: u32,
    /// Resident and total memory in MB, read once a second.
    memory: Option<(u64, u64)>,
    /// Packets sent and received since the second began, and over the last full second.
    tx: std::cell::Cell<u32>,
    rx: std::cell::Cell<u32>,
    tx_shown: u32,
    rx_shown: u32,
}

/// This process's resident memory and the machine's total, in MB (Linux; `None` elsewhere).
fn read_memory() -> Option<(u64, u64)> {
    let pages: u64 = std::fs::read_to_string("/proc/self/statm")
        .ok()?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    let total_kb: u64 = std::fs::read_to_string("/proc/meminfo")
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some((pages * 4096 / (1024 * 1024), total_kb / 1024))
}

impl FpsCounter {
    pub fn advance(&mut self, dt: f32) {
        self.frames += 1;
        self.elapsed += dt;
        if self.elapsed >= 1.0 {
            self.shown = (self.frames as f32 / self.elapsed).round() as u32;
            self.frames = 0;
            self.elapsed = 0.0;
            self.memory = read_memory();
            self.tx_shown = self.tx.take();
            self.rx_shown = self.rx.take();
        }
    }

    pub fn fps(&self) -> u32 {
        self.shown
    }

    pub fn memory(&self) -> Option<(u64, u64)> {
        self.memory
    }

    pub fn count_tx(&self) {
        self.tx.set(self.tx.get() + 1);
    }

    pub fn count_rx(&self) {
        self.rx.set(self.rx.get() + 1);
    }

    /// Packets sent and received per second.
    pub fn packets(&self) -> (u32, u32) {
        (self.tx_shown, self.rx_shown)
    }
}

/// F3 state: a tap of the Toggle Overlay key shows the screen, a combo with another debug key
/// does not. Both keys are binds (`key.debug.overlay`, `key.debug.modifier`, F3 by default), and
/// every bound debug key is a combo key while the modifier is held.
#[derive(Debug, Default)]
pub struct DebugScreen {
    shown: bool,
    /// The modifier key is held.
    modifier_down: bool,
    /// The overlay key is held.
    overlay_down: bool,
    combo: bool,
    action: Option<DebugAction>,
    /// F3+B and F3+G, which stay on with the screen closed.
    pub hitboxes: bool,
    pub chunk_borders: bool,
    pub frames: FpsCounter,
}

/// What a key pressed with the debug modifier asks the game to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugAction {
    ReloadChunks,
    Hitboxes,
    ClearChat,
    CopyLocation,
    ChunkBorders,
    AdvancedTooltips,
    CopyData,
    Spectate,
    FocusPause,
    VersionInfo,
    ReloadPacks,
    Switcher,
}

/// Each action with the bind that starts it.
const ACTIONS: [(ModernBind, DebugAction); 12] = [
    (ModernBind::DebugGameMode, DebugAction::Switcher),
    (ModernBind::DebugReloadChunk, DebugAction::ReloadChunks),
    (ModernBind::DebugShowHitboxes, DebugAction::Hitboxes),
    (ModernBind::DebugClearChat, DebugAction::ClearChat),
    (ModernBind::DebugCopyLocation, DebugAction::CopyLocation),
    (ModernBind::DebugShowChunkBorders, DebugAction::ChunkBorders),
    (
        ModernBind::DebugAdvancedTooltips,
        DebugAction::AdvancedTooltips,
    ),
    (ModernBind::DebugCopyData, DebugAction::CopyData),
    (ModernBind::DebugSpectate, DebugAction::Spectate),
    (ModernBind::DebugFocusPause, DebugAction::FocusPause),
    (ModernBind::DebugDumpVersion, DebugAction::VersionInfo),
    (ModernBind::DebugReloadPacks, DebugAction::ReloadPacks),
];

fn action_for(code: KeyCode, binds: &ModernOptions) -> Option<DebugAction> {
    let key = Bind::Key(code);
    ACTIONS
        .iter()
        .find(|(bind, _)| binds.bind(*bind) == key)
        .map(|&(_, action)| action)
}

/// Keys that count as combo keys whatever the debug binds say: the vanilla F3 combo keys that
/// have no bind of their own.
fn fixed_combo_key(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::F1
            | KeyCode::F2
            | KeyCode::F5
            | KeyCode::F7
            | KeyCode::F8
            | KeyCode::F9
            | KeyCode::F10
            | KeyCode::F11
            | KeyCode::F12
    )
}

fn is_combo_key(code: KeyCode, binds: &ModernOptions) -> bool {
    let key = Bind::Key(code);
    fixed_combo_key(code)
        || ModernBind::ALL.iter().any(|&bind| {
            bind.category() == BindCategory::Debug
                && !matches!(bind, ModernBind::DebugOverlay | ModernBind::DebugModifier)
                && binds.bind(bind) == key
        })
}

impl DebugScreen {
    /// Flips the screen as a tap of the overlay key does.
    pub fn toggle(&mut self) {
        self.shown = !self.shown;
    }

    pub fn shown(&self) -> bool {
        self.shown
    }

    /// Feeds a key event. Returns true when the debug screen used the key, so
    /// the game must not act on it (the overlay and modifier keys and the keys of a combo).
    pub fn key(
        &mut self,
        code: KeyCode,
        pressed: bool,
        repeat: bool,
        binds: &ModernOptions,
    ) -> bool {
        let key = Bind::Key(code);
        let is_overlay = binds.bind(ModernBind::DebugOverlay) == key;
        let is_modifier = binds.bind(ModernBind::DebugModifier) == key;
        if is_overlay || is_modifier {
            if repeat {
                return true;
            }
            if pressed {
                self.combo = false;
                self.modifier_down |= is_modifier;
                self.overlay_down |= is_overlay;
            } else {
                if is_overlay && self.overlay_down && !self.combo {
                    self.shown = !self.shown;
                }
                if is_overlay {
                    self.overlay_down = false;
                }
                if is_modifier {
                    self.modifier_down = false;
                }
            }
            return true;
        }
        if self.modifier_down && pressed && is_combo_key(code, binds) {
            self.combo = true;
            if !repeat {
                self.action = action_for(code, binds);
            }
            return true;
        }
        false
    }

    pub fn take_action(&mut self) -> Option<DebugAction> {
        self.action.take()
    }

    pub fn release_keys(&mut self) {
        self.modifier_down = false;
        self.overlay_down = false;
        self.combo = false;
    }

    pub fn draw(&self, ui: &mut Ui, snapshot: &Snapshot) {
        draw_axes(ui, snapshot);
        let line_step = ui.line_height(TEXT_SIZE) + 1.0;
        let lines = build(snapshot);
        let (width, _) = ui.size();
        for (row, line) in lines.left.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let y = MARGIN + row as f32 * line_step;
            let text_width = ui.text_width(line, TEXT_SIZE, Weight::Regular);
            ui.rect(
                1.0,
                y - 1.0,
                text_width + 2.0,
                line_step,
                rgba(BACKGROUND, BACKGROUND_ALPHA),
                0.0,
            );
            ui.text(MARGIN, y, line, TEXT_SIZE, Weight::Regular, rgb(TEXT_COLOR));
        }
        for (row, (line, color)) in lines.right.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let y = MARGIN + row as f32 * line_step;
            let text_width = ui.text_width(line, TEXT_SIZE, Weight::Regular);
            let x = width - text_width - MARGIN;
            ui.rect(
                x - 1.0,
                y - 1.0,
                text_width + 2.0,
                line_step,
                rgba(BACKGROUND, BACKGROUND_ALPHA),
                0.0,
            );
            ui.text(x, y, line, TEXT_SIZE, Weight::Regular, rgb(*color));
        }
    }
}

/// The length of an axis of the crosshair gizmo across the view, in window pixels, measured on the
/// real client's frames (oracle run 50532798736, scenarios `10_gz_a` to `14_gz_e`).
const AXIS_REACH: f32 = 7.0;
/// Pixels from the centre that the gizmo can touch.
const GIZMO_HALF: usize = 10;
const GIZMO_SIDE: usize = GIZMO_HALF * 2;

/// The colour of each pixel around the window's centre, row by row from the top.
type Gizmo = [[Option<u32>; GIZMO_SIDE]; GIZMO_SIDE];

/// The three world axes as the camera sees them: X red, Y green, Z blue, each a 2 pixel line in a
/// 4 pixel black one. A line covers the pixels whose centre lies in the rectangle from the centre
/// to its tip, and is depth tested: its depth runs from 0 at the centre to how far the tip points
/// away, and at equal depth the colours win over the black.
fn gizmo(yaw: f32, pitch: f32) -> Gizmo {
    let (yaw, pitch) = (yaw.to_radians(), pitch.to_radians());
    let forward = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    // right = forward x up, camera up = right x forward.
    let right = [-forward[2], 0.0, forward[0]];
    let norm = (right[0] * right[0] + right[2] * right[2]).sqrt().max(1e-6);
    let right = [right[0] / norm, 0.0, right[2] / norm];
    let up = [
        right[1] * forward[2] - right[2] * forward[1],
        right[2] * forward[0] - right[0] * forward[2],
        right[0] * forward[1] - right[1] * forward[0],
    ];
    let axes = [
        ([1.0f32, 0.0, 0.0], 0xff0000),
        ([0.0, 1.0, 0.0], 0x00ff00),
        ([0.0, 0.0, 1.0], 0x7f7fff),
    ];
    let mut pixels: Gizmo = [[None; GIZMO_SIDE]; GIZMO_SIDE];
    let mut depths = [[f32::INFINITY; GIZMO_SIDE]; GIZMO_SIDE];
    for (width, outline) in [(4.0f32, true), (2.0, false)] {
        for (axis, color) in axes {
            let dot = |v: [f32; 3]| axis[0] * v[0] + axis[1] * v[1] + axis[2] * v[2];
            let (dx, dy) = (dot(right) * AXIS_REACH, -dot(up) * AXIS_REACH);
            let length = (dx * dx + dy * dy).sqrt();
            if length < 0.5 {
                continue;
            }
            let (ux, uy) = (dx / length, dy / length);
            let depth = dot(forward);
            for (row, (pixels, depths)) in pixels.iter_mut().zip(&mut depths).enumerate() {
                for (column, (pixel, nearest)) in pixels.iter_mut().zip(depths).enumerate() {
                    let x = column as f32 + 0.5 - GIZMO_HALF as f32;
                    let y = row as f32 + 0.5 - GIZMO_HALF as f32;
                    let along = x * ux + y * uy;
                    let across = y * ux - x * uy;
                    if along < -1e-3
                        || along > length + 1e-3
                        || across <= -width / 2.0
                        || across > width / 2.0
                    {
                        continue;
                    }
                    let z = depth * (along / length).clamp(0.0, 1.0);
                    if z <= *nearest + 5e-4 {
                        *nearest = z;
                        *pixel = Some(if outline { 0x000000 } else { color });
                    }
                }
            }
        }
    }
    pixels
}

fn draw_axes(ui: &mut Ui, snapshot: &Snapshot) {
    let (width, height) = ui.size();
    let px = 1.0 / snapshot.gui_scale.max(1.0);
    let left = width / 2.0 - GIZMO_HALF as f32 * px;
    let top = height / 2.0 - GIZMO_HALF as f32 * px;
    for (row, pixels) in gizmo(snapshot.yaw, snapshot.pitch).iter().enumerate() {
        let mut start = 0;
        for run in pixels.chunk_by(|a, b| a == b) {
            if let Some(color) = run[0] {
                ui.rect(
                    left + start as f32 * px,
                    top + row as f32 * px,
                    run.len() as f32 * px,
                    px,
                    rgb(color),
                    0.0,
                );
            }
            start += run.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_combination_asks_for_its_action_and_does_not_close_the_screen() {
        let binds = ModernOptions::default();
        let mut screen = DebugScreen::default();
        assert!(!screen.key(KeyCode::KeyB, true, false, &binds));
        screen.key(KeyCode::F3, true, false, &binds);
        for (code, action) in [
            (KeyCode::KeyB, DebugAction::Hitboxes),
            (KeyCode::KeyG, DebugAction::ChunkBorders),
            (KeyCode::KeyH, DebugAction::AdvancedTooltips),
        ] {
            assert!(screen.key(code, true, false, &binds));
            assert_eq!(screen.take_action(), Some(action));
            assert!(screen.key(code, true, true, &binds));
            assert_eq!(screen.take_action(), None);
        }
        screen.key(KeyCode::F3, false, false, &binds);
        assert!(!screen.shown());
    }

    fn snapshot(target: Option<Target>) -> Snapshot {
        Snapshot {
            fps: 144,
            fps_limit: Some(120),
            vsync: true,
            clouds: "fancy",
            biome_blend: 2,
            memory: Some((478, 3996)),
            gpu: None,
            server: None,
            gui_scale: 2.0,
            cpu: None,
            dimension: "minecraft:overworld".into(),
            position: [10.5, 64.0, -3.25],
            yaw: 180.0,
            pitch: 12.34,
            target,
        }
    }

    #[test]
    fn left_column_lists_the_player_state() {
        let lines = build(&snapshot(None));
        assert_eq!(lines.left[0], "144 fps T: 120 vsync");
        assert_eq!(lines.left[2], " fancy-clouds B: 2");
        assert!(lines.left.contains(&"Mem: 11% 478/3996MB".to_string()));
        assert!(
            lines
                .left
                .contains(&"XYZ: 10.500 / 64.00000 / -3.250".to_string())
        );
        assert!(lines.left.contains(&"Block: 10 64 -4".to_string()));
        assert!(
            lines
                .left
                .contains(&"Chunk: 0 4 -1 [0 31 in r.0.-1.mca]".to_string())
        );
        assert!(
            lines
                .left
                .contains(&"Facing: north (Towards negative Z) (-180.0 / 12.3)".to_string())
        );
        assert!(
            lines
                .left
                .contains(&"minecraft:overworld FC: 0".to_string())
        );
        assert!(
            lines
                .left
                .contains(&"Section-relative: 10 00 12".to_string())
        );
        assert_eq!(lines.left.last().unwrap(), "To edit: press [F3+F6]");
        assert_eq!(lines.right, [(VERSION.to_string(), TEXT_COLOR)]);
    }

    /// The pixels around the crosshair as letters, rows -7 to 6 and columns -8 to 7 from the
    /// window's centre.
    fn gizmo_rows(yaw: f32, pitch: f32) -> Vec<String> {
        gizmo(yaw, pitch)[GIZMO_HALF - 7..GIZMO_HALF + 7]
            .iter()
            .map(|row| {
                row[GIZMO_HALF - 8..GIZMO_HALF + 8]
                    .iter()
                    .map(|pixel| match pixel {
                        Some(0x000000) => '#',
                        Some(0xff0000) => 'R',
                        Some(0x00ff00) => 'G',
                        Some(_) => 'B',
                        None => '.',
                    })
                    .collect()
            })
            .collect()
    }

    /// The real client's pixels for the same two views (oracle run 50532798736, `10_gz_a` and
    /// `12_gz_c`).
    #[test]
    fn the_crosshair_axes_cover_the_real_pixels() {
        assert_eq!(
            gizmo_rows(0.0, 0.0),
            [
                "......#GG#......",
                "......#GG#......",
                "......#GG#......",
                "......#GG#......",
                "......#GG#......",
                ".######GG#......",
                ".RRRRRRGG#......",
                ".RRRRRRR........",
                ".#######........",
                "................",
                "................",
                "................",
                "................",
                "................",
            ]
        );
        assert_eq!(
            gizmo_rows(0.0, -45.0),
            [
                "................",
                "................",
                "......#GG#......",
                "......#GG#......",
                "......#GG#......",
                ".#######G#......",
                ".RRRRRRRG#......",
                ".RRRRRRRB#......",
                ".#######B#......",
                "......#BB#......",
                "......#BB#......",
                "......#BB#......",
                "................",
                "................",
            ]
        );
    }

    #[test]
    fn facing_follows_the_yaw_quadrants() {
        assert!(facing(0.0).starts_with("south"));
        assert!(facing(90.0).starts_with("west"));
        assert!(facing(-180.0).starts_with("north"));
        assert!(facing(-90.0).starts_with("east"));
        assert!(facing(44.0).starts_with("south"));
        assert!(facing(46.0).starts_with("west"));
    }

    #[test]
    fn chunk_line_names_the_region_file_below_zero() {
        assert_eq!(
            chunk_line([-1, -64, -17]),
            "Chunk: -1 -4 -2 [31 30 in r.-1.-1.mca]"
        );
        assert_eq!(section_line([-1, -64, -17]), "Section-relative: 15 00 15");
    }

    #[test]
    fn a_targeted_block_adds_no_line_to_the_default_screen() {
        let target = Target {
            block: [1, 70, -2],
            state_name: "minecraft:lever[face=wall]".into(),
        };
        assert_eq!(build(&snapshot(Some(target))), build(&snapshot(None)));
    }

    #[test]
    fn state_names_without_properties_split_cleanly() {
        assert_eq!(split_state("minecraft:stone"), ("minecraft:stone", vec![]));
        assert_eq!(
            split_state("minecraft:lever[face=wall]"),
            ("minecraft:lever", vec![("face", "wall")])
        );
    }

    #[test]
    fn fps_is_averaged_over_a_second() {
        let mut counter = FpsCounter::default();
        for _ in 0..3 {
            counter.advance(0.25);
        }
        assert_eq!(counter.fps(), 0);
        counter.advance(0.25);
        assert_eq!(counter.fps(), 4);
    }

    #[test]
    fn tapping_f3_toggles_the_screen() {
        let mut screen = DebugScreen::default();
        let binds = ModernOptions::default();
        assert!(screen.key(KeyCode::F3, true, false, &binds));
        assert!(!screen.shown());
        assert!(screen.key(KeyCode::F3, false, false, &binds));
        assert!(screen.shown());
        screen.key(KeyCode::F3, true, false, &binds);
        screen.key(KeyCode::F3, false, false, &binds);
        assert!(!screen.shown());
    }

    #[test]
    fn a_combo_swallows_the_key_and_does_not_toggle() {
        let mut screen = DebugScreen::default();
        let binds = ModernOptions::default();
        screen.key(KeyCode::F3, true, false, &binds);
        assert!(screen.key(KeyCode::F2, true, false, &binds));
        assert!(screen.key(KeyCode::F1, true, false, &binds));
        assert!(screen.key(KeyCode::KeyB, true, false, &binds));
        assert!(!screen.key(KeyCode::KeyW, true, false, &binds));
        screen.key(KeyCode::F3, false, false, &binds);
        assert!(!screen.shown());
        assert!(!screen.key(KeyCode::F2, true, false, &binds));
    }

    #[test]
    fn repeats_of_f3_do_not_start_a_new_press() {
        let mut screen = DebugScreen::default();
        let binds = ModernOptions::default();
        screen.key(KeyCode::F3, true, false, &binds);
        screen.key(KeyCode::KeyG, true, false, &binds);
        screen.key(KeyCode::F3, true, true, &binds);
        screen.key(KeyCode::F3, false, false, &binds);
        assert!(!screen.shown());
    }

    #[test]
    fn rebinding_the_overlay_and_modifier_keys_moves_f3() {
        let mut binds = ModernOptions::default();
        binds.set_bind(ModernBind::DebugOverlay, Bind::Key(KeyCode::F9));
        binds.set_bind(ModernBind::DebugModifier, Bind::Key(KeyCode::F8));
        let mut screen = DebugScreen::default();
        // F3 is an ordinary key now.
        assert!(!screen.key(KeyCode::F3, true, false, &binds));
        assert!(!screen.key(KeyCode::F3, false, false, &binds));
        assert!(!screen.shown());
        // F9 taps the screen on and off.
        assert!(screen.key(KeyCode::F9, true, false, &binds));
        assert!(screen.key(KeyCode::F9, false, false, &binds));
        assert!(screen.shown());
        screen.key(KeyCode::F9, true, false, &binds);
        screen.key(KeyCode::F9, false, false, &binds);
        assert!(!screen.shown());
        // F8 is the modifier: a bound debug key is swallowed while it is held, not before.
        assert!(!screen.key(KeyCode::KeyB, true, false, &binds));
        screen.key(KeyCode::F8, true, false, &binds);
        assert!(screen.key(KeyCode::KeyB, true, false, &binds));
        assert!(!screen.key(KeyCode::KeyW, true, false, &binds));
        screen.key(KeyCode::F8, false, false, &binds);
        assert!(!screen.key(KeyCode::KeyB, true, false, &binds));
    }

    #[test]
    fn a_rebound_combo_key_is_the_one_swallowed() {
        let mut binds = ModernOptions::default();
        binds.set_bind(ModernBind::DebugShowHitboxes, Bind::Key(KeyCode::KeyX));
        let mut screen = DebugScreen::default();
        screen.key(KeyCode::F3, true, false, &binds);
        assert!(screen.key(KeyCode::KeyX, true, false, &binds));
        // Hitboxes used to be B; with nothing else on B it is a plain key now.
        assert!(!screen.key(KeyCode::KeyB, true, false, &binds));
        screen.key(KeyCode::F3, false, false, &binds);
        assert!(!screen.shown(), "the combo key cancelled the tap");
    }
}
