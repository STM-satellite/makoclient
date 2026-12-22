use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};

use mako_render::BookPose;
use rustc_hash::FxHashMap;

use crate::JavaRandom;

const TICK: Duration = Duration::from_millis(50);
const MAX_CATCH_UP: u32 = 5;
pub const READ_RANGE: f32 = 3.0;

/// The reader a table at `centre` turns to: the nearest one within reach.
pub fn nearest_reader(
    centre: [f32; 3],
    readers: impl IntoIterator<Item = [f32; 3]>,
) -> Option<[f32; 3]> {
    readers
        .into_iter()
        .map(|at| {
            let d = [at[0] - centre[0], at[1] - centre[1], at[2] - centre[2]];
            (d[0] * d[0] + d[1] * d[1] + d[2] * d[2], at)
        })
        .filter(|(distance, _)| *distance <= READ_RANGE * READ_RANGE)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, at)| at)
}
const OPEN_STEP: f32 = 0.1;
const IDLE_TURN: f32 = 0.02;
const TURN_EASE: f32 = 0.4;
const FLIP_CHANCE: i32 = 40;
const FLIP_PULL: f32 = 0.4;
const FLIP_LIMIT: f32 = 0.2;
const FLIP_DAMPING: f32 = 0.9;
const PAGE_SHIFT_LEFT: f32 = 0.25;
const PAGE_SHIFT_RIGHT: f32 = 0.75;
const PAGE_RANGE: f32 = 1.6;
const PAGE_LAG: f32 = 0.3;
const MAX_TRIES: usize = 16;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Book {
    open: f32,
    open_before: f32,
    yaw: f32,
    yaw_before: f32,
    target: f32,
    flip: f32,
    flip_before: f32,
    flip_target: f32,
    flip_speed: f32,
}

fn wrap(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

fn page(value: f32) -> f32 {
    ((value - value.floor()) * PAGE_RANGE - PAGE_LAG).clamp(0.0, 1.0)
}

impl Book {
    fn tick(&mut self, centre: [f32; 3], reader: Option<[f32; 3]>, random: &mut JavaRandom) {
        self.open_before = self.open;
        self.yaw_before = self.yaw;
        self.flip_before = self.flip;
        match reader {
            Some(at) => {
                self.target = (at[2] - centre[2]).atan2(at[0] - centre[0]);
                self.open += OPEN_STEP;
                if random.next_int(FLIP_CHANCE) == 0 {
                    let before = self.flip_target;
                    for _ in 0..MAX_TRIES {
                        self.flip_target += (random.next_int(4) - random.next_int(4)) as f32;
                        if self.flip_target != before {
                            break;
                        }
                    }
                }
            }
            None => {
                self.target += IDLE_TURN;
                self.open -= OPEN_STEP;
            }
        }
        self.yaw = wrap(self.yaw);
        self.target = wrap(self.target);
        self.yaw += wrap(self.target - self.yaw) * TURN_EASE;
        self.open = self.open.clamp(0.0, 1.0);
        let pull = ((self.flip_target - self.flip) * FLIP_PULL).clamp(-FLIP_LIMIT, FLIP_LIMIT);
        self.flip_speed += (pull - self.flip_speed) * FLIP_DAMPING;
        self.flip += self.flip_speed;
    }
}

pub struct TableBooks {
    books: FxHashMap<[i32; 3], Book>,
    random: JavaRandom,
    ticks: u32,
    last: Option<Instant>,
    carry: Duration,
}

impl Default for TableBooks {
    fn default() -> Self {
        Self {
            books: FxHashMap::default(),
            random: JavaRandom::new(0x5eed),
            ticks: 0,
            last: None,
            carry: Duration::ZERO,
        }
    }
}

fn centre_of(at: [i32; 3]) -> [f32; 3] {
    [at[0] as f32 + 0.5, at[1] as f32 + 0.5, at[2] as f32 + 0.5]
}

impl TableBooks {
    pub fn update(
        &mut self,
        now: Instant,
        tables: &[[i32; 3]],
        reader: impl Fn([f32; 3]) -> Option<[f32; 3]>,
    ) {
        let elapsed = self.last.map_or(Duration::ZERO, |last| now - last);
        self.last = Some(now);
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
        if self.books.len() != tables.len() || tables.iter().any(|at| !self.books.contains_key(at))
        {
            self.books.retain(|at, _| tables.contains(at));
            for &at in tables {
                self.books.entry(at).or_default();
            }
        }
        for _ in 0..steps {
            self.ticks = self.ticks.wrapping_add(1);
            for (&at, book) in &mut self.books {
                let centre = centre_of(at);
                book.tick(centre, reader(centre), &mut self.random);
            }
        }
    }

    pub fn partial(&self) -> f32 {
        (self.carry.as_secs_f32() / TICK.as_secs_f32()).clamp(0.0, 1.0)
    }

    pub fn ticks(&self) -> f32 {
        self.ticks as f32 + self.partial()
    }

    pub fn pose(&self, at: [i32; 3]) -> Option<(f32, BookPose)> {
        let book = self.books.get(&at)?;
        let partial = self.partial();
        let open = book.open_before + (book.open - book.open_before) * partial;
        let flip = book.flip_before + (book.flip - book.flip_before) * partial;
        let yaw = book.yaw_before + wrap(book.yaw - book.yaw_before) * partial;
        Some((
            yaw,
            BookPose {
                open,
                flip_left: page(flip + PAGE_SHIFT_LEFT),
                flip_right: page(flip + PAGE_SHIFT_RIGHT),
                time: self.ticks(),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: [i32; 3] = [4, 64, -2];

    fn run(books: &mut TableBooks, start: Instant, ticks: u32, reader: Option<[f32; 3]>) {
        for i in 1..=ticks {
            books.update(start + TICK * i, &[TABLE], |_| reader);
        }
    }

    #[test]
    fn the_book_opens_and_turns_toward_a_nearby_reader() {
        let start = Instant::now();
        let mut books = TableBooks::default();
        books.update(start, &[TABLE], |_| None);
        let reader = [4.5, 64.5, 1.0];
        run(&mut books, start, 40, Some(reader));
        let (yaw, pose) = books.pose(TABLE).unwrap();
        assert_eq!(pose.open, 1.0);
        let toward = (1.0f32 - -1.5).atan2(0.0);
        assert!(wrap(yaw - toward).abs() < 0.01, "{yaw} {toward}");
    }

    #[test]
    fn without_a_reader_the_book_closes_and_drifts() {
        let start = Instant::now();
        let mut books = TableBooks::default();
        books.update(start, &[TABLE], |_| None);
        run(&mut books, start, 10, Some([4.5, 64.5, 0.0]));
        let later = start + TICK * 10;
        let before = books.pose(TABLE).unwrap().0;
        for i in 1..=20 {
            books.update(later + TICK * i, &[TABLE], |_| None);
        }
        let (yaw, pose) = books.pose(TABLE).unwrap();
        assert_eq!(pose.open, 0.0);
        assert_ne!(yaw, before);
    }

    #[test]
    fn removed_tables_drop_their_book() {
        let start = Instant::now();
        let mut books = TableBooks::default();
        books.update(start, &[TABLE], |_| None);
        assert!(books.pose(TABLE).is_some());
        books.update(start + TICK, &[], |_| None);
        assert!(books.pose(TABLE).is_none());
    }

    #[test]
    fn angles_wrap_into_one_turn_and_pages_stay_in_range() {
        assert!((wrap(3.0 * PI) - -PI).abs() < 1e-5 || (wrap(3.0 * PI) - PI).abs() < 1e-5);
        assert!((wrap(0.5) - 0.5).abs() < 1e-6);
        for i in -50..50 {
            let value = page(i as f32 * 0.173);
            assert!((0.0..=1.0).contains(&value));
        }
    }

    #[test]
    fn a_long_pause_does_not_replay_every_tick() {
        let start = Instant::now();
        let mut books = TableBooks::default();
        books.update(start, &[TABLE], |_| None);
        books.update(start + Duration::from_secs(60), &[TABLE], |_| None);
        assert!(books.ticks <= MAX_CATCH_UP);
    }
}
