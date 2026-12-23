use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(10);
const LINES_PER_WINDOW: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Correction {
    pub moved: f64,
    pub on_ground: bool,
    pub jumping: bool,
    pub flying: bool,
    pub tick: u64,
    pub frame_ms: f32,
}

#[derive(Debug, Default)]
pub struct Corrections {
    last_tick: Option<u64>,
    window: Option<Instant>,
    lines: u32,
    skipped: u32,
}

impl Corrections {
    pub fn note(&mut self, now: Instant, correction: Correction) -> Option<String> {
        let since = self
            .last_tick
            .replace(correction.tick)
            .map(|last| correction.tick.saturating_sub(last));
        if self
            .window
            .is_none_or(|start| now.saturating_duration_since(start) >= WINDOW)
        {
            self.window = Some(now);
            self.lines = 0;
        }
        if self.lines >= LINES_PER_WINDOW {
            self.skipped = self.skipped.saturating_add(1);
            return None;
        }
        self.lines += 1;
        let since = since.map_or_else(|| "first".to_owned(), |ticks| ticks.to_string());
        let mut line = format!(
            "server position correction: moved {:.3} blocks, on ground {}, jumping {}, flying {}, ticks since last {since}, last frame {:.0} ms",
            correction.moved,
            correction.on_ground,
            correction.jumping,
            correction.flying,
            correction.frame_ms,
        );
        let skipped = std::mem::take(&mut self.skipped);
        if skipped > 0 {
            line.push_str(&format!(", {skipped} not logged before this"));
        }
        Some(line)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn correction(tick: u64) -> Correction {
        Correction {
            moved: 1.25,
            on_ground: false,
            jumping: true,
            flying: false,
            tick,
            frame_ms: 250.4,
        }
    }

    #[test]
    fn the_line_has_the_numbers() {
        let mut corrections = Corrections::default();
        let now = Instant::now();
        assert_eq!(
            corrections.note(now, correction(100)).unwrap(),
            "server position correction: moved 1.250 blocks, on ground false, jumping true, flying false, ticks since last first, last frame 250 ms"
        );
        assert!(
            corrections
                .note(now, correction(107))
                .unwrap()
                .contains("ticks since last 7,")
        );
    }

    #[test]
    fn lines_are_rate_limited_and_the_skipped_ones_counted() {
        let mut corrections = Corrections::default();
        let now = Instant::now();
        for tick in 0..u64::from(LINES_PER_WINDOW) {
            assert!(corrections.note(now, correction(tick)).is_some());
        }
        assert!(corrections.note(now, correction(20)).is_none());
        assert!(corrections.note(now, correction(30)).is_none());
        let line = corrections.note(now + WINDOW, correction(33)).unwrap();
        assert!(line.contains("ticks since last 3,"), "{line}");
        assert!(line.ends_with(", 2 not logged before this"), "{line}");
    }
}
