//! A resource reload while the game runs: the assets are built on their own thread while the old
//! ones stay in use, under the overlay the real client puts over everything meanwhile.
//!
//! Geometry and timing were measured on real 1.21.11 frames at 854x480, GUI scale 2
//! (`1.21.11-pack-overlay`, run 50950374815). Other sizes scale them with the screen's height.

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use mako_assets::{MinecraftDir, ResourcePack};
use mako_render::{Ui, rgba};

use crate::v774_containers::{Background, ContainerTextures};
use crate::v774_game::{Assets, load_assets_with};
use crate::v774_packs::Stamp;

const BACKGROUND: u32 = 0xef323d;
/// The background with the "Monochrome Logo" setting on (Minecraft Wiki, "Options").
const MONOCHROME: u32 = 0x000000;
const WHITE: u32 = 0xffffff;
const FADE_IN: f32 = 0.5;
/// From the new assets being in place to the overlay starting to leave.
const HOLD: f32 = 1.0;
const FADE_OUT: f32 = 1.0;
/// When the bar starts to leave, counted from the new assets being in place.
const BAR_LEAVES: f32 = 0.15;

pub struct Job {
    result: Receiver<Result<Assets>>,
    pub stack: Vec<ResourcePack>,
    /// The server packs that were on the way onto the stack when this began.
    pub server_packs: Vec<u128>,
}

impl Job {
    pub fn start(
        dir: MinecraftDir,
        stack: Vec<ResourcePack>,
        server_packs: Vec<u128>,
        stamp: Stamp,
    ) -> Self {
        let (send, result) = mpsc::channel();
        let packs = stack.clone();
        let spawned = std::thread::Builder::new()
            .name("resource reload".into())
            .spawn(move || {
                let _ = send.send(load_assets_with(&dir, packs, stamp));
            });
        if let Err(error) = spawned {
            log::warn!("cannot start the resource reload thread: {error}");
        }
        Self {
            result,
            stack,
            server_packs,
        }
    }

    /// The new assets once they are built.
    pub fn poll(&self) -> Option<Result<Assets>> {
        match self.result.try_recv() {
            Ok(assets) => Some(assets),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(anyhow!("the reload thread ended"))),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Overlay {
    started: Instant,
    done: Option<Instant>,
}

impl Overlay {
    pub fn new(now: Instant) -> Self {
        Self {
            started: now,
            done: None,
        }
    }

    /// Another reload began while this one was up: it stays as solid as it is, and keeps
    /// going.
    pub fn resume(&mut self, now: Instant) {
        if self.done.is_some() {
            let solid = Duration::from_secs_f32(self.alpha(now) * FADE_IN);
            self.started = now.checked_sub(solid).unwrap_or(now);
            self.done = None;
        }
    }

    pub fn finish(&mut self, now: Instant) {
        self.done.get_or_insert(now);
    }

    fn since_done(&self, now: Instant) -> f32 {
        self.done.map_or(0.0, |done| {
            now.saturating_duration_since(done).as_secs_f32()
        })
    }

    /// How solid the overlay is.
    pub fn alpha(&self, now: Instant) -> f32 {
        let fade_in = now.saturating_duration_since(self.started).as_secs_f32() / FADE_IN;
        let fade_out = 1.0 - (self.since_done(now) - HOLD) / FADE_OUT;
        fade_in.min(fade_out).clamp(0.0, 1.0)
    }

    pub fn is_over(&self, now: Instant) -> bool {
        self.done.is_some() && self.since_done(now) >= HOLD + FADE_OUT
    }

    /// The bar's share: there is no true progress to show, so it creeps towards most of the way
    /// and fills up once the assets are in.
    fn progress(&self, now: Instant) -> f32 {
        let end = self.done.unwrap_or(now);
        let run = end.saturating_duration_since(self.started).as_secs_f32();
        let before = 0.8 * (1.0 - (-run / 0.8).exp());
        let after = (self.since_done(now) / HOLD).min(1.0);
        before + (1.0 - before) * after
    }

    fn bar_alpha(&self, now: Instant) -> f32 {
        let left = 1.0 - (self.since_done(now) - BAR_LEAVES) / (HOLD - BAR_LEAVES);
        left.clamp(0.0, 1.0) * self.alpha(now)
    }

    pub fn draw(&self, ui: &mut Ui, art: &ContainerTextures, monochrome: bool, now: Instant) {
        let alpha = self.alpha(now);
        let (w, h) = ui.size();
        // The real screen centres on a whole GUI pixel.
        let centre = (w / 2.0).floor();
        let scale = (w * 0.75).min(h) / 240.0;
        let background = if monochrome { MONOCHROME } else { BACKGROUND };
        ui.rect(0.0, 0.0, w, h, rgba(background, alpha), 0.0);
        if let Some([x, y, tw, th]) = art.sheet(Background::MojangLogo) {
            // The texture holds the logo's left half above its right half.
            let (half_w, half_h) = (120.0 * scale, 60.0 * scale);
            let top = (h / 2.0 - half_h / 2.0).floor();
            for (half, left) in [(0.0, centre - half_w), (1.0, centre)] {
                let src = [x, y + half * th / 2.0, tw, th / 2.0];
                ui.sprite(left, top, half_w, half_h, src, rgba(WHITE, alpha));
            }
        }
        let bar = self.bar_alpha(now);
        if bar <= 0.0 {
            return;
        }
        let white = rgba(WHITE, bar);
        let (left, width) = (centre - 120.0 * scale, 240.0 * scale);
        let top = (h * 0.83).floor() - 5.0;
        ui.rect(left + 1.0, top, width - 2.0, 1.0, white, 0.0);
        ui.rect(left + 1.0, top + 9.0, width - 2.0, 1.0, white, 0.0);
        ui.rect(left, top, 1.0, 10.0, white, 0.0);
        ui.rect(left + width - 1.0, top, 1.0, 10.0, white, 0.0);
        let fill = ((width - 4.0) * self.progress(now)).floor();
        ui.rect(left + 2.0, top + 2.0, fill, 6.0, white, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, seconds: f32) -> Instant {
        start + Duration::from_secs_f32(seconds)
    }

    #[test]
    fn the_overlay_fades_in_holds_and_fades_out_after_the_reload() {
        let start = Instant::now();
        let mut overlay = Overlay::new(start);
        assert_eq!(overlay.alpha(start), 0.0);
        assert!((overlay.alpha(at(start, 0.25)) - 0.5).abs() < 1e-3);
        assert_eq!(overlay.alpha(at(start, 30.0)), 1.0);
        assert!(!overlay.is_over(at(start, 30.0)));
        overlay.finish(at(start, 1.3));
        assert_eq!(overlay.alpha(at(start, 2.3)), 1.0);
        assert!((overlay.alpha(at(start, 2.8)) - 0.5).abs() < 1e-3);
        assert!(!overlay.is_over(at(start, 3.2)));
        assert!(overlay.is_over(at(start, 3.3)));
    }

    #[test]
    fn the_bar_only_fills_up_and_leaves_before_the_overlay() {
        let start = Instant::now();
        let mut overlay = Overlay::new(start);
        let early = overlay.progress(at(start, 0.5));
        assert!(early > 0.0 && overlay.progress(at(start, 9.0)) <= 0.8);
        overlay.finish(at(start, 1.3));
        assert!(overlay.progress(at(start, 1.8)) > early);
        assert_eq!(overlay.progress(at(start, 2.3)), 1.0);
        assert_eq!(overlay.bar_alpha(at(start, 2.3)), 0.0);
    }

    #[test]
    fn a_second_reload_keeps_the_overlay_as_solid_as_it_is() {
        let start = Instant::now();
        let mut overlay = Overlay::new(start);
        overlay.resume(at(start, 2.0));
        assert_eq!(overlay.alpha(at(start, 2.0)), 1.0);
        overlay.finish(at(start, 3.0));
        overlay.resume(at(start, 4.5));
        assert!((overlay.alpha(at(start, 4.5)) - 0.5).abs() < 1e-3);
        assert_eq!(overlay.alpha(at(start, 4.75)), 1.0);
        assert!(!overlay.is_over(at(start, 30.0)));
    }

    #[test]
    fn drawing_works_in_both_colours() {
        let mut ui = Ui::new();
        ui.begin(854, 480, 2.0);
        let start = Instant::now();
        Overlay::new(start).draw(&mut ui, &ContainerTextures::empty(), false, at(start, 1.0));
        Overlay::new(start).draw(&mut ui, &ContainerTextures::empty(), true, at(start, 1.0));
    }
}
