use std::time::{Duration, Instant};

use crate::BookPose;
use crate::biome_colors::JavaRandom;

const TICK: Duration = Duration::from_millis(50);
const MAX_CATCH_UP: u32 = 5;
const OPEN_STEP: f32 = 0.2;
const FLIP_LIMIT: f32 = 0.2;
const FLIP_PULL: f32 = 0.4;
const FLIP_DAMPING: f32 = 0.9;
const PAGE_SHIFT_LEFT: f32 = 0.25;
const PAGE_SHIFT_RIGHT: f32 = 0.75;
const PAGE_RANGE: f32 = 1.6;
const PAGE_LAG: f32 = 0.3;

/// The GUI book's opening and page flips, ticked at 20 per second. `T` names the item on the
/// table: a change of it starts a new flip.
pub struct BookAnim<T> {
    random: JavaRandom,
    item: Option<T>,
    open: f32,
    open_before: f32,
    flip: f32,
    flip_before: f32,
    flip_target: f32,
    flip_speed: f32,
    ticks: u32,
    last: Option<Instant>,
    carry: Duration,
}

impl<T: Copy + PartialEq> BookAnim<T> {
    pub fn new(seed: i64) -> Self {
        Self {
            random: JavaRandom::new(seed),
            item: None,
            open: 0.0,
            open_before: 0.0,
            flip: 0.0,
            flip_before: 0.0,
            flip_target: 0.0,
            flip_speed: 0.0,
            ticks: 0,
            last: None,
            carry: Duration::ZERO,
        }
    }

    pub fn reset(&mut self) {
        self.item = None;
        self.open = 0.0;
        self.open_before = 0.0;
        self.last = None;
        self.carry = Duration::ZERO;
    }

    pub fn update(&mut self, now: Instant, item: Option<T>, offers: bool) {
        let elapsed = self.last.map_or(Duration::ZERO, |last| now - last);
        self.last = Some(now);
        self.advance(elapsed, item, offers);
    }

    /// As `update`, for a caller that keeps its own clock.
    pub fn advance(&mut self, elapsed: Duration, item: Option<T>, offers: bool) {
        self.carry += elapsed;
        let mut steps = 0;
        while self.carry >= TICK {
            self.carry -= TICK;
            steps += 1;
        }
        if steps > MAX_CATCH_UP {
            steps = MAX_CATCH_UP;
            self.carry = Duration::ZERO;
        }
        for _ in 0..steps {
            self.tick(item, offers);
        }
    }

    pub fn settle(&mut self, item: Option<T>, offers: bool, ticks: u32) {
        for _ in 0..ticks {
            self.tick(item, offers);
        }
    }

    fn tick(&mut self, item: Option<T>, offers: bool) {
        if item != self.item {
            self.item = item;
            loop {
                let jump = self.random.next_int(4) - self.random.next_int(4);
                self.flip_target += jump as f32;
                if !(self.flip <= self.flip_target + 1.0 && self.flip >= self.flip_target - 1.0) {
                    break;
                }
            }
        }
        self.ticks = self.ticks.wrapping_add(1);
        self.flip_before = self.flip;
        self.open_before = self.open;
        self.open = if offers {
            self.open + OPEN_STEP
        } else {
            self.open - OPEN_STEP
        }
        .clamp(0.0, 1.0);
        let pull = ((self.flip_target - self.flip) * FLIP_PULL).clamp(-FLIP_LIMIT, FLIP_LIMIT);
        self.flip_speed += (pull - self.flip_speed) * FLIP_DAMPING;
        self.flip += self.flip_speed;
    }

    pub fn pose(&self) -> BookPose {
        let partial = (self.carry.as_secs_f32() / TICK.as_secs_f32()).clamp(0.0, 1.0);
        let open = self.open_before + (self.open - self.open_before) * partial;
        let flip = self.flip_before + (self.flip - self.flip_before) * partial;
        BookPose {
            open,
            flip_left: page(flip + PAGE_SHIFT_LEFT),
            flip_right: page(flip + PAGE_SHIFT_RIGHT),
            time: self.ticks as f32 + partial,
        }
    }
}

fn page(value: f32) -> f32 {
    ((value - value.trunc()) * PAGE_RANGE - PAGE_LAG).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        anim: &mut BookAnim<(u16, i16)>,
        start: Instant,
        ticks: u32,
        item: Option<(u16, i16)>,
        offers: bool,
    ) {
        for i in 1..=ticks {
            anim.update(start + TICK * i, item, offers);
        }
    }

    #[test]
    fn the_book_opens_with_offers_and_closes_without() {
        let start = Instant::now();
        let mut anim = BookAnim::new(1);
        anim.update(start, None, false);
        run(&mut anim, start, 3, Some((276, 0)), true);
        assert!(anim.pose().open > 0.0);
        run(&mut anim, start + TICK * 3, 10, Some((276, 0)), true);
        assert_eq!(anim.open, 1.0);
        let later = start + TICK * 13;
        for i in 1..=10 {
            anim.update(later + TICK * i, Some((276, 0)), false);
        }
        assert_eq!(anim.open, 0.0);
    }

    #[test]
    fn a_new_item_starts_a_page_flip() {
        let start = Instant::now();
        let mut anim = BookAnim::new(7);
        anim.update(start, None, false);
        run(&mut anim, start, 2, None, false);
        let target = anim.flip_target;
        anim.update(start + TICK * 3, Some((276, 0)), true);
        assert_ne!(anim.flip_target, target);
        run(&mut anim, start + TICK * 3, 60, Some((276, 0)), true);
        assert!((anim.flip - anim.flip_target).abs() < 0.5);
    }

    #[test]
    fn page_values_stay_in_range() {
        for i in -40..40 {
            let value = page(i as f32 * 0.137);
            assert!((0.0..=1.0).contains(&value));
        }
    }

    #[test]
    fn a_long_pause_does_not_replay_every_tick() {
        let start = Instant::now();
        let mut anim = BookAnim::<(u16, i16)>::new(3);
        anim.update(start, None, false);
        anim.update(start + Duration::from_secs(60), None, true);
        assert!(anim.ticks <= MAX_CATCH_UP + 1);
    }
}
