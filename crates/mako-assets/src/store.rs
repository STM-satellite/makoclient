use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;

use serde::Deserialize;

use crate::{Error, MinecraftDir, ResourcePack, Result, pack};

const MAX_INDEX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_OBJECT_BYTES: u64 = 128 * 1024 * 1024;
const MAX_OBJECTS: usize = 1 << 18;
const HASH_LEN: usize = 40;

#[derive(Deserialize)]
struct RawIndex {
    objects: HashMap<String, RawObject>,
}

#[derive(Deserialize)]
struct RawObject {
    hash: String,
}

#[derive(Debug, Clone)]
pub struct AssetStore {
    objects_dir: PathBuf,
    hashes: HashMap<String, String>,
    packs: Vec<ResourcePack>,
}

impl MinecraftDir {
    pub fn asset_store(&self, index: &str) -> Result<AssetStore> {
        let valid = !index.is_empty()
            && !index.contains(['/', '\\', '\0'])
            && index != "."
            && index != "..";
        if !valid {
            return Err(Error::VersionNotInstalled(index.to_string()));
        }
        let assets = self.root().join("assets");
        let path = assets.join("indexes").join(format!("{index}.json"));
        if !path.is_file() {
            return Err(Error::MissingFile(path.display().to_string()));
        }
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(MAX_INDEX_BYTES)
            .read_to_end(&mut bytes)?;
        AssetStore::from_index(&bytes, assets.join("objects"))
    }
}

impl AssetStore {
    pub fn from_index(index_json: &[u8], objects_dir: PathBuf) -> Result<Self> {
        let raw: RawIndex = serde_json::from_slice(index_json)
            .map_err(|e| Error::UnsupportedImage(format!("asset index: {e}")))?;
        if raw.objects.len() > MAX_OBJECTS {
            return Err(Error::UnsupportedImage("asset index is too large".into()));
        }
        let hashes = raw
            .objects
            .into_iter()
            .filter(|(_, o)| is_hash(&o.hash))
            .map(|(name, o)| (name, o.hash.to_ascii_lowercase()))
            .collect();
        Ok(Self {
            objects_dir,
            hashes,
            packs: Vec::new(),
        })
    }

    pub fn with_packs(mut self, packs: Vec<ResourcePack>) -> Self {
        self.packs = packs;
        self
    }

    pub fn contains(&self, name: &str) -> bool {
        self.hashes.contains_key(name)
            || (!self.packs.is_empty()
                && self
                    .packs
                    .iter()
                    .any(|pack| pack.contains(&format!("assets/{name}"))))
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        if !self.packs.is_empty() {
            let path = format!("assets/{name}");
            for pack in self.packs.iter().rev().filter(|pack| pack.contains(&path)) {
                match pack.read(&path) {
                    Err(Error::MissingFile(_)) => {}
                    layer => return layer,
                }
            }
        }
        self.read_base(name)
    }

    pub fn read_layers(&self, name: &str) -> Result<Vec<Vec<u8>>> {
        let mut layers = Vec::new();
        pack::append_layer(&mut layers, self.read_base(name))?;
        let path = format!("assets/{name}");
        for pack in self.packs.iter().filter(|pack| pack.contains(&path)) {
            pack::append_layer(&mut layers, pack.read(&path))?;
        }
        Ok(layers)
    }

    /// The namespaces besides `minecraft` for which a pack has the file `name`, sorted.
    pub fn pack_namespaces(&self, name: &str) -> Vec<String> {
        let mut found: Vec<String> = self
            .packs
            .iter()
            .flat_map(ResourcePack::names)
            .filter_map(|path| path.strip_prefix("assets/")?.split_once('/'))
            .filter(|(namespace, file)| *namespace != "minecraft" && *file == name)
            .map(|(namespace, _)| namespace.to_string())
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    fn read_base(&self, name: &str) -> Result<Vec<u8>> {
        let hash = self
            .hashes
            .get(name)
            .ok_or_else(|| Error::MissingFile(name.to_string()))?;
        let path = self.objects_dir.join(&hash[..2]).join(hash);
        let file = std::fs::File::open(path)?;
        if file.metadata()?.len() > MAX_OBJECT_BYTES {
            return Err(Error::UnsupportedImage(format!("{name} is too large")));
        }
        let mut bytes = Vec::new();
        file.take(MAX_OBJECT_BYTES).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
}

fn is_hash(hash: &str) -> bool {
    hash.len() == HASH_LEN && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mako-store-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn reads_objects_by_hash() {
        let dir = scratch("read");
        std::fs::create_dir_all(dir.join("assets/indexes")).unwrap();
        std::fs::create_dir_all(dir.join("assets/objects/01")).unwrap();
        std::fs::write(
            dir.join("assets/indexes/1.8.json"),
            format!(r#"{{"objects":{{"minecraft/sounds/a.ogg":{{"hash":"{HASH}","size":3}}}}}}"#),
        )
        .unwrap();
        std::fs::write(dir.join("assets/objects/01").join(HASH), b"abc").unwrap();
        let store = MinecraftDir::at(&dir).asset_store("1.8").unwrap();
        assert!(store.contains("minecraft/sounds/a.ogg"));
        assert_eq!(store.read("minecraft/sounds/a.ogg").unwrap(), b"abc");
        assert!(matches!(
            store.read("minecraft/sounds/none.ogg"),
            Err(Error::MissingFile(_))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_bad_hashes_and_index_names() {
        let store = AssetStore::from_index(
            br#"{"objects":{"a":{"hash":"../../etc/passwd"},"b":{"hash":"zz"}}}"#,
            PathBuf::new(),
        )
        .unwrap();
        assert!(!store.contains("a"));
        assert!(!store.contains("b"));
        let dir = MinecraftDir::at(std::env::temp_dir());
        assert!(dir.asset_store("../x").is_err());
        assert!(AssetStore::from_index(b"nope", PathBuf::new()).is_err());
    }
}
