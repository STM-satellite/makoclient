// Keyboard and mouse state for the windowed 1.21.11 client.
//
// The binds, mouse sensitivity, mouse inversion and field of view come from the
// same options.txt the 1.8.9 client writes, so a player's controls carry over
// between versions. Movement keys are held state; everything else is reported
// back to the game loop as the actions a press or release triggered.

use std::time::{Duration, Instant};

use mako_physics_v774::Input;
use mako_render::MoveInput;

use crate::game_options::GameOptions;
use crate::keybinds::{Action, Bind, KeyBinds};
use crate::v774_settings::Setting;

// Vanilla starts sprinting when forward is pressed again within the Sprint
// Window (7 ticks by default; 0 turns double-tap sprinting off).
const TICK: Duration = Duration::from_millis(50);
// Vanilla look scale: (sensitivity * 0.6 + 0.2)^3 * 8, times 0.15 degrees per pixel.
const DEGREES_PER_UNIT: f32 = 0.15;

#[derive(Debug, Clone)]
pub struct Controls {
    binds: KeyBinds,
    sensitivity: f32,
    invert: bool,
    invert_x: bool,
    sprint_window: Duration,
    toggle_sneak: bool,
    toggle_sprint: bool,
    forward: bool,
    back: bool,
    left: bool,
    right: bool,
    jump: bool,
    sneak: bool,
    sprint_key: bool,
    sprint_latch: bool,
    last_forward: Option<Instant>,
}

impl Controls {
    pub fn new(options: &GameOptions) -> Self {
        let mut controls = Self {
            binds: KeyBinds::default(),
            sensitivity: 0.5,
            invert: false,
            invert_x: false,
            sprint_window: TICK * 7,
            toggle_sneak: false,
            toggle_sprint: false,
            forward: false,
            back: false,
            left: false,
            right: false,
            jump: false,
            sneak: false,
            sprint_key: false,
            sprint_latch: false,
            last_forward: None,
        };
        controls.apply_options(options);
        controls
    }

    pub fn apply_options(&mut self, options: &GameOptions) {
        self.binds = options.keys.clone();
        self.sensitivity = options.sensitivity;
        self.invert = options.invert_mouse;
        self.invert_x = options.modern.on(Setting::InvertMouseX);
        let ticks = options.modern.int(Setting::SprintWindow).max(0) as u32;
        self.sprint_window = TICK * ticks;
        self.toggle_sneak = options.modern.on(Setting::ToggleCrouch);
        self.toggle_sprint = options.modern.on(Setting::ToggleSprint);
    }

    /// Releases every held key, for example when a screen takes the input.
    pub fn clear(&mut self) {
        self.forward = false;
        self.back = false;
        self.left = false;
        self.right = false;
        self.jump = false;
        self.sneak = false;
        self.sprint_key = false;
        self.sprint_latch = false;
    }

    /// Applies the keys still physically held when the game takes the input back, like vanilla
    /// re-reading the keyboard on regaining focus. Only movement, sneak and sprint keys count;
    /// toggled sneak and sprint keep their state and attack, use and the rest are not re-fired.
    pub fn resume(&mut self, held: &[Bind], now: Instant) {
        for bind in held {
            if *bind == Bind::None {
                continue;
            }
            let actions: Vec<Action> = Action::ALL
                .into_iter()
                .filter(|action| self.binds.get(*action) == *bind)
                .collect();
            for action in actions {
                match action {
                    Action::Forward => self.set_forward(true, false, now),
                    Action::Back => self.back = true,
                    Action::Left => self.left = true,
                    Action::Right => self.right = true,
                    Action::Jump => self.jump = true,
                    Action::Sneak if !self.toggle_sneak => self.sneak = true,
                    Action::Sprint if !self.toggle_sprint => self.sprint_key = true,
                    _ => {}
                }
            }
        }
    }

    /// The action of a bind that works whatever screen is open: screenshot and fullscreen.
    pub fn works_everywhere(&self, bind: Bind) -> Option<Action> {
        [Action::Screenshot, Action::Fullscreen]
            .into_iter()
            .find(|&action| bind != Bind::None && self.binds.get(action) == bind)
    }

    /// Records a key or mouse button change and returns the actions bound to it.
    /// Held movement keys update the state here; the caller handles the rest.
    pub fn bind_changed(
        &mut self,
        bind: Bind,
        pressed: bool,
        repeat: bool,
        now: Instant,
    ) -> Vec<Action> {
        if bind == Bind::None {
            return Vec::new();
        }
        let actions: Vec<Action> = Action::ALL
            .into_iter()
            .filter(|action| self.binds.get(*action) == bind)
            .collect();
        for action in &actions {
            match action {
                Action::Forward => self.set_forward(pressed, repeat, now),
                Action::Back => self.back = pressed,
                Action::Left => self.left = pressed,
                Action::Right => self.right = pressed,
                Action::Jump => self.jump = pressed,
                Action::Sneak => {
                    Self::hold_or_toggle(&mut self.sneak, self.toggle_sneak, pressed, repeat)
                }
                Action::Sprint => {
                    Self::hold_or_toggle(&mut self.sprint_key, self.toggle_sprint, pressed, repeat)
                }
                _ => {}
            }
        }
        actions
    }

    /// Hold mode follows the key; Toggle mode flips on each fresh press.
    fn hold_or_toggle(state: &mut bool, toggle: bool, pressed: bool, repeat: bool) {
        if !toggle {
            *state = pressed;
        } else if pressed && !repeat {
            *state = !*state;
        }
    }

    fn set_forward(&mut self, pressed: bool, repeat: bool, now: Instant) {
        if repeat {
            return;
        }
        if pressed {
            if !self.forward
                && self
                    .last_forward
                    .is_some_and(|last| now.duration_since(last) <= self.sprint_window)
                && !self.sprint_window.is_zero()
            {
                self.sprint_latch = true;
            }
            self.last_forward = Some(now);
        } else {
            self.sprint_latch = false;
        }
        self.forward = pressed;
    }

    pub fn input(&self) -> Input {
        Input {
            forward: self.forward,
            backward: self.back,
            left: self.left,
            right: self.right,
            jump: self.jump,
            shift: self.sneak,
            sprint: self.sprint_key || self.sprint_latch,
            using_item: false,
        }
    }

    pub fn movement(&self) -> MoveInput {
        let axis = |positive: bool, negative: bool| f32::from(positive) - f32::from(negative);
        MoveInput {
            forward: axis(self.forward, self.back),
            right: axis(self.right, self.left),
            up: axis(self.jump, self.sneak),
        }
    }

    /// The keystrokes widget's keys; attack and use come from the caller.
    pub fn hud_keys(&self, attack: bool, use_item: bool) -> crate::hud_mods::Keys {
        crate::hud_mods::Keys {
            forward: self.forward,
            back: self.back,
            left: self.left,
            right: self.right,
            jump: self.jump,
            attack,
            use_item,
        }
    }

    /// Sprint is latched by the Toggle Sprint option.
    pub fn sprint_toggled(&self) -> bool {
        self.toggle_sprint && self.sprint_key
    }

    /// Sneak is latched by the Toggle Sneak option.
    pub fn sneak_toggled(&self) -> bool {
        self.toggle_sneak && self.sneak
    }

    pub fn fast(&self) -> bool {
        self.sprint_key
    }

    pub fn degrees_per_pixel(&self) -> f32 {
        let f = self.sensitivity * 0.6 + 0.2;
        f * f * f * 8.0 * DEGREES_PER_UNIT
    }

    /// Yaw and pitch change in degrees for a raw mouse movement in pixels.
    pub fn look(&self, dx: f64, dy: f64) -> (f32, f32) {
        let scale = self.degrees_per_pixel();
        let dy = if self.invert { -dy } else { dy };
        let dx = if self.invert_x { -dx } else { dx };
        (dx as f32 * scale, dy as f32 * scale)
    }
}

/// How far one wheel event of `lines` turns a list or a page. Discrete Scrolling counts any
/// event as one step; Scroll Sensitivity multiplies it (Minecraft Wiki, Options).
pub fn scroll_amount(lines: f32, sensitivity: f32, discrete: bool) -> f32 {
    let lines = if discrete && lines != 0.0 {
        lines.signum()
    } else {
        lines
    };
    lines * sensitivity
}

/// The wheel over the hotbar, as the real client's held-slot packets show it
/// (`1.21.11-wheel`): the turns add up, a turn the other way drops what was left, and one
/// event moves one slot at most.
#[derive(Debug, Default)]
pub struct HotbarWheel {
    rest: f32,
}

impl HotbarWheel {
    /// The notches this event moves the hotbar by: -1, 0 or 1, positive for wheel up.
    pub fn turn(&mut self, lines: f32, sensitivity: f32, discrete: bool) -> i32 {
        let amount = scroll_amount(lines, sensitivity, discrete);
        if !amount.is_finite() || amount == 0.0 {
            return 0;
        }
        if self.rest * amount < 0.0 {
            self.rest = 0.0;
        }
        self.rest += amount;
        let whole = self.rest.trunc();
        self.rest -= whole;
        match whole {
            w if w > 0.0 => 1,
            w if w < 0.0 => -1,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use winit::keyboard::KeyCode;

    use super::*;

    fn controls() -> Controls {
        Controls::new(&GameOptions::default())
    }

    #[test]
    fn scrolling_follows_the_sensitivity_and_discrete_options() {
        assert_eq!(scroll_amount(2.0, 1.0, false), 2.0);
        assert_eq!(scroll_amount(-0.3, 1.0, true), -1.0);
        assert_eq!(scroll_amount(0.0, 1.0, true), 0.0);
        assert_eq!(scroll_amount(1.0, 3.0, false), 3.0);
    }

    /// The same wheel turns as the real client got, and the slot each tick told the server.
    /// The sensitivities are the values its option kept for 1, 0.5, 0.3, 3 and 10.
    #[test]
    #[allow(clippy::excessive_precision)]
    fn the_hotbar_wheel_moves_like_the_real_client() {
        let cases = [
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/01_s100.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/s100.json"),
                1.0,
                false,
            ),
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/02_s050.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/s050.json"),
                0.48977882,
                false,
            ),
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/03_s030.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/s030.json"),
                0.29512092,
                false,
            ),
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/04_s300.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/s300.json"),
                2.95120923,
                false,
            ),
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/05_s100_discrete.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/s100_discrete.json"),
                1.0,
                true,
            ),
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/06_s050_discrete.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/s050_discrete.json"),
                0.48977882,
                true,
            ),
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/07_s300_discrete.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/s300_discrete.json"),
                2.95120923,
                true,
            ),
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/08_s1000.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/s1000.json"),
                10.0,
                false,
            ),
            // Three seconds between two turns: what was left is still there.
            (
                include_str!("../../mako-difftest/scenarios/1.21.11-wheel/09_idle.json"),
                include_str!("../../mako-difftest/traces/1.21.11-wheel/idle.json"),
                1.0,
                false,
            ),
        ];
        for (scenario, trace, sensitivity, discrete) in cases {
            let scenario: serde_json::Value = serde_json::from_str(scenario).unwrap();
            let trace: serde_json::Value = serde_json::from_str(trace).unwrap();
            let real: Vec<(u64, i64)> = trace["held"]
                .as_array()
                .unwrap()
                .iter()
                .map(|held| {
                    (
                        held["tick"].as_u64().unwrap(),
                        held["slot"].as_i64().unwrap(),
                    )
                })
                .collect();
            let mut wheel = HotbarWheel::default();
            let (mut tick, mut slot, mut ours) = (0, 0_i64, Vec::new());
            for step in scenario["steps"].as_array().unwrap() {
                let before = slot;
                for lines in step["scroll"].as_array().into_iter().flatten() {
                    let lines = lines.as_f64().unwrap() as f32;
                    let notches = wheel.turn(lines, sensitivity, discrete);
                    slot = (slot - i64::from(notches)).rem_euclid(9);
                }
                if slot != before {
                    ours.push((tick, slot));
                }
                tick += step["ticks"].as_u64().unwrap();
            }
            assert_eq!(ours, real, "{}", trace["scenario"]);
        }
    }

    #[test]
    fn only_screenshot_and_fullscreen_work_under_a_screen() {
        let c = controls();
        let under = |code| c.works_everywhere(Bind::Key(code));
        assert_eq!(under(KeyCode::F2), Some(Action::Screenshot));
        assert_eq!(under(KeyCode::F11), Some(Action::Fullscreen));
        assert_eq!(under(KeyCode::F5), None);
        assert_eq!(c.works_everywhere(Bind::None), None);
    }

    #[test]
    fn default_binds_drive_movement() {
        let mut c = controls();
        let now = Instant::now();
        let actions = c.bind_changed(Bind::Key(KeyCode::KeyW), true, false, now);
        assert_eq!(actions, vec![Action::Forward]);
        c.bind_changed(Bind::Key(KeyCode::Space), true, false, now);
        c.bind_changed(Bind::Key(KeyCode::ShiftLeft), true, false, now);
        let input = c.input();
        assert!(input.forward && input.jump && input.shift && !input.sprint);
    }

    #[test]
    fn resume_reapplies_held_movement_keys_only() {
        let mut c = controls();
        let held = [Bind::Key(winit::keyboard::KeyCode::KeyW), Bind::Mouse(0)];
        c.resume(&held, Instant::now());
        assert_eq!(c.movement().forward, 1.0);
        assert!(!c.input().shift);
    }

    #[test]
    fn resume_leaves_toggled_sneak_alone() {
        let mut c = controls();
        c.toggle_sneak = true;
        c.resume(
            &[Bind::Key(winit::keyboard::KeyCode::ShiftLeft)],
            Instant::now(),
        );
        assert!(!c.sneak_toggled());
        assert!(!c.input().shift);
    }

    #[test]
    fn clear_releases_everything() {
        let mut c = controls();
        let now = Instant::now();
        c.bind_changed(Bind::Key(KeyCode::KeyW), true, false, now);
        c.bind_changed(Bind::Key(KeyCode::ControlLeft), true, false, now);
        c.clear();
        assert_eq!(c.input(), Input::default());
    }

    #[test]
    fn double_tap_forward_sprints_until_forward_is_released() {
        let mut c = controls();
        let w = Bind::Key(KeyCode::KeyW);
        let start = Instant::now();
        c.bind_changed(w, true, false, start);
        c.bind_changed(w, false, false, start + Duration::from_millis(80));
        assert!(!c.input().sprint);
        c.bind_changed(w, true, false, start + Duration::from_millis(200));
        assert!(c.input().sprint);
        c.bind_changed(w, true, true, start + Duration::from_millis(600));
        assert!(c.input().sprint, "key repeat keeps sprinting");
        c.bind_changed(w, false, false, start + Duration::from_millis(900));
        assert!(!c.input().sprint);
    }

    #[test]
    fn slow_second_tap_does_not_sprint() {
        let mut c = controls();
        let w = Bind::Key(KeyCode::KeyW);
        let start = Instant::now();
        c.bind_changed(w, true, false, start);
        c.bind_changed(w, false, false, start + Duration::from_millis(50));
        c.bind_changed(w, true, false, start + Duration::from_millis(500));
        assert!(!c.input().sprint);
    }

    #[test]
    fn default_sensitivity_matches_vanilla() {
        let c = controls();
        assert!((c.degrees_per_pixel() - 0.15).abs() < 1e-6);
        assert_eq!(c.look(10.0, 4.0), (1.5, 0.6));
    }

    #[test]
    fn inverted_mouse_flips_pitch_only() {
        let mut options = GameOptions::default();
        options.invert_mouse = true;
        let c = Controls::new(&options);
        let (yaw, pitch) = c.look(10.0, 4.0);
        assert!((yaw - 1.5).abs() < 1e-6 && (pitch + 0.6).abs() < 1e-6);
    }

    #[test]
    fn invert_x_flips_yaw_only() {
        let mut options = GameOptions::default();
        options.modern.toggle(Setting::InvertMouseX);
        let c = Controls::new(&options);
        let (yaw, pitch) = c.look(10.0, 4.0);
        assert!((yaw + 1.5).abs() < 1e-6 && (pitch - 0.6).abs() < 1e-6);
    }

    #[test]
    fn sprint_window_follows_the_option() {
        let w = Bind::Key(KeyCode::KeyW);
        let mut options = GameOptions::default();
        options.modern.set(Setting::SprintWindow, 2.0);
        let mut c = Controls::new(&options);
        let start = Instant::now();
        c.bind_changed(w, true, false, start);
        c.bind_changed(w, false, false, start + Duration::from_millis(20));
        c.bind_changed(w, true, false, start + Duration::from_millis(200));
        assert!(!c.input().sprint, "200 ms is outside a 2 tick window");
        options.modern.set(Setting::SprintWindow, 0.0);
        let mut c = Controls::new(&options);
        c.bind_changed(w, true, false, start);
        c.bind_changed(w, false, false, start + Duration::from_millis(10));
        c.bind_changed(w, true, false, start + Duration::from_millis(20));
        assert!(!c.input().sprint, "a zero window never sprints");
    }

    #[test]
    fn the_sprint_window_counts_in_ticks() {
        let w = Bind::Key(KeyCode::KeyW);
        let mut options = GameOptions::default();
        options.modern.set(Setting::SprintWindow, 4.0);
        let start = Instant::now();
        let second_tap = |gap_ms: u64| {
            let mut c = Controls::new(&options);
            c.bind_changed(w, true, false, start);
            c.bind_changed(w, false, false, start + Duration::from_millis(10));
            c.bind_changed(w, true, false, start + Duration::from_millis(gap_ms));
            c.input().sprint
        };
        // Four ticks are 200 ms between the two presses.
        assert!(second_tap(190));
        assert!(second_tap(200));
        assert!(!second_tap(210));
    }

    #[test]
    fn toggle_sprint_latches_until_the_next_press() {
        let r = Bind::Key(KeyCode::ControlLeft);
        let mut options = GameOptions::default();
        options.modern.toggle(Setting::ToggleSprint);
        let mut c = Controls::new(&options);
        let now = Instant::now();
        c.bind_changed(Bind::Key(KeyCode::KeyW), true, false, now);
        c.bind_changed(r, true, false, now);
        c.bind_changed(r, false, false, now);
        assert!(c.input().sprint, "released but still on");
        c.bind_changed(r, true, true, now);
        assert!(c.input().sprint, "key repeat does not flip");
        c.bind_changed(r, true, false, now);
        assert!(!c.input().sprint);
        // Hold mode follows the key.
        let mut c = Controls::new(&GameOptions::default());
        c.bind_changed(Bind::Key(KeyCode::KeyW), true, false, now);
        c.bind_changed(r, true, false, now);
        assert!(c.input().sprint);
        c.bind_changed(r, false, false, now);
        assert!(!c.input().sprint);
    }

    #[test]
    fn toggle_sneak_flips_on_each_press() {
        let shift = Bind::Key(KeyCode::ShiftLeft);
        let mut options = GameOptions::default();
        options.modern.toggle(Setting::ToggleCrouch);
        let mut c = Controls::new(&options);
        let now = Instant::now();
        c.bind_changed(shift, true, false, now);
        c.bind_changed(shift, false, false, now);
        assert!(c.input().shift);
        c.bind_changed(shift, true, true, now);
        assert!(c.input().shift, "key repeat does not flip");
        c.bind_changed(shift, true, false, now);
        assert!(!c.input().shift);
    }

    #[test]
    fn rebinding_moves_the_action() {
        let mut options = GameOptions::default();
        options
            .keys
            .set(Action::Jump, Bind::Key(KeyCode::KeyJ))
            .unwrap();
        let mut c = Controls::new(&options);
        let now = Instant::now();
        assert!(
            c.bind_changed(Bind::Key(KeyCode::Space), true, false, now)
                .is_empty()
        );
        assert_eq!(
            c.bind_changed(Bind::Key(KeyCode::KeyJ), true, false, now),
            vec![Action::Jump]
        );
        assert!(c.input().jump);
    }

    #[test]
    fn mouse_binds_report_attack_and_use() {
        let mut c = controls();
        let now = Instant::now();
        assert_eq!(
            c.bind_changed(Bind::Mouse(0), true, false, now),
            vec![Action::Attack]
        );
        assert_eq!(
            c.bind_changed(Bind::Mouse(1), true, false, now),
            vec![Action::Use]
        );
        assert_eq!(
            c.bind_changed(Bind::Mouse(2), true, false, now),
            vec![Action::PickBlock]
        );
    }
}
