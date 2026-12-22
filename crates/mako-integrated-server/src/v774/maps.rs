//! Map ids of a world. A map that is zoomed out on a crafting table is a new map with a new id,
//! one scale up. The integrated server draws no map pictures, so a map is only its scale here.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::save::{SaveError, write_atomic};

const MAP_FILE: &str = "maps.json";
const MAX_MAPS: usize = 4096;
const MAX_BYTES: u64 = 256 * 1024;
const MAX_SCALE: i8 = 4;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapStore {
    next_id: i32,
    scales: BTreeMap<i32, i8>,
    #[serde(skip)]
    full_logged: bool,
}

impl MapStore {
    /// A map at the largest scale cannot be zoomed out again.
    pub fn can_zoom_out(&self, id: i32) -> bool {
        self.scale(id).unwrap_or(0) < MAX_SCALE
    }

    /// The id of a new map one scale larger than `from`.
    pub fn zoom_out(&mut self, from: i32) -> i32 {
        let scale = self
            .scale(from)
            .unwrap_or(0)
            .saturating_add(1)
            .min(MAX_SCALE);
        let id = self.next_id;
        self.next_id = id.saturating_add(1);
        if self.scales.len() < MAX_MAPS {
            self.scales.insert(id, scale);
        } else if !self.full_logged {
            self.full_logged = true;
            log::warn!("over {MAX_MAPS} zoomed maps: the scale of further ones is not kept");
        }
        id
    }

    pub fn scale(&self, id: i32) -> Option<i8> {
        self.scales.get(&id).copied()
    }

    /// A damaged map file is kept as `maps.json.damaged` and the ids start over.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(MAP_FILE);
        let read = fs::metadata(&path).and_then(|meta| {
            if meta.len() > MAX_BYTES {
                return Err(io::Error::other("it is too large"));
            }
            serde_json::from_slice::<Self>(&fs::read(&path)?).map_err(io::Error::other)
        });
        match read {
            Ok(store) if store.is_valid() => store,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            _ => {
                log::error!("map file {} is damaged; keeping it aside", path.display());
                if let Err(error) = fs::rename(&path, path.with_extension("json.damaged")) {
                    log::error!("cannot move the damaged map file aside: {error}");
                }
                Self::default()
            }
        }
    }

    fn is_valid(&self) -> bool {
        self.next_id >= 0
            && self.scales.len() <= MAX_MAPS
            && self.scales.values().all(|s| (0..=MAX_SCALE).contains(s))
    }

    pub fn save(&self, dir: &Path) -> Result<(), SaveError> {
        if self.next_id == 0 {
            return Ok(());
        }
        let bytes = serde_json::to_vec(self)
            .map_err(|_| SaveError::damaged("map file", "it cannot be written"))?;
        write_atomic(&dir.join(MAP_FILE), &bytes, "map file")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoomed_maps_get_new_ids_and_keep_their_scale_across_saves() {
        let dir = std::env::temp_dir().join(format!("mako-maps-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut store = MapStore::default();
        assert_eq!(store.zoom_out(100), 0);
        assert_eq!(store.zoom_out(0), 1);
        assert_eq!((store.scale(0), store.scale(1)), (Some(1), Some(2)));
        store.save(&dir).unwrap();
        assert_eq!(MapStore::load(&dir), store);
        fs::write(dir.join(MAP_FILE), b"{\"next_id\":-1,\"scales\":{}}").unwrap();
        assert_eq!(MapStore::load(&dir), MapStore::default());
        fs::remove_dir_all(&dir).unwrap();
    }
}
