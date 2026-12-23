//! The text files and pictures under a pack's `shaders/` folder, read once into memory.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Display;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::budget::{MAX_ERROR_BYTES, shorten_to};
use crate::error::ShaderPackError;

const SOURCES_DIR: &str = "shaders/";
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PNG_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PNG_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ZIP_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 16_384;
const MAX_FOLDER_DEPTH: usize = 16;
/// Entries of all folders together, files or not.
const MAX_FOLDER_ENTRIES: usize = 4 * MAX_ENTRIES;
const MAX_NAME: usize = 128;
/// Not text. Only PNG files are worth reading, for custom textures.
const BINARY: [&str; 12] = [
    "png", "jpg", "jpeg", "tga", "gif", "bmp", "dds", "bin", "dat", "raw", "psd", "zip",
];

/// Keyed by the path below `shaders/`, with `/` between folders.
#[derive(Debug, Clone, Default)]
pub(crate) struct PackFiles {
    texts: BTreeMap<String, String>,
    pngs: BTreeMap<String, Arc<[u8]>>,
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

fn is_png(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("png"))
}

fn binary(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| BINARY.iter().any(|known| ext.eq_ignore_ascii_case(known)))
}

struct Reader<'a> {
    pack: &'a str,
    total: u64,
    /// What was read of PNG files, also of those that were left out.
    png_total: u64,
    files: PackFiles,
    /// The folders walked so far, as real paths, so that links never bring one up twice.
    visited: HashSet<PathBuf>,
    /// Folder entries looked at, also those that are left out.
    seen: usize,
}

impl Reader<'_> {
    fn too_large(&self, what: &str) -> ShaderPackError {
        ShaderPackError::TooLarge {
            pack: self.pack.to_owned(),
            what: shorten_to(what.to_owned(), MAX_ERROR_BYTES),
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
            path: shorten_to(path.to_owned(), MAX_ERROR_BYTES),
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

    /// A pack works without its pictures, so one that is too large or cannot be read is only left out.
    fn add_png(&mut self, path: String, from: Result<impl Read, impl Display>) {
        let limit = MAX_PNG_BYTES.min(MAX_PNG_TOTAL_BYTES.saturating_sub(self.png_total));
        let mut bytes = Vec::new();
        let read = match from {
            Ok(from) => from
                .take(limit + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        self.png_total += bytes.len() as u64;
        let entries = self.files.texts.len() + self.files.pngs.len();
        let problem = match read {
            Err(error) => error,
            Ok(_) if bytes.len() as u64 > limit => "it is too large".to_owned(),
            Ok(_) if entries >= MAX_ENTRIES => "there are too many files".to_owned(),
            Ok(_) => {
                self.files.pngs.insert(path, bytes.into());
                return;
            }
        };
        log::warn!("{}: {path} is left out: {problem}", self.pack);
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
        let real = dir.canonicalize().map_err(|error| self.io(error))?;
        if !self.visited.insert(real) {
            log::warn!(
                "{}: {prefix} is left out: the pack has that folder already",
                self.pack
            );
            return Ok(());
        }
        let entries = std::fs::read_dir(dir).map_err(|error| self.io(error))?;
        for entry in entries {
            let entry = entry.map_err(|error| self.io(error))?;
            self.seen += 1;
            if self.seen > MAX_FOLDER_ENTRIES {
                return Err(self.too_large("the folder tree"));
            }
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
            } else if real.is_file() && is_png(&path) {
                self.add_png(path, File::open(&real));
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
            let Some(path) = name.strip_prefix(&root) else {
                continue;
            };
            if is_png(path) {
                self.add_png(path.to_owned(), zip.by_index(index));
                continue;
            }
            if binary(path) {
                continue;
            }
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
            png_total: 0,
            files: Self::default(),
            visited: HashSet::new(),
            seen: 0,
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

    /// A PNG file. `path` is below `shaders/` and may start with a `/`.
    pub fn read_bytes(&self, path: &str) -> Option<Arc<[u8]>> {
        self.pngs.get(&resolve("", path)?).cloned()
    }

    /// The text files.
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
            pngs: BTreeMap::new(),
        }
    }

    #[cfg(test)]
    pub fn with_bytes(mut self, path: &str, bytes: &[u8]) -> Self {
        self.pngs.insert(path.to_owned(), bytes.into());
        self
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

    fn check_pictures(files: &PackFiles) {
        let read = |path: &str| files.read_bytes(path);
        assert_eq!(read("textures/noise.png").as_deref(), Some(&[0, 255][..]));
        assert_eq!(read("/textures/noise.png"), read("textures/noise.png"));
        assert_eq!(read("lib/../Big.PNG").as_deref(), Some(&[1][..]));
        for missing in [
            "../shaders/textures/noise.png",
            "textures/huge.png",
            "textures/photo.jpg",
            "final.fsh",
            "gone.png",
        ] {
            assert_eq!(read(missing), None, "{missing}");
        }
        let texts: Vec<&str> = files.iter().map(|(path, _)| path).collect();
        assert_eq!(texts, ["final.fsh", "textures/noise.png.mcmeta"]);
        assert_eq!(files.get("textures/noise.png.mcmeta"), Some("{}"));
    }

    #[test]
    fn archives_keep_pictures() -> Result<(), Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("mako-pictures-{}.zip", std::process::id()));
        let write = |files: &[(&str, &[u8])]| -> Result<(), Box<dyn std::error::Error>> {
            let mut zip = zip::ZipWriter::new(File::create(&path)?);
            for (name, bytes) in files {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
                zip.write_all(bytes)?;
            }
            zip.finish()?;
            Ok(())
        };
        let huge = vec![0_u8; MAX_PNG_BYTES as usize + 1];
        write(&[
            ("Pack/pack.png", &[2]),
            ("Pack/shaders/final.fsh", b"a"),
            ("Pack/shaders/Big.PNG", &[1]),
            ("Pack/shaders/textures/huge.png", &huge),
            ("Pack/shaders/textures/noise.png", &[0, 255]),
            ("Pack/shaders/textures/noise.png.mcmeta", b"{}"),
            ("Pack/shaders/textures/photo.jpg", &[3]),
        ])?;
        let pack = PackFiles::open(&path, "p");
        write(&[
            ("shaders/final.fsh", b"a"),
            ("shaders/../../evil.png", b"b"),
        ])?;
        let evil = PackFiles::open(&path, "p");
        std::fs::remove_file(&path)?;
        check_pictures(&pack?);
        assert!(matches!(evil, Err(ShaderPackError::PathTraversal { .. })));
        Ok(())
    }

    #[test]
    fn folders_keep_pictures() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("mako-pictures-{}", std::process::id()));
        let pack = root.join("pack");
        let textures = pack.join("shaders/textures");
        std::fs::create_dir_all(&textures)?;
        std::fs::write(pack.join("shaders/final.fsh"), "a")?;
        std::fs::write(pack.join("shaders/Big.PNG"), [1_u8])?;
        std::fs::write(textures.join("noise.png"), [0_u8, 255])?;
        std::fs::write(textures.join("noise.png.mcmeta"), "{}")?;
        std::fs::write(textures.join("photo.jpg"), [3_u8])?;
        File::create(textures.join("huge.png"))?.set_len(MAX_PNG_BYTES + 1)?;
        let files = PackFiles::open(&pack, "p");
        #[cfg(unix)]
        let evil = {
            std::fs::write(root.join("evil.png"), [4_u8])?;
            std::os::unix::fs::symlink(root.join("evil.png"), textures.join("evil.png"))?;
            PackFiles::open(&pack, "p")
        };
        std::fs::remove_dir_all(&root)?;
        check_pictures(&files?);
        #[cfg(unix)]
        assert!(matches!(evil, Err(ShaderPackError::PathTraversal { .. })));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn folders_are_walked_once_whatever_links_to_them() -> Result<(), Box<dyn std::error::Error>> {
        // Review item 11: a folder with 8 links to itself was walked 8^16 times.
        let root = std::env::temp_dir().join(format!("mako-links-{}", std::process::id()));
        let shaders = root.join("shaders");
        let loop_dir = shaders.join("loop");
        std::fs::create_dir_all(&loop_dir)?;
        std::fs::write(shaders.join("final.fsh"), "void main() {}")?;
        std::fs::write(loop_dir.join("a.glsl"), "float a;")?;
        for n in 0..8 {
            std::os::unix::fs::symlink(".", loop_dir.join(format!("l{n}")))?;
        }
        std::os::unix::fs::symlink("..", loop_dir.join("up"))?;
        let started = std::time::Instant::now();
        let files = PackFiles::open(&root, "p");
        let took = started.elapsed();
        std::fs::remove_dir_all(&root)?;
        assert!(took < std::time::Duration::from_secs(5), "{took:?}");
        let files = files?;
        let paths: Vec<&str> = files.iter().map(|(path, _)| path).collect();
        assert_eq!(paths, ["final.fsh", "loop/a.glsl"]);
        Ok(())
    }

    #[test]
    fn pictures_have_limits_of_their_own() {
        let mut reader = Reader {
            pack: "p",
            total: 0,
            png_total: MAX_PNG_TOTAL_BYTES - 3,
            files: PackFiles::default(),
            visited: HashSet::new(),
            seen: 0,
        };
        let mut add = |path: &str, bytes: &'static [u8]| {
            reader.add_png(path.to_owned(), Ok::<_, std::io::Error>(bytes));
        };
        add("a.png", &[1, 2]);
        add("b.png", &[1, 2]);
        add("c.png", &[1]);
        reader.add_png("d.png".to_owned(), Err::<&[u8], _>("broken"));
        assert_eq!(reader.files.pngs.keys().collect::<Vec<_>>(), ["a.png"]);
        assert_eq!(reader.total, 0);
    }
}
