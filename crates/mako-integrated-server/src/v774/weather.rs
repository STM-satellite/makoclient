//! Rain and thunder: how long they last is the Wiki's Weather page, the level steps and the
//! events are the real server's (`1.21.11-survival-loop` `30_weather`).

use mako_protocol::v774::play::clientbound::GameEvent;
use serde::{Deserialize, Serialize};

use super::items::Rng;

const BEGIN_RAIN: u8 = 1;
const END_RAIN: u8 = 2;
const RAIN_LEVEL: u8 = 7;
const THUNDER_LEVEL: u8 = 8;
/// The level moves this much each tick.
const STEP: f32 = 0.01;
/// Rain is falling above this level.
const RAINING: f32 = 0.2;
const THUNDERING: f32 = 0.9;
/// A sleeper in a daytime storm stays down while rain times thunder is above this: in
/// `1.21.11-bed-rules` it stayed at levels 0.79 each and got up at 0.78.
const SLEEPING_STORM: f32 = 0.62;
const CLEAR_TICKS: (u32, u32) = (12_000, 180_000);
const RAIN_TICKS: (u32, u32) = (12_000, 24_000);
const THUNDER_TICKS: (u32, u32) = (3_600, 15_600);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedWeather {
    pub raining: bool,
    pub rain_ticks: u32,
    pub thundering: bool,
    pub thunder_ticks: u32,
}

impl Default for SavedWeather {
    fn default() -> Self {
        Self {
            raining: false,
            rain_ticks: CLEAR_TICKS.0,
            thundering: false,
            thunder_ticks: CLEAR_TICKS.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Weather {
    pub saved: SavedWeather,
    rain: f32,
    thunder: f32,
    rng: Rng,
}

impl Weather {
    pub fn new(saved: SavedWeather, seed: u64) -> Self {
        Self {
            saved,
            rain: if saved.raining { 1.0 } else { 0.0 },
            thunder: if saved.thundering { 1.0 } else { 0.0 },
            rng: Rng::new(seed),
        }
    }

    pub fn raining(&self) -> bool {
        self.rain > RAINING
    }

    pub fn thundering(&self) -> bool {
        self.raining() && self.rain * self.thunder > THUNDERING
    }

    pub fn dark_enough_to_sleep(&self) -> bool {
        self.rain * self.thunder > SLEEPING_STORM
    }

    fn duration(rng: &mut Rng, (low, high): (u32, u32)) -> u32 {
        low + (rng.unit() * f64::from(high - low)) as u32
    }

    /// Sleeping through the night ends the rain.
    pub fn clear(&mut self) {
        if self.saved.raining {
            self.saved.raining = false;
            self.saved.rain_ticks = Self::duration(&mut self.rng, CLEAR_TICKS);
        }
        if self.saved.thundering {
            self.saved.thundering = false;
            self.saved.thunder_ticks = Self::duration(&mut self.rng, CLEAR_TICKS);
        }
    }

    /// One tick; the events every player is told.
    pub fn tick(&mut self) -> Vec<GameEvent> {
        let saved = &mut self.saved;
        saved.rain_ticks = saved.rain_ticks.saturating_sub(1);
        if saved.rain_ticks == 0 {
            saved.raining = !saved.raining;
            let range = if saved.raining {
                RAIN_TICKS
            } else {
                CLEAR_TICKS
            };
            saved.rain_ticks = Self::duration(&mut self.rng, range);
        }
        saved.thunder_ticks = saved.thunder_ticks.saturating_sub(1);
        if saved.thunder_ticks == 0 {
            saved.thundering = !saved.thundering;
            let range = if saved.thundering {
                THUNDER_TICKS
            } else {
                CLEAR_TICKS
            };
            saved.thunder_ticks = Self::duration(&mut self.rng, range);
        }
        let was_raining = self.raining();
        let step = |level: f32, on: bool| (level + if on { STEP } else { -STEP }).clamp(0.0, 1.0);
        let rain = step(self.rain, self.saved.raining);
        let thunder = step(self.thunder, self.saved.thundering);
        let mut events = Vec::new();
        let level = |reason, value| GameEvent { reason, value };
        if rain != self.rain {
            events.push(level(RAIN_LEVEL, rain));
        }
        if thunder != self.thunder {
            events.push(level(THUNDER_LEVEL, thunder));
        }
        self.rain = rain;
        self.thunder = thunder;
        if was_raining != self.raining() {
            let reason = if was_raining { END_RAIN } else { BEGIN_RAIN };
            events.push(level(reason, 0.0));
            events.push(level(RAIN_LEVEL, rain));
            events.push(level(THUNDER_LEVEL, thunder));
        }
        events
    }

    /// What a player who joins is told.
    pub fn joining(&self) -> Vec<GameEvent> {
        if !self.raining() {
            return Vec::new();
        }
        [
            (BEGIN_RAIN, 0.0),
            (RAIN_LEVEL, self.rain),
            (THUNDER_LEVEL, self.thunder),
        ]
        .map(|(reason, value)| GameEvent { reason, value })
        .to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_fades_in_a_hundredth_a_tick_and_starts_above_a_fifth() {
        let mut weather = Weather::new(
            SavedWeather {
                rain_ticks: 1,
                ..SavedWeather::default()
            },
            1,
        );
        let mut started = None;
        for tick in 1..=30 {
            let events = weather.tick();
            assert_eq!(events[0].reason, RAIN_LEVEL);
            assert!((events[0].value - tick as f32 * STEP).abs() < 1.0e-4);
            if events.iter().any(|event| event.reason == BEGIN_RAIN) {
                started.get_or_insert(tick);
            }
        }
        assert!(matches!(started, Some(20 | 21)), "{started:?}");
        weather.clear();
        assert!(!weather.saved.raining);
    }

    /// `30_weather`: `weather rain` at tick 5, `weather thunder` at tick 150.
    #[test]
    fn the_events_are_the_recorded_ones() {
        use mako_protocol::packet::Packet;

        let trace: serde_json::Value = serde_json::from_str(include_str!(
            "../../../mako-difftest/traces/1.21.11-survival-loop/30_weather.json"
        ))
        .unwrap();
        let recorded: Vec<(u64, String)> = trace["traffic"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"].as_str().unwrap().ends_with("game_event"))
            .map(|p| {
                let tick = p["tick"].as_u64().unwrap();
                (tick, p["wire"].as_str().unwrap().to_string())
            })
            .filter(|&(tick, _)| tick < 250)
            .collect();
        let mut weather = Weather::new(SavedWeather::default(), 1);
        let mut ours = Vec::new();
        for tick in 0..250u64 {
            if tick == 5 {
                weather.saved.raining = true;
                weather.saved.rain_ticks = 100_000;
            }
            if tick == 150 {
                weather.saved.thundering = true;
                weather.saved.thunder_ticks = 100_000;
            }
            for event in weather.tick() {
                let wire: String = event
                    .encode()
                    .unwrap()
                    .iter()
                    .skip(1)
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                ours.push((tick, wire));
            }
        }
        // Two packets now and then reach the client in one of its ticks.
        assert_eq!(ours.len(), recorded.len());
        for ((tick, wire), (seen, wanted)) in ours.iter().zip(&recorded) {
            assert_eq!(wire, wanted, "tick {tick}");
            assert!(
                u64::abs_diff(*tick, *seen) <= 1,
                "tick {tick}, recorded {seen}"
            );
        }
    }
}
