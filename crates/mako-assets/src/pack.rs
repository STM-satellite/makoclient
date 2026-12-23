use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::Value;
use zip::ZipArchive;

use crate::{Error, Image, MAX_ENTRY_BYTES, MinecraftDir, Result, decode_png_limited};

const MAX_PACKS: usize = 512;
const MAX_PACK_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: usize = 65_536;
const MAX_DEPTH: usize = 32;
const MAX_METADATA_BYTES: u64 = 256 * 1024;
const MAX_ICON_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ICON_EDGE: u32 = 1024;
const THUMBNAIL_EDGE: u32 = 32;
const META: &str = "pack.mcmeta";
const ICON: &str = "pack.png";

trait ArchiveReader: Read + Seek + Send {}
impl<R: Read + Seek + Send> ArchiveReader for R {}

enum Source {
    Folder(PathBuf),
    Zip(Mutex<ZipArchive<Box<dyn ArchiveReader>>>),
}

struct PackFiles {
    source: Source,
    names: HashSet<String>,
    size: u64,
}

#[derive(Clone)]
pub struct ResourcePack {
    pub name: String,
    pub description: String,
    pub format: u32,
    /// The oldest and newest format the pack says it is for, as `(major, minor)`.
    pub formats: Option<((u32, u32), (u32, u32))>,
    pub icon: Option<Arc<Image>>,
    files: Arc<PackFiles>,
}

impl std::fmt::Debug for ResourcePack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResourcePack")
            .field("name", &self.name)
            .field("format", &self.format)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Metadata {
    pack: PackInfo,
}

#[derive(Deserialize)]
struct PackInfo {
    /// Packs for 1.21.8 and older. Newer packs name `min_format` (a number or `[major, minor]`).
    #[serde(default)]
    pack_format: Option<u32>,
    #[serde(default)]
    min_format: Option<Value>,
    #[serde(default)]
    max_format: Option<Value>,
    #[serde(default)]
    supported_formats: Option<Value>,
    description: Value,
}

impl PackInfo {
    fn format(&self) -> u32 {
        let number = |value: &Value| value.as_u64().and_then(|n| u32::try_from(n).ok());
        self.pack_format
            .or_else(|| match self.min_format.as_ref()? {
                Value::Array(parts) => number(parts.first()?),
                other => number(other),
            })
            .unwrap_or(0)
    }

    /// The fields and their shapes are those of the Minecraft Wiki's "Pack.mcmeta" page:
    /// `min_format` and `max_format`, `supported_formats` (a number, `[min, max]` or
    /// `{min_inclusive, max_inclusive}`) and `pack_format`. Which wins when a pack has several
    /// is our choice, in that order.
    fn formats(&self) -> Option<((u32, u32), (u32, u32))> {
        let number = |value: &Value| value.as_u64().and_then(|n| u32::try_from(n).ok());
        let version = |value: &Value, minor: u32| match value {
            Value::Array(parts) => Some((
                number(parts.first()?)?,
                parts.get(1).and_then(number).unwrap_or(minor),
            )),
            other => Some((number(other)?, minor)),
        };
        let range = |low: &Value, high: &Value| Some((version(low, 0)?, version(high, u32::MAX)?));
        if let Some(low) = &self.min_format {
            return range(low, self.max_format.as_ref().unwrap_or(low));
        }
        match &self.supported_formats {
            Some(Value::Array(ends)) => range(ends.first()?, ends.get(1)?),
            Some(Value::Object(ends)) => {
                range(ends.get("min_inclusive")?, ends.get("max_inclusive")?)
            }
            Some(one) => range(one, one),
            None => {
                let format = self.pack_format?;
                Some(((format, 0), (format, u32::MAX)))
            }
        }
    }
}

impl MinecraftDir {
    pub fn resource_pack_dir(&self) -> PathBuf {
        self.root().join("resourcepacks")
    }

    /// The packs in the folder, in the order the file system lists them: the real client shows its
    /// available packs in the order `File.listFiles` returns, which is the same `readdir` order
    /// on Linux and macOS and the directory order on Windows.
    pub fn resource_packs(&self) -> Result<Vec<ResourcePack>> {
        let entries = match fs::read_dir(self.resource_pack_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut packs = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if !path.is_dir() && !is_zip(&path) {
                continue;
            }
            match ResourcePack::open(&path) {
                Ok(pack) => packs.push(pack),
                Err(error) => log::warn!("cannot open resource pack {}: {error}", path.display()),
            }
            if packs.len() == MAX_PACKS {
                break;
            }
        }
        Ok(packs)
    }
}

impl ResourcePack {
    pub fn open(path: &Path) -> Result<Self> {
        let name = path
            .file_name()
            .ok_or(Error::InvalidResourcePack("missing pack name"))?
            .to_string_lossy()
            .into_owned();
        if path.is_dir() {
            let root = path.canonicalize()?;
            let mut names = HashSet::new();
            for entry in [META, ICON] {
                let candidate = root.join(entry);
                if candidate
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.is_file())
                {
                    names.insert(entry.to_string());
                }
            }
            let assets = root.join("assets");
            if assets.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
                list_folder(&root, &assets, 1, &mut names)?;
            }
            Self::from_files(
                name,
                PackFiles {
                    source: Source::Folder(root),
                    names,
                    size: 0,
                },
            )
        } else if is_zip(path) {
            let file = File::open(path)?;
            Self::open_archive(
                name,
                file.metadata()?.len(),
                BufReader::with_capacity(64 * 1024, file),
            )
        } else {
            Err(Error::InvalidResourcePack(
                "expected a ZIP archive or folder",
            ))
        }
    }

    /// The size of the ZIP archive held in memory; 0 for a folder.
    pub fn archive_size(&self) -> u64 {
        match self.files.source {
            Source::Zip(_) => self.files.size,
            Source::Folder(_) => 0,
        }
    }

    pub fn from_zip(name: String, bytes: Vec<u8>) -> Result<Self> {
        Self::open_archive(name, bytes.len() as u64, Cursor::new(bytes))
    }

    fn open_archive(name: String, size: u64, reader: impl ArchiveReader + 'static) -> Result<Self> {
        if size > MAX_PACK_BYTES {
            return Err(Error::InvalidResourcePack("ZIP archive is too large"));
        }
        let archive = ZipArchive::new(Box::new(reader) as Box<dyn ArchiveReader>)?;
        if archive.len() > MAX_ENTRIES {
            return Err(Error::InvalidResourcePack("too many ZIP entries"));
        }
        let names = archive
            .file_names()
            .filter_map(std::result::Result::ok)
            .filter(|name| valid_path(name))
            .map(|name| name.into_owned())
            .collect();
        Self::from_files(
            name,
            PackFiles {
                source: Source::Zip(Mutex::new(archive)),
                names,
                size,
            },
        )
    }

    fn from_files(name: String, files: PackFiles) -> Result<Self> {
        let bytes = files.read(META, MAX_METADATA_BYTES)?;
        let metadata: Metadata = serde_json::from_slice(&bytes)?;
        let description = description(&metadata.pack.description);
        let icon = files
            .read(ICON, MAX_ICON_BYTES)
            .and_then(|bytes| decode_png_limited(&bytes, MAX_ICON_EDGE))
            .ok()
            .map(|image| Arc::new(thumbnail(image)));
        Ok(Self {
            name,
            description,
            format: metadata.pack.format(),
            formats: metadata.pack.formats(),
            icon,
            files: Arc::new(files),
        })
    }

    /// `pack.png` at its own size; `icon` is a small thumbnail of it.
    pub fn full_icon(&self) -> Option<Image> {
        self.files
            .read(ICON, MAX_ICON_BYTES)
            .and_then(|bytes| decode_png_limited(&bytes, MAX_ICON_EDGE))
            .ok()
    }

    pub(crate) fn contains(&self, path: &str) -> bool {
        self.files.names.contains(path)
    }

    pub(crate) fn read(&self, path: &str) -> Result<Vec<u8>> {
        self.files.read(path, MAX_ENTRY_BYTES)
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.files.names.iter().map(String::as_str)
    }
}

impl PackFiles {
    fn read(&self, name: &str, max: u64) -> Result<Vec<u8>> {
        if !self.names.contains(name) {
            return Err(Error::MissingFile(name.to_string()));
        }
        match &self.source {
            Source::Folder(root) => {
                let path = root.join(name);
                let file = File::open(&path)?;
                let meta = file.metadata()?;
                if !meta.is_file() {
                    return Err(Error::MissingFile(name.to_string()));
                }
                read_entry(file, meta.len(), max, name)
            }
            Source::Zip(archive) => {
                let mut archive = archive
                    .lock()
                    .map_err(|_| Error::InvalidResourcePack("ZIP reader unavailable"))?;
                let entry = archive.by_name(name)?;
                if !entry.is_file() || entry.is_symlink() {
                    return Err(Error::MissingFile(name.to_string()));
                }
                let size = entry.size();
                read_entry(entry, size, max, name)
            }
        }
    }
}

fn thumbnail(image: Image) -> Image {
    if image.width <= THUMBNAIL_EDGE && image.height <= THUMBNAIL_EDGE {
        return image;
    }
    let width = image.width.min(THUMBNAIL_EDGE);
    let height = image.height.min(THUMBNAIL_EDGE);
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let offset =
                ((y * image.height / height) * image.width + x * image.width / width) as usize * 4;
            rgba.extend_from_slice(&image.rgba[offset..offset + 4]);
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

pub(crate) fn append_layer(layers: &mut Vec<Vec<u8>>, layer: Result<Vec<u8>>) -> Result<()> {
    match layer {
        Ok(bytes) => {
            let len = layers.iter().map(Vec::len).sum::<usize>() + bytes.len();
            if len > MAX_ENTRY_BYTES as usize {
                return Err(Error::InvalidResourcePack(
                    "combined resource layers are too large",
                ));
            }
            layers.push(bytes);
        }
        Err(Error::MissingFile(_)) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

pub(crate) fn read_entry(entry: impl Read, size: u64, limit: u64, name: &str) -> Result<Vec<u8>> {
    if size > limit {
        return Err(Error::AssetTooLarge(name.to_string()));
    }
    let mut bytes = Vec::with_capacity(size as usize);
    entry.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(Error::AssetTooLarge(name.to_string()));
    }
    Ok(bytes)
}

fn list_folder(root: &Path, dir: &Path, depth: usize, names: &mut HashSet<String>) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(Error::InvalidResourcePack("asset directories are too deep"));
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            list_folder(root, &path, depth + 1, names)?;
        } else if kind.is_file()
            && let Ok(relative) = path.strip_prefix(root)
            && let Some(name) = relative.to_str()
        {
            let name = name.replace(std::path::MAIN_SEPARATOR, "/");
            if valid_path(&name) {
                names.insert(name);
            }
        }
        if names.len() > MAX_ENTRIES {
            return Err(Error::InvalidResourcePack("too many assets"));
        }
    }
    Ok(())
}

fn valid_path(path: &str) -> bool {
    path.len() <= 1024
        && !path.contains(['\\', ':', '\0'])
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn is_zip(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
}

fn description(value: &Value) -> String {
    fn append(value: &Value, out: &mut String) {
        match value {
            Value::String(text) => out.push_str(text),
            Value::Array(parts) => parts.iter().for_each(|part| append(part, out)),
            Value::Object(component) => {
                if let Some(text) = component.get("text").or_else(|| component.get("translate")) {
                    append(text, out);
                }
                if let Some(extra) = component.get("extra") {
                    append(extra, out);
                }
            }
            _ => {}
        }
    }
    let mut out = String::new();
    append(value, &mut out);
    out.chars().take(512).collect()
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn entries_that_could_leave_the_pack_are_refused() {
        for bad in [
            "../x.png",
            "assets/../../x.png",
            "/etc/passwd",
            "assets//x.png",
            "./x.png",
            "assets\\x.png",
            "C:evil.png",
            "a\0b",
        ] {
            assert!(!valid_path(bad), "{bad}");
        }
        assert!(valid_path("assets/minecraft/textures/block/stone.png"));
    }

    #[test]
    fn the_formats_a_pack_is_for() {
        let formats = |json: &str| serde_json::from_str::<PackInfo>(json).unwrap().formats();
        let all = u32::MAX;
        assert_eq!(
            formats(r#"{"pack_format":34,"description":"x"}"#),
            Some(((34, 0), (34, all)))
        );
        assert_eq!(
            formats(r#"{"min_format":[69,0],"max_format":75,"description":"x"}"#),
            Some(((69, 0), (75, all)))
        );
        assert_eq!(
            formats(r#"{"pack_format":34,"supported_formats":[34,75],"description":"x"}"#),
            Some(((34, 0), (75, all)))
        );
        assert_eq!(
            formats(
                r#"{"supported_formats":{"min_inclusive":1,"max_inclusive":2},"description":"x"}"#
            ),
            Some(((1, 0), (2, all)))
        );
        assert_eq!(formats(r#"{"description":"x"}"#), None);
    }

    #[test]
    fn format_comes_from_pack_format_or_min_format() {
        let info: PackInfo =
            serde_json::from_str(r#"{"pack_format":34,"description":"x"}"#).unwrap();
        assert_eq!(info.format(), 34);
        let info: PackInfo =
            serde_json::from_str(r#"{"min_format":75,"max_format":75,"description":"x"}"#).unwrap();
        assert_eq!(info.format(), 75);
        let info: PackInfo =
            serde_json::from_str(r#"{"min_format":[75,1],"max_format":[75,1],"description":"x"}"#)
                .unwrap();
        assert_eq!(info.format(), 75);
    }
}
