//! The text files under a pack's `shaders/` folder, read once into memory.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use crate::error::ShaderPackError;

const SOURCES_DIR: &str = "shaders/";
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ZIP_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 16_384;
const MAX_FOLDER_DEPTH: usize = 16;
const MAX_NAME: usize = 128;
/// Not text, so never worth reading.
const BINARY: [&str; 12] = [
    "png", "jpg", "jpeg", "tga", "gif", "bmp", "dds", "bin", "dat", "raw", "psd", "zip",
];

/// Keyed by the path below `shaders/`, with `/` between folders.
#[derive(Debug, Clone, Default)]
pub(crate) struct PackFiles {
    texts: BTreeMap<String, String>,
}

/// Resolves `path` below `base` (a `/`-separated folder, or empty). `None` if it leaves the root.
pub(crate) fn resolve(base: &str, path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let mut parts: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        base.split('/').filter(|part| !part.is_empty()).collect()
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part if part.contains([':', '\0']) => return None,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// A plain name inside the packs folder, never a path.
pub(crate) fn valid_pack_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn binary(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| BINARY.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

struct Reader<'a> {
    pack: &'a str,
    total: u64,
    files: PackFiles,
}

impl Reader<'_> {
    fn too_large(&self, what: &str) -> ShaderPackError {
        ShaderPackError::TooLarge {
            pack: self.pack.to_owned(),
            what: what.to_owned(),
        }
    }

    fn io(&self, source: std::io::Error) -> ShaderPackError {
        ShaderPackError::Io {
            pack: self.pack.to_owned(),
            source,
        }
    }

    fn zip(&self, source: zip::result::ZipError) -> ShaderPackError {
        ShaderPackError::Zip {
            pack: self.pack.to_owned(),
            source,
        }
    }

    fn outside(&self, path: &str) -> ShaderPackError {
        ShaderPackError::PathTraversal {
            pack: self.pack.to_owned(),
            path: path.to_owned(),
        }
    }

    fn add(&mut self, path: String, from: impl Read) -> Result<(), ShaderPackError> {
        let mut bytes = Vec::new();
        from.take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| self.io(error))?;
        self.total += bytes.len() as u64;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(self.too_large(&path));
        }
        if self.total > MAX_TOTAL_BYTES || self.files.texts.len() >= MAX_ENTRIES {
            return Err(self.too_large("shaders/"));
        }
        // Old packs have comments in all kinds of encodings.
        let text = String::from_utf8_lossy(&bytes).into_owned();
        self.files.texts.insert(path, text);
        Ok(())
    }

    fn folder(
        &mut self,
        root: &Path,
        dir: &Path,
        prefix: &str,
        depth: usize,
    ) -> Result<(), ShaderPackError> {
        if depth > MAX_FOLDER_DEPTH {
            return Err(self.too_large("the folder tree"));
        }
        let entries = std::fs::read_dir(dir).map_err(|error| self.io(error))?;
        for entry in entries {
            let entry = entry.map_err(|error| self.io(error))?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let path = format!("{prefix}{name}");
            let real = entry
                .path()
                .canonicalize()
                .map_err(|error| self.io(error))?;
            if !real.starts_with(root) {
                return Err(self.outside(&path));
            }
            if real.is_dir() {
                self.folder(root, &real, &format!("{path}/"), depth + 1)?;
            } else if real.is_file() && !binary(&path) {
                let file = File::open(&real).map_err(|error| self.io(error))?;
                self.add(path, file)?;
            }
        }
        Ok(())
    }

    fn archive(&mut self, path: &Path) -> Result<(), ShaderPackError> {
        let file = File::open(path).map_err(|error| self.io(error))?;
        if file.metadata().map_err(|error| self.io(error))?.len() > MAX_ZIP_BYTES {
            return Err(self.too_large("the archive"));
        }
        let mut zip =
            zip::ZipArchive::new(BufReader::new(file)).map_err(|error| self.zip(error))?;
        if zip.len() > MAX_ENTRIES {
            return Err(self.too_large("the archive"));
        }
        let mut names = Vec::with_capacity(zip.len());
        for index in 0..zip.len() {
            let entry = zip.by_index(index).map_err(|error| self.zip(error))?;
            let name = entry
                .name()
                .map_err(|error| self.zip(error))?
                .replace('\\', "/");
            if name.starts_with('/') || name.split('/').any(|p| p == ".." || p.contains(':')) {
                return Err(self.outside(&name));
            }
            if entry.is_file() {
                names.push((index, name));
            }
        }
        // Some archives have everything in one more folder.
        let root = names
            .iter()
            .filter_map(|(_, name)| {
                if name.starts_with(SOURCES_DIR) {
                    return Some("");
                }
                let at = name.find("/shaders/")?;
                name.get(..=at)
            })
            .min_by_key(|root| root.len())
            .unwrap_or("")
            .to_owned();
        let root = format!("{root}{SOURCES_DIR}");
        for (index, name) in names {
            let Some(path) = name.strip_prefix(&root).filter(|path| !binary(path)) else {
                continue;
            };
            let entry = zip.by_index(index).map_err(|error| self.zip(error))?;
            self.add(path.to_owned(), entry)?;
        }
        Ok(())
    }
}

impl PackFiles {
    pub fn open(path: &Path, pack: &str) -> Result<Self, ShaderPackError> {
        let mut reader = Reader {
            pack,
            total: 0,
            files: Self::default(),
        };
        if path.is_dir() {
            let root = path.canonicalize().map_err(|error| reader.io(error))?;
            let sources = root.join(SOURCES_DIR);
            if sources.is_dir() {
                reader.folder(&root, &sources, "", 0)?;
            }
        } else {
            reader.archive(path)?;
        }
        Ok(reader.files)
    }

    pub fn get(&self, path: &str) -> Option<&str> {
        self.texts.get(path).map(String::as_str)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.texts
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str()))
    }

    #[cfg(test)]
    pub fn from_texts(texts: &[(&str, &str)]) -> Self {
        Self {
            texts: texts
                .iter()
                .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn paths_stay_inside_the_pack() {
        assert_eq!(resolve("lib", "a.glsl").as_deref(), Some("lib/a.glsl"));
        assert_eq!(resolve("lib", "../a.glsl").as_deref(), Some("a.glsl"));
        assert_eq!(resolve("lib", "/x/./a.glsl").as_deref(), Some("x/a.glsl"));
        assert_eq!(resolve("lib", "../../a.glsl"), None);
        assert_eq!(resolve("", "/../a.glsl"), None);
        assert_eq!(resolve("", "C:/a.glsl"), None);
        for bad in ["", "..", "../x", "a/b", "a\\b", ".hidden", "C:x"] {
            assert!(!valid_pack_name(bad), "{bad:?}");
        }
        assert!(valid_pack_name("My Pack v1.2.zip"));
    }

    #[test]
    fn archives_are_read_and_checked() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("mako-shaderpack-{}.zip", std::process::id()));
        let write = |files: &[(&str, &str)]| -> Result<(), Box<dyn std::error::Error>> {
            let mut zip = zip::ZipWriter::new(File::create(&path)?);
            for (name, text) in files {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
                zip.write_all(text.as_bytes())?;
            }
            zip.finish()?;
            Ok(())
        };
        write(&[("Pack/shaders/final.fsh", "a"), ("Pack/readme.txt", "b")])?;
        let nested = PackFiles::open(&path, "p");
        write(&[("shaders/final.fsh", "a"), ("shaders/../../evil.fsh", "b")])?;
        let evil = PackFiles::open(&path, "p");
        std::fs::remove_file(&path)?;
        assert_eq!(nested?.iter().collect::<Vec<_>>(), [("final.fsh", "a")]);
        assert!(matches!(evil, Err(ShaderPackError::PathTraversal { .. })));
        Ok(())
    }
}
