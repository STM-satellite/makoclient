use std::collections::HashMap;

use serde::Deserialize;

use crate::category::Category;
use crate::core::{SOUND_PREFIX, SoundFiles};

const CATALOG_PATH: &str = "minecraft/sounds.json";
const MAX_EVENTS: usize = 1 << 14;
const MAX_VARIANTS: usize = 1 << 10;
const MAX_REDIRECTS: u8 = 4;
const DEFAULT_ATTENUATION: f32 = 16.0;

#[derive(Debug, thiserror::Error)]
pub enum CatalogError {
    #[error("sounds.json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("sounds.json has too many events")]
    TooManyEvents,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawSound {
    Name(String),
    Full(RawFull),
}

#[derive(Deserialize)]
struct RawFull {
    name: String,
    volume: Option<f32>,
    pitch: Option<f32>,
    weight: Option<u32>,
    stream: Option<bool>,
    attenuation_distance: Option<f32>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Deserialize)]
struct RawEvent {
    category: Option<String>,
    subtitle: Option<String>,
    #[serde(default)]
    replace: bool,
    #[serde(default)]
    sounds: Vec<RawSound>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub name: String,
    pub volume: f32,
    pub pitch: f32,
    pub weight: u32,
    pub stream: bool,
    pub redirect: bool,
    /// Blocks at which a sound of volume 1 falls silent (`attenuation_distance`).
    pub attenuation: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub category: Category,
    /// The language key of the words Show Subtitles writes for it.
    pub subtitle: Option<String>,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    pub category: Category,
    pub file: String,
    pub volume: f32,
    pub pitch: f32,
    pub stream: bool,
    pub attenuation: f32,
}

/// The words of a sound event, see [`Catalog::captions`].
#[derive(Debug, Clone, PartialEq)]
pub struct Caption {
    pub key: String,
    pub category: Category,
    pub attenuation: f32,
}

#[derive(Debug, Default)]
pub struct Catalog {
    events: HashMap<String, Event>,
}

pub(crate) fn bare(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

fn finite_or(value: Option<f32>, default: f32) -> f32 {
    value
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(default)
}

impl Catalog {
    pub fn parse(json: &[u8]) -> Result<Self, CatalogError> {
        let mut catalog = Self::default();
        catalog.overlay(json)?;
        Ok(catalog)
    }

    /// The sound lists of `files`, without the entries whose file is missing. `None` when there
    /// is no list for `minecraft`.
    pub fn load(files: &impl SoundFiles) -> Option<Self> {
        let mut catalog = Self::default();
        let mut loaded = false;
        for layer in files.read_layers(CATALOG_PATH) {
            match catalog.overlay(&layer) {
                Ok(()) => loaded = true,
                Err(error) => log::warn!("skipping sound list: {error}"),
            }
        }
        for namespace in files.namespaces() {
            for layer in files.read_layers(&format!("{namespace}/sounds.json")) {
                if let Err(error) = catalog.overlay_in(Some(&namespace), &layer) {
                    log::warn!("skipping the sound list of {namespace}: {error}");
                }
            }
        }
        catalog.events.retain(|_, event| {
            event.variants.retain(|variant| {
                variant.redirect || files.has(&format!("{SOUND_PREFIX}{}.ogg", variant.name))
            });
            !event.variants.is_empty()
        });
        loaded.then_some(catalog)
    }

    pub fn overlay(&mut self, json: &[u8]) -> Result<(), CatalogError> {
        self.overlay_in(None, json)
    }

    /// Adds a list whose event names are in `namespace` (`None`: `minecraft`).
    fn overlay_in(&mut self, namespace: Option<&str>, json: &[u8]) -> Result<(), CatalogError> {
        let raw: HashMap<String, RawEvent> = serde_json::from_slice(json)?;
        if raw.len() > MAX_EVENTS
            || self.events.len()
                + raw
                    .keys()
                    .filter(|name| !self.events.contains_key(*name))
                    .count()
                > MAX_EVENTS
        {
            return Err(CatalogError::TooManyEvents);
        }
        for (name, event) in raw {
            let name = match namespace {
                Some(namespace) => format!("{namespace}:{name}"),
                None => bare(&name).to_string(),
            };
            let category = match event.category.as_deref() {
                Some(name) => match Category::from_name(name) {
                    Some(category) => category,
                    None => continue,
                },
                None => Category::Master,
            };
            let variants: Vec<Variant> = event
                .sounds
                .into_iter()
                .take(MAX_VARIANTS)
                .map(|sound| match sound {
                    RawSound::Name(name) => Variant {
                        name: bare(&name).to_string(),
                        volume: 1.0,
                        pitch: 1.0,
                        weight: 1,
                        stream: false,
                        redirect: false,
                        attenuation: DEFAULT_ATTENUATION,
                    },
                    RawSound::Full(full) => Variant {
                        name: bare(&full.name).to_string(),
                        volume: finite_or(full.volume, 1.0),
                        pitch: finite_or(full.pitch, 1.0),
                        weight: full.weight.unwrap_or(1).max(1),
                        stream: full.stream.unwrap_or(false),
                        redirect: full.kind.as_deref() == Some("event"),
                        attenuation: full
                            .attenuation_distance
                            .filter(|d| d.is_finite() && *d > 0.0)
                            .unwrap_or(DEFAULT_ATTENUATION),
                    },
                })
                .collect();
            if event.replace {
                self.events.remove(&name);
            }
            if variants.is_empty() {
                continue;
            }
            let entry = self.events.entry(name).or_insert_with(|| Event {
                category,
                subtitle: None,
                variants: Vec::new(),
            });
            if event.subtitle.is_some() {
                entry.subtitle = event.subtitle;
            }
            let remaining = MAX_VARIANTS - entry.variants.len();
            entry.variants.extend(variants.into_iter().take(remaining));
        }
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn event(&self, name: &str) -> Option<&Event> {
        self.events.get(bare(name))
    }

    /// What Show Subtitles needs of every event that has words: their language key, the
    /// category and how far a sound of volume 1 carries.
    pub fn captions(&self) -> HashMap<String, Caption> {
        self.events
            .iter()
            .filter_map(|(name, event)| {
                let caption = Caption {
                    key: event.subtitle.clone()?,
                    category: event.category,
                    attenuation: self.pick(name, 0.0)?.attenuation,
                };
                Some((name.clone(), caption))
            })
            .collect()
    }

    pub fn pick(&self, name: &str, roll: f32) -> Option<Picked> {
        self.pick_inner(name, roll, MAX_REDIRECTS)
    }

    fn pick_inner(&self, name: &str, roll: f32, redirects: u8) -> Option<Picked> {
        let event = self.events.get(bare(name))?;
        let total: u64 = event.variants.iter().map(|v| u64::from(v.weight)).sum();
        let roll = if roll.is_finite() {
            roll.clamp(0.0, 0.999_999)
        } else {
            0.0
        };
        let mut target = (roll * total as f32) as u64;
        let mut chosen = &event.variants[0];
        for variant in &event.variants {
            let weight = u64::from(variant.weight);
            if target < weight {
                chosen = variant;
                break;
            }
            target -= weight;
        }
        if chosen.redirect {
            if redirects == 0 {
                return None;
            }
            let mut inner = self.pick_inner(&chosen.name, roll, redirects - 1)?;
            inner.volume *= chosen.volume;
            inner.pitch *= chosen.pitch;
            return Some(inner);
        }
        Some(Picked {
            category: event.category,
            file: chosen.name.clone(),
            volume: chosen.volume,
            pitch: chosen.pitch,
            stream: chosen.stream,
            attenuation: chosen.attenuation,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
        "test.step": {"category": "neutral", "sounds": ["step/a", "step/b", "step/c"]},
        "test.weighted": {"category": "block", "sounds": [
            {"name": "w/light", "weight": 1},
            {"name": "w/heavy", "weight": 3, "volume": 0.5, "pitch": 2.0}
        ]},
        "test.music": {"category": "music", "sounds": [{"name": "m/one", "stream": true}]},
        "test.alias": {"category": "player", "sounds": [{"name": "test.step", "type": "event", "volume": 0.5}]},
        "test.loop": {"category": "player", "sounds": [{"name": "test.loop", "type": "event"}]},
        "test.bad": {"category": "unknown", "sounds": ["x"]},
        "test.empty": {"category": "block", "sounds": []}
    }"#;

    #[test]
    fn captions_are_the_events_with_words() {
        let catalog = Catalog::parse(
            br#"{"a.said": {"subtitle": "subtitles.a", "sounds": [
                    {"name": "a", "attenuation_distance": 48}]},
                 "a.mute": {"sounds": ["b"]}}"#,
        )
        .unwrap();
        let captions = catalog.captions();
        assert_eq!(captions.len(), 1);
        assert_eq!(captions["a.said"].key, "subtitles.a");
        assert_eq!(captions["a.said"].attenuation, 48.0);
    }

    fn catalog() -> Catalog {
        Catalog::parse(FIXTURE.as_bytes()).unwrap()
    }

    #[test]
    fn skips_unknown_categories_and_empty_events() {
        let catalog = catalog();
        assert_eq!(catalog.len(), 5);
        assert!(catalog.event("test.bad").is_none());
        assert!(catalog.event("test.empty").is_none());
    }

    #[test]
    fn picks_plain_variants_evenly() {
        let catalog = catalog();
        let files: Vec<String> = [0.0, 0.4, 0.9]
            .iter()
            .map(|&r| catalog.pick("test.step", r).unwrap().file)
            .collect();
        assert_eq!(files, ["step/a", "step/b", "step/c"]);
        assert_eq!(
            catalog.pick("test.step", 0.0).unwrap().category,
            Category::Neutral
        );
    }

    #[test]
    fn honours_weight_volume_and_pitch() {
        let catalog = catalog();
        assert_eq!(catalog.pick("test.weighted", 0.1).unwrap().file, "w/light");
        let heavy = catalog.pick("test.weighted", 0.5).unwrap();
        assert_eq!(heavy.file, "w/heavy");
        assert_eq!((heavy.volume, heavy.pitch), (0.5, 2.0));
        assert!(catalog.pick("test.music", 0.3).unwrap().stream);
    }

    #[test]
    fn follows_event_redirects_and_stops_loops() {
        let catalog = catalog();
        let picked = catalog.pick("test.alias", 0.0).unwrap();
        assert_eq!(picked.file, "step/a");
        assert_eq!(picked.volume, 0.5);
        assert!(catalog.pick("test.loop", 0.0).is_none());
        assert!(catalog.pick("missing", 0.0).is_none());
    }

    #[test]
    fn accepts_the_minecraft_namespace_everywhere() {
        let catalog = Catalog::parse(
            br#"{
            "entity.zombie.hurt": {"category": "hostile", "sounds": ["mob/zombie/hurt1"]},
            "entity.zombie.alias": {"category": "hostile", "sounds": [
                {"name": "minecraft:entity.zombie.hurt", "type": "event"}
            ]},
            "minecraft:block.stone.step": {"category": "block", "sounds": [
                {"name": "minecraft:step/stone1"}
            ]}
        }"#,
        )
        .unwrap();
        let hurt = catalog.pick("minecraft:entity.zombie.hurt", 0.0).unwrap();
        assert_eq!(hurt.file, "mob/zombie/hurt1");
        assert_eq!(
            catalog.pick("entity.zombie.alias", 0.0).unwrap().file,
            "mob/zombie/hurt1"
        );
        assert_eq!(
            catalog
                .pick("minecraft:block.stone.step", 0.0)
                .unwrap()
                .file,
            "step/stone1"
        );
        assert!(catalog.event("block.stone.step").is_some());
    }

    #[test]
    fn survives_odd_rolls() {
        let catalog = catalog();
        assert!(catalog.pick("test.step", f32::NAN).is_some());
        assert!(catalog.pick("test.step", 7.0).is_some());
        assert!(catalog.pick("test.step", -1.0).is_some());
    }

    #[test]
    fn rejects_garbage() {
        assert!(Catalog::parse(b"[]").is_err());
        assert!(Catalog::parse(b"{\"a\": 3}").is_err());
    }

    #[test]
    fn parses_the_modern_shape_without_categories() {
        let catalog = Catalog::parse(
            br#"{
            "block.stone.break": {"sounds": ["dig/stone1", "dig/stone2"],
                "subtitle": "subtitles.block.generic.break"},
            "entity.creeper.death": {"sounds": [{"name": "mob/creeper/death", "weight": 2},
                {"name": "mob/creeper/say", "weight": 1, "volume": 4.0, "pitch": 0.5}]},
            "block.chest.open": {"sounds": [{"name": "block/chest/open", "attenuation_distance": 12}]},
            "music.game": {"sounds": [{"name": "music/game/hal1", "stream": true}]}
        }"#,
        )
        .unwrap();
        let stone = catalog.pick("block.stone.break", 0.9).unwrap();
        assert_eq!(stone.file, "dig/stone2");
        assert_eq!(stone.category, Category::Master);
        assert_eq!((stone.volume, stone.pitch), (1.0, 1.0));
        let heavy = catalog.pick("entity.creeper.death", 0.99).unwrap();
        assert_eq!(heavy.file, "mob/creeper/say");
        assert_eq!((heavy.volume, heavy.pitch), (4.0, 0.5));
        assert!(catalog.pick("music.game", 0.0).unwrap().stream);
        assert!(catalog.event("block.chest.open").is_some());
    }

    #[test]
    fn entries_carry_their_attenuation_distance() {
        let catalog = Catalog::parse(
            br#"{
            "a": {"sounds": [{"name": "a1", "attenuation_distance": 64}, "a2"]},
            "b": {"sounds": [{"name": "a", "type": "event", "attenuation_distance": 9}]}
        }"#,
        )
        .unwrap();
        assert_eq!(catalog.pick("a", 0.0).unwrap().attenuation, 64.0);
        assert_eq!(catalog.pick("a", 0.9).unwrap().attenuation, 16.0);
        assert_eq!(catalog.pick("b", 0.0).unwrap().attenuation, 64.0);
    }

    #[test]
    fn malformed_entries_fail_cleanly() {
        assert!(Catalog::parse(br#"{"x": {"sounds": [{"volume": 1.0}]}}"#).is_err());
        assert!(Catalog::parse(br#"{"x": {"sounds": [3]}}"#).is_err());
        assert!(Catalog::parse(br#"{"x": {"sounds": [{"name": "a", "weight": -1}]}}"#).is_err());
    }
    #[test]
    fn resource_packs_append_replace_and_disable_events() {
        let mut catalog = catalog();
        catalog
            .overlay(
                br#"{
            "test.step": {"sounds": ["step/extra"]},
            "test.weighted": {"replace": true, "category": "block", "sounds": ["replacement"]},
            "test.music": {"replace": true, "sounds": []},
            "test.new": {"sounds": ["new"]}
        }"#,
            )
            .unwrap();
        assert_eq!(catalog.pick("test.step", 0.99).unwrap().file, "step/extra");
        assert_eq!(
            catalog.pick("test.step", 0.0).unwrap().category,
            Category::Neutral
        );
        assert_eq!(
            catalog.pick("test.weighted", 0.0).unwrap().file,
            "replacement"
        );
        assert!(catalog.pick("test.music", 0.0).is_none());
        assert_eq!(
            catalog.pick("test.new", 0.0).unwrap().category,
            Category::Master
        );
    }

    struct List(&'static str);

    impl SoundFiles for List {
        fn read(&self, path: &str) -> Option<Vec<u8>> {
            (path == CATALOG_PATH).then(|| self.0.as_bytes().to_vec())
        }
    }

    #[test]
    fn loading_plain_files_is_parsing_their_list() {
        let loaded = Catalog::load(&List(FIXTURE)).unwrap();
        assert_eq!(loaded.events, catalog().events);
        assert!(Catalog::load(&List("no list")).is_none());
    }
}
