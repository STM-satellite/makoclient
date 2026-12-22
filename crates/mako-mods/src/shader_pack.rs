//! Shader packs on disk. Nothing here knows about a graphics API: a loader turns a pack into a [`ProgramSet`],
//! and the renderer builds its pipelines from that. Packs with a manifest are WGSL; OptiFine packs (GLSL) are
//! translated by `mako-shaderpack`.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mako_shaderpack::{CompileOptions, CompiledPack};
use serde::Deserialize;

pub const SHADER_PACKS_DIR: &str = "shaderpacks";
pub const MANIFEST: &str = "mako_pack.toml";
const SOURCES_DIR: &str = "shaders";
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_SOURCE_BYTES: u64 = 1024 * 1024;
const MAX_ZIP_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 16_384;
const MAX_PACKS: usize = 256;
const MAX_FILE_NAME: usize = 128;
const MAX_PACK_NAME_CHARS: usize = 64;
const COMPOSITES: [&str; 8] = [
    "composite",
    "composite1",
    "composite2",
    "composite3",
    "composite4",
    "composite5",
    "composite6",
    "composite7",
];

#[derive(Debug, thiserror::Error)]
pub enum ShaderPackError {
    #[error("cannot read the shader pack: {0}")]
    Io(#[from] std::io::Error),
    #[error("cannot open the shader pack: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("this is not a valid shader pack name")]
    BadName,
    #[error("the shader pack has no {MANIFEST}")]
    MissingManifest,
    #[error("{MANIFEST} is not valid: {0}")]
    Manifest(#[from] toml::de::Error),
    #[error("shader format \"{0}\" is not supported, use \"wgsl\"")]
    UnknownFormat(String),
    #[error("unknown shader pass \"{0}\"")]
    UnknownPass(String),
    #[error("shader pass \"{0}\" is listed twice")]
    DuplicatePass(&'static str),
    #[error("the shader pack has no \"final\" pass")]
    MissingFinal,
    #[error("shaders/{0}.wgsl is missing")]
    MissingSource(&'static str),
    #[error("{0} is too large")]
    TooLarge(String),
    #[error("{0} is not UTF-8 text")]
    NotText(String),
    /// An OptiFine pack; for an error in its source this reads `pack: file:line: message`.
    #[error(transparent)]
    Glsl(#[from] mako_shaderpack::ShaderPackError),
}

/// The passes in the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pass {
    Composite(u8),
    Final,
}

impl Pass {
    pub fn parse(name: &str) -> Option<Self> {
        if name == "final" {
            return Some(Self::Final);
        }
        let index = COMPOSITES.iter().position(|known| *known == name)?;
        u8::try_from(index).ok().map(Self::Composite)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Composite(n) => COMPOSITES[usize::from(n).min(COMPOSITES.len() - 1)],
            Self::Final => "final",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderLanguage {
    Wgsl,
    /// OptiFine's GLSL, translated: the programs are in [`ProgramSet::glsl`].
    Glsl,
}

/// A translated OptiFine pack. Two are equal if they come from the same load.
#[derive(Debug, Clone)]
pub struct GlslPack(Arc<CompiledPack>);

impl GlslPack {
    pub fn new(pack: CompiledPack) -> Self {
        Self(Arc::new(pack))
    }
}

impl std::ops::Deref for GlslPack {
    type Target = CompiledPack;

    fn deref(&self) -> &CompiledPack {
        &self.0
    }
}

impl PartialEq for GlslPack {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for GlslPack {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub pass: Pass,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetFormat {
    /// Whatever the world is drawn in.
    Scene,
    Rgba16Float,
    Depth32Float,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetSpec {
    pub name: &'static str,
    pub format: TargetFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetSet {
    pub scene_color: TargetSpec,
    pub ping: TargetSpec,
    pub depth: TargetSpec,
}

pub const NATIVE_TARGETS: TargetSet = TargetSet {
    scene_color: TargetSpec {
        name: "colortex0",
        format: TargetFormat::Scene,
    },
    ping: TargetSpec {
        name: "ping",
        format: TargetFormat::Rgba16Float,
    },
    depth: TargetSpec {
        name: "depthtex0",
        format: TargetFormat::Depth32Float,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UniformField {
    pub name: &'static str,
    pub offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UniformLayout {
    pub name: &'static str,
    pub size: usize,
    pub fields: &'static [UniformField],
}

const fn field(name: &'static str, offset: usize) -> UniformField {
    UniformField { name, offset }
}

/// Four `mat4x4<f32>`, then six `vec4<f32>`.
pub const NATIVE_UNIFORMS: UniformLayout = UniformLayout {
    name: "MakoPackGlobals",
    size: 352,
    fields: &[
        field("view", 0),
        field("view_inv", 64),
        field("proj", 128),
        field("proj_inv", 192),
        field("camera_pos", 256),
        field("render_origin", 272),
        field("screen_size", 288),
        field("time", 304),
        field("fog_color", 320),
        field("env", 336),
    ],
};

/// A loaded pack: its programs in run order (always ending in [`Pass::Final`]) and what they read and write.
/// For an OptiFine pack `programs` is empty and everything is in `glsl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramSet {
    pub name: String,
    pub version: String,
    pub language: ShaderLanguage,
    pub programs: Vec<Program>,
    pub targets: TargetSet,
    pub uniforms: UniformLayout,
    pub glsl: Option<GlslPack>,
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    version: String,
    format: String,
    passes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackEntry {
    /// The folder or `.zip` file name: what the settings store and [`load`] takes.
    pub file: String,
    pub label: String,
}

/// A plain name inside the packs folder, never a path.
pub fn valid_pack_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_FILE_NAME
        && !name.starts_with('.')
        && !name.contains("..")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn zip_stem(name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    extension.eq_ignore_ascii_case("zip").then_some(stem)
}

/// The packs in `dir`, by name. Packs that cannot be loaded are listed too, so that picking one says why.
pub fn discover(dir: &Path) -> Vec<PackEntry> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut packs: Vec<PackEntry> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let file = entry.file_name().into_string().ok()?;
            if !valid_pack_name(&file) {
                return None;
            }
            let path = entry.path();
            let label = if path.is_dir() {
                let pack = path.join(MANIFEST).is_file() || path.join(SOURCES_DIR).is_dir();
                pack.then(|| file.clone())?
            } else {
                zip_stem(&file)
                    .filter(|_| path.is_file())
                    .map(str::to_owned)?
            };
            Some(PackEntry { file, label })
        })
        .collect();
    packs.sort_by_cached_key(|pack| (pack.label.to_lowercase(), pack.file.clone()));
    packs.truncate(MAX_PACKS);
    packs
}

enum Files {
    Folder(PathBuf),
    Zip(Box<zip::ZipArchive<BufReader<File>>>),
}

impl Files {
    fn open(path: PathBuf) -> Result<Self, ShaderPackError> {
        if path.is_dir() {
            return Ok(Self::Folder(path));
        }
        let file = File::open(&path)?;
        let too_large = || ShaderPackError::TooLarge("the shader pack".into());
        if file.metadata()?.len() > MAX_ZIP_BYTES {
            return Err(too_large());
        }
        let archive = zip::ZipArchive::new(BufReader::new(file))?;
        if archive.len() > MAX_ZIP_ENTRIES {
            return Err(too_large());
        }
        Ok(Self::Zip(Box::new(archive)))
    }

    fn read(&mut self, name: &str, max: u64) -> Result<Option<String>, ShaderPackError> {
        let mut bytes = Vec::new();
        match self {
            Self::Folder(dir) => match File::open(dir.join(name)) {
                Ok(file) => file.take(max + 1).read_to_end(&mut bytes)?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error.into()),
            },
            Self::Zip(archive) => match archive.by_name(name) {
                Ok(entry) => entry.take(max + 1).read_to_end(&mut bytes)?,
                Err(zip::result::ZipError::FileNotFound) => return Ok(None),
                Err(error) => return Err(error.into()),
            },
        };
        if bytes.len() as u64 > max {
            return Err(ShaderPackError::TooLarge(name.to_string()));
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| ShaderPackError::NotText(name.to_string()))
    }

    fn has_glsl(&self) -> bool {
        let glsl = |name: &str| {
            name.strip_suffix(".fsh")
                .is_some_and(|name| mako_shaderpack::Program::parse(name).is_some())
        };
        match self {
            Self::Folder(dir) => std::fs::read_dir(dir.join(SOURCES_DIR)).is_ok_and(|entries| {
                entries
                    .filter_map(Result::ok)
                    .any(|entry| entry.file_name().to_str().is_some_and(glsl))
            }),
            Self::Zip(archive) => archive.file_names().filter_map(Result::ok).any(|path| {
                path.strip_prefix(SOURCES_DIR)
                    .and_then(|rest| rest.strip_prefix('/'))
                    .is_some_and(glsl)
            }),
        }
    }
}

fn parse_passes(names: &[String]) -> Result<Vec<Pass>, ShaderPackError> {
    let mut passes = Vec::with_capacity(names.len().min(COMPOSITES.len() + 1));
    for name in names {
        let pass = Pass::parse(name).ok_or_else(|| {
            ShaderPackError::UnknownPass(name.chars().take(MAX_PACK_NAME_CHARS).collect())
        })?;
        if passes.contains(&pass) {
            return Err(ShaderPackError::DuplicatePass(pass.name()));
        }
        passes.push(pass);
    }
    if !passes.contains(&Pass::Final) {
        return Err(ShaderPackError::MissingFinal);
    }
    passes.sort_unstable();
    Ok(passes)
}

fn load_glsl(dir: &Path, name: &str) -> Result<ProgramSet, ShaderPackError> {
    let pack = mako_shaderpack::load(dir, name)?.compile(&CompileOptions::from_env(dir))?;
    Ok(ProgramSet {
        name: pack.name.clone(),
        version: String::new(),
        language: ShaderLanguage::Glsl,
        programs: Vec::new(),
        targets: NATIVE_TARGETS,
        uniforms: NATIVE_UNIFORMS,
        glsl: Some(GlslPack::new(pack)),
    })
}

/// Loads the pack called `name` (a folder or a `.zip`) from the packs folder.
pub fn load(dir: &Path, name: &str) -> Result<ProgramSet, ShaderPackError> {
    if !valid_pack_name(name) {
        return Err(ShaderPackError::BadName);
    }
    let mut files = Files::open(dir.join(name))?;
    let Some(text) = files.read(MANIFEST, MAX_MANIFEST_BYTES)? else {
        return if files.has_glsl() {
            load_glsl(dir, name)
        } else {
            Err(ShaderPackError::MissingManifest)
        };
    };
    let manifest: Manifest = toml::from_str(&text)?;
    let short = |text: &str| -> String {
        text.chars()
            .filter(|c| !c.is_control())
            .take(MAX_PACK_NAME_CHARS)
            .collect()
    };
    if manifest.format != "wgsl" {
        return Err(ShaderPackError::UnknownFormat(short(&manifest.format)));
    }
    let mut programs = Vec::new();
    for pass in parse_passes(&manifest.passes)? {
        let file = format!("{SOURCES_DIR}/{}.wgsl", pass.name());
        let source = files
            .read(&file, MAX_SOURCE_BYTES)?
            .ok_or(ShaderPackError::MissingSource(pass.name()))?;
        programs.push(Program { pass, source });
    }
    Ok(ProgramSet {
        name: short(&manifest.name),
        version: short(&manifest.version),
        language: ShaderLanguage::Wgsl,
        programs,
        targets: NATIVE_TARGETS,
        uniforms: NATIVE_UNIFORMS,
        glsl: None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Write;

    use super::*;

    const GOOD: &str = "name = \"Glow\"\nversion = \"1.2\"\nformat = \"wgsl\"\npasses = [\"final\", \"composite1\", \"composite\"]\n";
    const SOURCES: [(&str, &str); 4] = [
        (MANIFEST, GOOD),
        ("shaders/composite.wgsl", "// first"),
        ("shaders/composite1.wgsl", "// second"),
        ("shaders/final.wgsl", "// last"),
    ];

    struct Packs(PathBuf);

    impl Packs {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("mako-shader-pack-{}-{test}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn folder(&self, name: &str, files: &[(&str, &str)]) {
            for (file, text) in files {
                let path = self.0.join(name).join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
        }

        fn zip(&self, name: &str, files: &[(&str, &str)]) {
            let mut zip = zip::ZipWriter::new(File::create(self.0.join(name)).unwrap());
            for (file, text) in files {
                zip.start_file(*file, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        }

        fn manifest(&self, text: &str) -> Result<ProgramSet, ShaderPackError> {
            self.folder("pack", &SOURCES);
            self.folder("pack", &[(MANIFEST, text)]);
            load(&self.0, "pack")
        }
    }

    impl Drop for Packs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn folders_and_zips_are_discovered_by_name() {
        let packs = Packs::new("discover");
        packs.folder("beta", &SOURCES);
        packs.zip("Alpha.zip", &SOURCES);
        packs.folder("glsl", &[("shaders/final.fsh", "void main() {}")]);
        packs.folder("not a pack", &[("readme.txt", "hi")]);
        packs.folder(".hidden", &SOURCES);
        std::fs::write(packs.0.join("notes.txt"), "hi").unwrap();
        let found: Vec<_> = discover(&packs.0)
            .into_iter()
            .map(|pack| (pack.file, pack.label))
            .collect();
        let expected = [("Alpha.zip", "Alpha"), ("beta", "beta"), ("glsl", "glsl")];
        assert_eq!(found, expected.map(|(a, b)| (a.into(), b.into())));
        assert!(discover(&packs.0.join("missing")).is_empty());
    }

    #[test]
    fn folder_and_zip_packs_load_the_same_programs_in_run_order() {
        let packs = Packs::new("load");
        packs.folder("glow", &SOURCES);
        packs.zip("glow.zip", &SOURCES);
        let set = load(&packs.0, "glow").unwrap();
        assert_eq!((set.name.as_str(), set.version.as_str()), ("Glow", "1.2"));
        let programs: Vec<_> = set
            .programs
            .iter()
            .map(|program| (program.pass.name(), program.source.as_str()))
            .collect();
        assert_eq!(
            programs,
            [
                ("composite", "// first"),
                ("composite1", "// second"),
                ("final", "// last")
            ]
        );
        assert_eq!(load(&packs.0, "glow.zip").unwrap(), set);
    }

    #[test]
    fn bad_manifests_are_typed_errors() {
        let packs = Packs::new("manifest");
        let with = |format: &str, passes: &str| {
            packs.manifest(&format!(
                "name = \"x\"\nversion = \"1\"\nformat = \"{format}\"\npasses = {passes}"
            ))
        };
        assert!(with("wgsl", "[\"final\"]").is_ok());
        assert!(matches!(
            packs.manifest("name = "),
            Err(ShaderPackError::Manifest(_))
        ));
        assert!(matches!(
            packs.manifest("name = \"x\""),
            Err(ShaderPackError::Manifest(_))
        ));
        assert!(matches!(
            with("glsl", "[\"final\"]"),
            Err(ShaderPackError::UnknownFormat(format)) if format == "glsl"
        ));
        assert!(matches!(
            with("wgsl", "[\"composite\"]"),
            Err(ShaderPackError::MissingFinal)
        ));
        assert!(matches!(
            with("wgsl", "[\"final\", \"final\"]"),
            Err(ShaderPackError::DuplicatePass("final"))
        ));
        assert!(matches!(
            with("wgsl", "[\"composite7\", \"final\"]"),
            Err(ShaderPackError::MissingSource("composite7"))
        ));
        for pass in ["composite8", "composite0", "gbuffers_terrain", ""] {
            assert!(
                matches!(
                    with("wgsl", &format!("[\"{pass}\", \"final\"]")),
                    Err(ShaderPackError::UnknownPass(_))
                ),
                "{pass}"
            );
        }
    }

    #[test]
    fn paths_out_of_the_packs_folder_are_rejected() {
        let packs = Packs::new("traversal");
        packs.folder("packs/inside", &SOURCES);
        packs.folder("outside", &SOURCES);
        let dir = packs.0.join("packs");
        assert!(load(&dir, "inside").is_ok());
        let absolute = packs.0.join("outside");
        for name in [
            "",
            ".",
            "..",
            "../outside",
            "..\\outside",
            "inside/../../outside",
            "inside\0",
            "C:outside",
            absolute.to_str().unwrap(),
        ] {
            assert!(
                matches!(load(&dir, name), Err(ShaderPackError::BadName)),
                "{name:?}"
            );
        }
        assert!(matches!(
            packs.manifest(
                "name = \"x\"\nversion = \"1\"\nformat = \"wgsl\"\npasses = [\"../../outside/shaders/final\", \"final\"]"
            ),
            Err(ShaderPackError::UnknownPass(_))
        ));
    }

    #[test]
    fn optifine_packs_are_translated() {
        let packs = Packs::new("glsl");
        let last = [(
            "shaders/final.fsh",
            "void main() { gl_FragColor = vec4(1.0); }",
        )];
        let terrain = [("shaders/gbuffers_terrain.fsh", last[0].1)];
        packs.folder("a", &last);
        packs.folder("b", &terrain);
        packs.zip("c.zip", &last);
        packs.zip("d.zip", &terrain);
        for name in ["a", "b", "c.zip", "d.zip"] {
            let set = load(&packs.0, name).unwrap();
            assert_eq!(set.language, ShaderLanguage::Glsl);
            assert!(set.programs.is_empty());
            assert_eq!(set.glsl.unwrap().programs.len(), 1, "{name}");
        }
        packs.folder("empty", &[("shaders/readme.txt", "")]);
        assert!(matches!(
            load(&packs.0, "empty"),
            Err(ShaderPackError::MissingManifest)
        ));
        // With a manifest it is a WGSL pack, whatever else is in it.
        packs.folder("a", &SOURCES);
        let set = load(&packs.0, "a").unwrap();
        assert_eq!((set.language, set.glsl), (ShaderLanguage::Wgsl, None));
    }

    #[test]
    fn errors_in_optifine_packs_name_the_file_and_line() {
        let packs = Packs::new("glsl-error");
        packs.folder(
            "bad",
            &[(
                "shaders/final.fsh",
                "#version 120\nvoid main() {\n    gl_FragColor = nothing;\n}\n",
            )],
        );
        let error = load(&packs.0, "bad").unwrap_err();
        assert!(matches!(error, ShaderPackError::Glsl(_)));
        let text = error.to_string();
        assert!(text.starts_with("bad: final.fsh:3: "), "{text}");
    }

    #[test]
    fn oversized_sources_and_broken_zips_are_errors() {
        let packs = Packs::new("limits");
        packs.zip("big.zip", &SOURCES[..3]);
        assert!(matches!(
            load(&packs.0, "big.zip"),
            Err(ShaderPackError::MissingSource("final"))
        ));
        let long = " ".repeat(MAX_SOURCE_BYTES as usize + 1);
        packs.zip(
            "big.zip",
            &[
                SOURCES[0],
                SOURCES[1],
                SOURCES[2],
                ("shaders/final.wgsl", &long),
            ],
        );
        assert!(matches!(
            load(&packs.0, "big.zip"),
            Err(ShaderPackError::TooLarge(_))
        ));
        std::fs::write(packs.0.join("bad.zip"), "not a zip").unwrap();
        assert!(matches!(
            load(&packs.0, "bad.zip"),
            Err(ShaderPackError::Zip(_))
        ));
        assert!(matches!(
            load(&packs.0, "gone.zip"),
            Err(ShaderPackError::Io(_))
        ));
    }
}
