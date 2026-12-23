use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::budget::{Budget, MAX_OPTIONS, shorten};
use crate::error::{Fault, ShaderPackError};
use crate::files::{PackFiles, valid_pack_name};
use crate::layout::{
    BufferFormat, COLORTEX_TOTAL, CustomTexture, CustomUniformSlot, DEFAULT_NOISE_RESOLUTION,
    OptionValues, OutputClamp, SHADOWCOLOR_COUNT, SHADOWCOLOR0_BINDING, SHADOWTEX0_BINDING,
    ShadowConfig,
};
use crate::lex::lex;
use crate::options::{Language, OptionDef, scan_options};
use crate::preprocess::{
    Preprocessed, preprocess_within, program_enabled, program_path, property_lines,
};
use crate::properties::{BlockIds, Properties};
pub use crate::translate::BufferSettings;
use crate::translate::{
    DEFAULT_VERTEX, Directives, TranslateOptions, directives, read_noise_resolution, read_shadow,
    read_vertex_mipmaps, translate,
};

/// Set to `1` to write the translated programs to `shaderpacks/_debug/<pack>/`.
pub const DUMP_ENV: &str = "MAKO_SHADER_DUMP";
const DUMP_DIR: &str = "_debug";

/// The world's programs, each with the one that stands in when a pack does not have it.
pub const GBUFFERS: [(&str, Option<&str>); 24] = [
    ("gbuffers_basic", None),
    ("gbuffers_line", Some("gbuffers_basic")),
    ("gbuffers_skybasic", Some("gbuffers_basic")),
    ("gbuffers_textured", Some("gbuffers_basic")),
    ("gbuffers_skytextured", Some("gbuffers_textured")),
    ("gbuffers_clouds", Some("gbuffers_textured")),
    ("gbuffers_beaconbeam", Some("gbuffers_textured")),
    ("gbuffers_armor_glint", Some("gbuffers_textured")),
    ("gbuffers_spidereyes", Some("gbuffers_textured")),
    ("gbuffers_textured_lit", Some("gbuffers_textured")),
    ("gbuffers_terrain", Some("gbuffers_textured_lit")),
    ("gbuffers_terrain_solid", Some("gbuffers_terrain")),
    ("gbuffers_terrain_cutout_mip", Some("gbuffers_terrain")),
    ("gbuffers_terrain_cutout", Some("gbuffers_terrain")),
    ("gbuffers_damagedblock", Some("gbuffers_terrain")),
    ("gbuffers_block", Some("gbuffers_terrain")),
    ("gbuffers_water", Some("gbuffers_terrain")),
    ("gbuffers_item", Some("gbuffers_textured_lit")),
    ("gbuffers_entities", Some("gbuffers_textured_lit")),
    ("gbuffers_entities_glowing", Some("gbuffers_entities")),
    ("gbuffers_hand", Some("gbuffers_textured_lit")),
    ("gbuffers_hand_water", Some("gbuffers_hand")),
    ("gbuffers_weather", Some("gbuffers_textured_lit")),
    ("gbuffers_particles", Some("gbuffers_textured_lit")),
];

type Numbered = fn(u8) -> Program;

macro_rules! numbered {
    ($($constant:ident $name:literal;)*) => {
        $(const $constant: [&str; 16] = [
            $name, concat!($name, 1), concat!($name, 2), concat!($name, 3),
            concat!($name, 4), concat!($name, 5), concat!($name, 6), concat!($name, 7),
            concat!($name, 8), concat!($name, 9), concat!($name, 10), concat!($name, 11),
            concat!($name, 12), concat!($name, 13), concat!($name, 14), concat!($name, 15),
        ];)*
    };
}

numbered! {
    SHADOW_COMPOSITES "shadowcomp";
    PREPARES "prepare";
    DEFERREDS "deferred";
    COMPOSITES "composite";
}

/// In the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Program {
    /// Draws the world from the light, to `shadowtex` and `shadowcolor`.
    Shadow,
    /// Fullscreen, to `shadowcolor`.
    ShadowComposite(u8),
    /// Fullscreen, before the world is drawn.
    Prepare(u8),
    /// One of the names in [`GBUFFERS`].
    Gbuffers(&'static str),
    /// Fullscreen, between the solid and the translucent part of the world.
    Deferred(u8),
    Composite(u8),
    Final,
}

impl Program {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "shadow" => return Some(Self::Shadow),
            "final" => return Some(Self::Final),
            _ => {}
        }
        let numbered: [(&[&str], Numbered); 4] = [
            (&SHADOW_COMPOSITES, Self::ShadowComposite),
            (&PREPARES, Self::Prepare),
            (&DEFERREDS, Self::Deferred),
            (&COMPOSITES, Self::Composite),
        ];
        for (names, program) in numbered {
            if let Some(index) = names.iter().position(|known| *known == name) {
                return u8::try_from(index).ok().map(program);
            }
        }
        let (known, _) = GBUFFERS.iter().find(|(known, _)| *known == name)?;
        Some(Self::Gbuffers(known))
    }

    /// The file name without its extension.
    pub fn name(self) -> &'static str {
        let numbered = |names: &[&'static str; 16], index: u8| {
            let [first, ..] = names;
            *names.get(usize::from(index)).unwrap_or(first)
        };
        match self {
            Self::Shadow => "shadow",
            Self::ShadowComposite(index) => numbered(&SHADOW_COMPOSITES, index),
            Self::Prepare(index) => numbered(&PREPARES, index),
            Self::Gbuffers(name) => name,
            Self::Deferred(index) => numbered(&DEFERREDS, index),
            Self::Composite(index) => numbered(&COMPOSITES, index),
            Self::Final => "final",
        }
    }

    /// Whether its draw buffers are `shadowcolor` and not `colortex`.
    pub fn draws_shadow_colors(self) -> bool {
        matches!(self, Self::Shadow | Self::ShadowComposite(_))
    }

    /// Whether it draws over the whole screen (or shadow map) and not the world.
    pub fn is_fullscreen(self) -> bool {
        !matches!(self, Self::Shadow | Self::Gbuffers(_))
    }
}

#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    /// Chosen values by option name; toggles take `true` and `false`. The rest keep the pack's defaults.
    pub options: OptionValues,
    /// The dimension's number. Its programs in `world<number>/` come before those of the root folder.
    /// `None` takes the root folder's, and only those of `world0/` that it does not have.
    pub dimension: Option<i32>,
    /// Write the GLSL and WGSL of each stage to `<dir>/<pack>/`.
    pub dump_dir: Option<PathBuf>,
}

impl CompileOptions {
    /// Default options; dumps below `packs_dir` if [`DUMP_ENV`] says so.
    pub fn from_env(packs_dir: &Path) -> Self {
        let dump = std::env::var_os(DUMP_ENV).is_some_and(|value| value == "1");
        Self {
            options: BTreeMap::new(),
            dimension: None,
            dump_dir: dump.then(|| packs_dir.join(DUMP_DIR)),
        }
    }
}

/// A pack in memory, not translated yet.
#[derive(Debug, Clone)]
pub struct ShaderPack {
    name: String,
    files: PackFiles,
    /// Those a compile without a dimension takes.
    programs: Vec<Program>,
    options: BTreeMap<String, OptionDef>,
}

/// A program as WGSL. Entry points, bindings and vertex inputs are those in [`crate::layout`].
#[derive(Debug, Clone)]
pub struct CompiledProgram {
    pub program: Program,
    pub vertex_wgsl: String,
    pub fragment_wgsl: String,
    /// Color attachment `i` is `colortex{draw_buffers[i]}`, or `shadowcolor{draw_buffers[i]}` if
    /// [`Program::draws_shadow_colors`].
    pub draw_buffers: Vec<u8>,
    /// The attachments the fragment shader writes. The others need an empty write mask.
    pub outputs: Vec<u8>,
    /// Locations from [`crate::layout::vertex`] that the vertex shader reads.
    pub vertex_inputs: Vec<u32>,
    /// Bindings in [`crate::layout::TEXTURES_GROUP`] that the program reads, without the samplers.
    pub textures: Vec<u32>,
    /// Those of `textures` that are depth textures, read with the comparison sampler.
    pub comparisons: Vec<u32>,
    /// The bindings among `textures` that read a picture of the pack instead, with its index in
    /// [`CompiledPack::custom_textures`].
    pub custom_textures: BTreeMap<u32, usize>,
    /// Things that were left out, for the log.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CompiledPack {
    pub name: String,
    /// In the order of [`Program`].
    pub programs: Vec<CompiledProgram>,
    /// By `colortex` number. Buffers without settings are not in here.
    pub buffers: BTreeMap<u8, BufferSettings>,
    /// The `colortex` that need mip levels, because some program turns them on.
    pub mipmap_enabled: [bool; COLORTEX_TOTAL as usize],
    /// See [`CompiledPack::uses_shadows`] for whether there is any need for it.
    pub shadow: ShadowConfig,
    pub properties: Properties,
    pub block_ids: BlockIds,
    /// Only those that some program reads.
    pub custom_textures: Vec<CustomTexture>,
    /// `noiseTextureResolution`, within [`crate::layout::NOISE_RESOLUTIONS`].
    pub noise_resolution: u32,
}

/// A program before its translation, which needs the settings of all of them.
struct Source {
    program: Program,
    vertex: Preprocessed,
    fragment: Preprocessed,
    found: Directives,
}

/// What the translation of one program needs to know about the whole pack.
struct Shared<'a> {
    buffers: &'a BTreeMap<u8, BufferSettings>,
    shadow: &'a ShadowConfig,
    custom: &'a [CustomUniformSlot],
    /// [`TranslateOptions::overridden`], for this program.
    overridden: &'a BTreeSet<u32>,
}

impl Shared<'_> {
    /// [`TranslateOptions::clamps`], from the formats of the buffers.
    fn clamps(&self, program: Program, draw_buffers: &[u8]) -> Vec<OutputClamp> {
        // It draws to the screen, whatever its draw buffers say.
        if program == Program::Final {
            return Vec::new();
        }
        let format = |buffer: &u8| {
            if program.draws_shadow_colors() {
                let formats = &self.shadow.color_format;
                formats.get(usize::from(*buffer)).copied().flatten()
            } else {
                self.buffers.get(buffer)?.buffer_format()
            }
        };
        let formats = draw_buffers.iter().map(format);
        formats
            .map(|format| format.unwrap_or(BufferFormat::DEFAULT).output_clamp())
            .collect()
    }
}

/// The program that a fragment shader's path is for, and its folder's dimension.
fn program_at(path: &str) -> Option<(Program, Option<i32>)> {
    let name = path.strip_suffix(".fsh")?;
    let Some((folder, name)) = name.split_once('/') else {
        return Some((Program::parse(name)?, None));
    };
    let number = folder.strip_prefix("world")?.parse().ok()?;
    Some((Program::parse(name)?, Some(number)))
}

/// The programs of a dimension, in run order.
fn programs_in(files: &PackFiles, dimension: Option<i32>) -> Vec<Program> {
    let wanted = dimension.unwrap_or(0);
    let programs: BTreeSet<Program> = files
        .iter()
        .filter_map(|(path, _)| program_at(path))
        .filter(|(_, folder)| folder.is_none_or(|folder| folder == wanted))
        .map(|(program, _)| program)
        .collect();
    programs.into_iter().collect()
}

/// Reads the pack called `name` (a folder or a `.zip`) from the packs folder.
pub fn load(packs_dir: &Path, name: &str) -> Result<ShaderPack, ShaderPackError> {
    if !valid_pack_name(name) {
        return Err(ShaderPackError::BadName(name.escape_debug().to_string()));
    }
    let files = PackFiles::open(&packs_dir.join(name), name)?;
    if !files.iter().any(|(path, _)| program_at(path).is_some()) {
        return Err(ShaderPackError::NoPrograms(name.to_owned()));
    }
    let pack = ShaderPack::new(name, files);
    if pack.options.len() > MAX_OPTIONS {
        return Err(ShaderPackError::TooLarge {
            pack: name.to_owned(),
            what: format!("the list of settings (more than {MAX_OPTIONS})"),
        });
    }
    Ok(pack)
}

impl ShaderPack {
    fn new(name: &str, files: PackFiles) -> Self {
        Self {
            name: name.to_owned(),
            programs: programs_in(&files, None),
            options: scan_options(&files),
            files,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The programs the pack has, in run order.
    pub fn programs(&self) -> &[Program] {
        &self.programs
    }

    /// The settings the pack offers, by name.
    pub fn options(&self) -> &BTreeMap<String, OptionDef> {
        &self.options
    }

    /// The dimensions that have programs of their own.
    pub fn dimensions(&self) -> BTreeSet<i32> {
        let paths = self.files.iter();
        paths.filter_map(|(path, _)| program_at(path)?.1).collect()
    }

    /// The names of settings from `lang/<code>.lang`, or from `en_US.lang` where it has none.
    pub fn language(&self, code: &str) -> Language {
        Language::load(&self.files, code)
    }

    fn lines(&self, path: &str, options: &CompileOptions) -> Result<Vec<String>, ShaderPackError> {
        property_lines(&self.files, path, &self.options, &options.options)
            .map_err(|fault| fault.in_pack(&self.name))
    }

    /// `shaders.properties`; empty if the pack has none.
    pub fn properties(&self, options: &CompileOptions) -> Result<Properties, ShaderPackError> {
        let lines = self.lines("shaders.properties", options)?;
        let properties = Properties::parse(&lines);
        match properties.too_large {
            Some(what) => Err(ShaderPackError::TooLarge {
                pack: self.name.clone(),
                what: format!("shaders.properties: {what}"),
            }),
            None => Ok(properties),
        }
    }

    /// `block.properties`; empty if the pack has none.
    pub fn block_ids(&self, options: &CompileOptions) -> Result<BlockIds, ShaderPackError> {
        Ok(BlockIds::parse(&self.lines("block.properties", options)?))
    }

    /// Translates every program the options leave on. The first error ends it.
    ///
    /// This runs on a thread of its own with a 64 MiB stack, whatever thread calls it. The
    /// checks before naga bound how deeply its parser can recurse; the large stack is there in case one of them
    /// misses a way, since running out of stack ends the whole process.
    pub fn compile(&self, options: &CompileOptions) -> Result<CompiledPack, ShaderPackError> {
        on_large_stack(&self.name, || self.compile_here(options))
    }

    fn compile_here(&self, options: &CompileOptions) -> Result<CompiledPack, ShaderPackError> {
        let mut budget = Budget::default();
        let properties = self.properties(options)?;
        let mut buffers = BTreeMap::new();
        let mut shadow = ShadowConfig::default();
        let mut noise_resolution = DEFAULT_NOISE_RESOLUTION;
        let mut sources = Vec::new();
        for program in programs_in(&self.files, options.dimension) {
            let (values, dimension) = (&options.options, options.dimension);
            if !program_enabled(
                &properties,
                &self.options,
                values,
                dimension,
                program.name(),
            ) {
                continue;
            }
            let source = self
                .source(program, options, budget.tokens_left())
                .map_err(|fault| fault.in_pack(&self.name))?;
            let Some(source) = source else { continue };
            let (vertex, fragment) = (&source.vertex, &source.fragment);
            let work = (
                vertex.work.0.saturating_add(fragment.work.0),
                vertex.work.1.saturating_add(fragment.work.1),
            );
            let held = [vertex, fragment]
                .iter()
                .map(|stage| stage.tokens.len() + stage.comments.len())
                .sum();
            budget.preprocessed(&self.name, work, held)?;
            read_shadow(&source.fragment, &mut shadow);
            read_noise_resolution(&source.vertex, &mut noise_resolution);
            read_noise_resolution(&source.fragment, &mut noise_resolution);
            if !program.draws_shadow_colors() {
                merge_settings(&source.found, &mut buffers);
            }
            sources.push(source);
        }
        let custom = properties.custom_slots();
        let pictures = self.pictures(&properties);
        let mut custom_textures: Vec<CustomTexture> = Vec::new();
        let mut programs = Vec::with_capacity(sources.len());
        for source in sources {
            let mut overrides = properties.textures_for(source.program);
            overrides.retain(|_, path| pictures.contains_key(*path));
            let overridden: BTreeSet<u32> = overrides.keys().copied().collect();
            let shared = Shared {
                buffers: &buffers,
                shadow: &shadow,
                custom: &custom,
                overridden: &overridden,
            };
            let mut compiled = self
                .program(source, &shared, options, &mut budget)
                .map_err(|fault| fault.in_pack(&self.name))?;
            for (binding, path) in overrides {
                if let Some(png) = pictures.get(path)
                    && self.reads_picture(&mut compiled, binding, path, &mut budget)
                {
                    let known = custom_textures.iter().position(|known| known.path == path);
                    let index = known.unwrap_or(custom_textures.len());
                    if known.is_none() {
                        custom_textures.push(self.custom_texture(path, png));
                    }
                    compiled.custom_textures.insert(binding, index);
                }
            }
            programs.push(compiled);
        }
        let mipmap_enabled = std::array::from_fn(|n| {
            let settings = u8::try_from(n).ok().and_then(|n| buffers.get(&n));
            settings.and_then(|settings| settings.mipmap) == Some(true)
        });
        Ok(CompiledPack {
            name: self.name.clone(),
            programs,
            buffers,
            mipmap_enabled,
            shadow,
            properties,
            block_ids: self.block_ids(options)?,
            custom_textures,
            noise_resolution,
        })
    }

    /// The files that the `texture.` lines name, by path, as far as the pack has them.
    fn pictures<'a>(&self, properties: &'a Properties) -> BTreeMap<&'a str, Arc<[u8]>> {
        let paths: BTreeSet<&str> = properties.textures.values().map(String::as_str).collect();
        let mut pictures = BTreeMap::new();
        for path in paths {
            match self.files.read_bytes(path) {
                Some(png) => {
                    pictures.insert(path, png);
                }
                None => log::warn!(
                    "shader pack {}: there is no {path} for a custom texture",
                    self.name
                ),
            }
        }
        pictures
    }

    /// Whether the program reads the picture at `path` from `binding`, which is not possible for a depth texture.
    fn reads_picture(
        &self,
        program: &mut CompiledProgram,
        binding: u32,
        path: &str,
        budget: &mut Budget,
    ) -> bool {
        if program.comparisons.contains(&binding) {
            let name = program.program.name();
            let warning = format!("{path} cannot take the place of a texture that compares depths");
            for warning in budget.warnings(vec![shorten(warning)]) {
                log::warn!("shader pack {}: {name}: {warning}", self.name);
                program.warnings.push(warning);
            }
            return false;
        }
        program.textures.contains(&binding)
    }

    /// With what `<path>.mcmeta` says about it, if there is one.
    fn custom_texture(&self, path: &str, png: &Arc<[u8]>) -> CustomTexture {
        let meta = self.files.get(&format!("{path}.mcmeta")).unwrap_or("null");
        let meta: serde_json::Value = serde_json::from_str(meta).unwrap_or_else(|error| {
            log::warn!("shader pack {}: {path}.mcmeta: {error}", self.name);
            serde_json::Value::Null
        });
        let on = |name: &str| {
            let value = meta.get("texture").and_then(|texture| texture.get(name));
            value.and_then(serde_json::Value::as_bool) == Some(true)
        };
        CustomTexture {
            path: path.to_owned(),
            png: Arc::clone(png),
            blur: on("blur"),
            clamp: on("clamp"),
        }
    }

    /// `left` is the preprocessing work that the pack has left, in tokens.
    fn source(
        &self,
        program: Program,
        options: &CompileOptions,
        left: usize,
    ) -> Result<Option<Source>, Fault> {
        let name = program.name();
        let path = |extension| program_path(&self.files, options.dimension, name, extension);
        let Some(fragment) = path("fsh") else {
            return Ok(None);
        };
        let fragment = preprocess_within(&self.files, &fragment, &options.options, left)?;
        let left = left.saturating_sub(fragment.work.0);
        let vertex = match path("vsh") {
            Some(vertex) => preprocess_within(&self.files, &vertex, &options.options, left)?,
            None => {
                let mut tokens = lex(DEFAULT_VERTEX, 0, 1);
                // The version line.
                tokens.retain(|token| token.line > 1);
                Preprocessed {
                    tokens,
                    comments: Vec::new(),
                    files: vec![format!("{name}.vsh")],
                    work: (0, 0),
                }
            }
        };
        let targets = if program.draws_shadow_colors() {
            SHADOWCOLOR_COUNT
        } else {
            COLORTEX_TOTAL
        };
        // Only `shadow` draws depth too, so it still has a use without any color.
        let drop_unbacked = program == Program::Shadow;
        let mut found = directives(&fragment, targets, drop_unbacked)?;
        read_vertex_mipmaps(&vertex, &mut found.settings);
        Ok(Some(Source {
            program,
            vertex,
            fragment,
            found,
        }))
    }

    fn program(
        &self,
        source: Source,
        shared: &Shared,
        options: &CompileOptions,
        budget: &mut Budget,
    ) -> Result<CompiledProgram, Fault> {
        let name = source.program.name();
        let clamps = shared.clamps(source.program, &source.found.draw_buffers);
        let settings = TranslateOptions {
            attachments: &source.found.attachments,
            clamps: &clamps,
            shadow: shared.shadow,
            fullscreen: source.program.is_fullscreen(),
            custom: shared.custom,
            overridden: shared.overridden,
        };
        let mut dump = |file: &str, text: &str| self.dump(options, name, file, text);
        let translated = translate(source.vertex, source.fragment, &settings, &mut dump, budget)?;
        let mut warnings = source.found.warnings;
        warnings.extend(translated.warnings);
        let warnings = budget.warnings(warnings);
        for warning in &warnings {
            log::warn!("shader pack {}: {name}: {warning}", self.name);
        }
        Ok(CompiledProgram {
            program: source.program,
            vertex_wgsl: translated.vertex_wgsl,
            fragment_wgsl: translated.fragment_wgsl,
            draw_buffers: source.found.draw_buffers,
            outputs: translated.outputs,
            vertex_inputs: translated.vertex_inputs,
            textures: translated.textures,
            comparisons: translated.comparisons,
            custom_textures: BTreeMap::new(),
            warnings,
        })
    }

    fn dump(&self, options: &CompileOptions, program: &str, file: &str, text: &str) {
        let Some(dir) = &options.dump_dir else {
            return;
        };
        let dir = dir.join(&self.name);
        let path = dir.join(format!("{program}.{file}"));
        let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text));
        if let Err(error) = written {
            log::warn!("cannot write {}: {error}", path.display());
        }
    }
}

/// The stack of the thread that [`ShaderPack::compile`] runs on.
pub(crate) const TRANSLATE_STACK: usize = 64 * 1024 * 1024;

/// Runs `work` on a new thread with a stack of [`TRANSLATE_STACK`] and waits for it.
fn on_large_stack<T: Send>(
    pack: &str,
    work: impl FnOnce() -> Result<T, ShaderPackError> + Send,
) -> Result<T, ShaderPackError> {
    let failed = |source| ShaderPackError::Io {
        pack: pack.to_owned(),
        source,
    };
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .name("shader-translate".to_owned())
            .stack_size(TRANSLATE_STACK)
            .spawn_scoped(scope, work)
            .map_err(failed)?;
        // Only with `panic = "unwind"`: otherwise a panic has ended the process already.
        let stopped = || failed(std::io::Error::other("the translation stopped"));
        worker.join().unwrap_or_else(|_| Err(stopped()))
    })
}

/// Later programs' settings replace those of earlier ones. But mipmaps are for the program that turns them on, so
/// one that does without must not take them away from the others.
fn merge_settings(found: &Directives, buffers: &mut BTreeMap<u8, BufferSettings>) {
    for (buffer, settings) in &found.settings {
        let known: &mut BufferSettings = buffers.entry(*buffer).or_default();
        known.format = settings.format.clone().or(known.format.take());
        known.clear = settings.clear.or(known.clear);
        known.clear_color = settings.clear_color.or(known.clear_color);
        known.mipmap = match (known.mipmap, settings.mipmap) {
            (Some(known), Some(new)) => Some(known || new),
            (known, new) => new.or(known),
        };
    }
}

impl CompiledPack {
    /// Whether the renderer has to draw the shadow map: some program reads it, and `shadow` can draw it.
    pub fn uses_shadows(&self) -> bool {
        let shadows = SHADOWTEX0_BINDING..SHADOWCOLOR0_BINDING + SHADOWCOLOR_COUNT;
        let reads = |program: &CompiledProgram| {
            let mut textures = program.textures.iter();
            textures.any(|binding| shadows.contains(binding))
        };
        self.program(Program::Shadow).is_some() && self.programs.iter().any(reads)
    }

    pub fn program(&self, program: Program) -> Option<&CompiledProgram> {
        self.programs.iter().find(|known| known.program == program)
    }

    /// The program for a `gbuffers_` name, or the closest one that stands in for it.
    pub fn gbuffers(&self, name: &str) -> Option<&CompiledProgram> {
        let mut name = name;
        loop {
            let (known, fallback) = GBUFFERS.iter().find(|(known, _)| *known == name)?;
            if let Some(found) = self.program(Program::Gbuffers(known)) {
                return Some(found);
            }
            name = (*fallback)?;
        }
    }

    /// Whether later passes read what `program` wrote to this `colortex`: yes if it wrote anything, unless
    /// `flip.<program>.<buffer>` says otherwise.
    pub fn flips(&self, program: &CompiledProgram, buffer: u8) -> bool {
        let key = (program.program.name().to_owned(), buffer);
        let set = self.properties.flips.get(&key).copied();
        set.unwrap_or_else(|| program.draw_buffers.contains(&buffer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::BlendOverride;

    const MAIN: &str = "void main() { gl_FragColor = vec4(1.0); }";

    fn compile(
        files: &[(&str, &str)],
        options: &CompileOptions,
    ) -> Result<CompiledPack, ShaderPackError> {
        ShaderPack::new("test", PackFiles::from_texts(files)).compile(options)
    }

    /// The cases of the #922 review must end quickly, whatever thread runs them.
    fn within<T>(limit_secs: u64, work: impl FnOnce() -> T) -> T {
        let started = std::time::Instant::now();
        let done = work();
        let took = started.elapsed();
        assert!(
            took < std::time::Duration::from_secs(limit_secs),
            "took {took:?}"
        );
        done
    }

    #[test]
    fn the_whole_pack_has_a_token_budget() {
        // Review item 5: every program includes one file of 1.9 million tokens, which all were kept at once.
        let big = "a ".repeat(1_900_000);
        let main = "#version 120\n#include \"/lib/big.glsl\"\nvoid main() {}\n";
        let mut files = vec![("lib/big.glsl".to_owned(), big)];
        for program in GBUFFERS
            .iter()
            .map(|(name, _)| *name)
            .chain(["composite", "final"])
        {
            files.push((format!("{program}.fsh"), main.to_owned()));
        }
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let error = within(20, || compile(&files, &CompileOptions::default()));
        assert!(error.is_err());
    }

    #[test]
    fn warnings_are_limited_for_the_whole_pack() -> Result<(), ShaderPackError> {
        // Review item 6 at the size of a pack: every program has as many warnings as it may have alone.
        let uniforms: String = (0..400)
            .map(|n| format!("uniform float unknown{n};\n"))
            .collect();
        let main = format!("#version 120\n{uniforms}void main() {{ gl_FragColor = vec4(1.0); }}\n");
        let names =
            ["composite", "composite1", "composite2", "final"].map(|name| format!("{name}.fsh"));
        let files: Vec<(&str, &str)> = names
            .iter()
            .map(|name| (name.as_str(), main.as_str()))
            .collect();
        let pack = within(20, || compile(&files, &CompileOptions::default()))?;
        let warnings: Vec<&String> = pack
            .programs
            .iter()
            .flat_map(|program| &program.warnings)
            .collect();
        assert_eq!(warnings.len(), crate::budget::MAX_WARNINGS + 1);
        assert_eq!(
            warnings.last().map(|warning| warning.as_str()),
            Some(crate::budget::TOO_MANY_WARNINGS)
        );
        assert!(
            pack.programs
                .last()
                .is_some_and(|program| program.warnings.is_empty())
        );
        Ok(())
    }

    #[test]
    fn a_pack_has_a_limited_number_of_settings() {
        // Review item 9: no limit on the number of options.
        let root = std::env::temp_dir().join(format!("mako-options-{}", std::process::id()));
        let shaders = root.join("many").join("shaders");
        let made = std::fs::create_dir_all(&shaders).and_then(|()| {
            let options: String = (0..crate::budget::MAX_OPTIONS + 1)
                .map(|n| format!("#define O{n} 1 // [0 1]\n"))
                .collect();
            std::fs::write(shaders.join("settings.glsl"), options)?;
            std::fs::write(shaders.join("final.fsh"), "void main() {}")
        });
        let loaded = within(20, || load(&root, "many"));
        let _ = std::fs::remove_dir_all(&root);
        assert!(made.is_ok());
        assert!(
            matches!(loaded, Err(ShaderPackError::TooLarge { .. })),
            "{loaded:?}"
        );
    }

    #[test]
    fn compiling_runs_on_a_large_stack() -> Result<(), ShaderPackError> {
        // A backstop for parser depth: a thread with a small stack still compiles on the large one.
        let files = [("final.fsh", "void main() { gl_FragColor = vec4(1.0); }")];
        let caller = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || {
                compile(&files, &CompileOptions::default()).map(|pack| pack.programs.len())
            });
        let compiled = caller.map_err(|source| ShaderPackError::Io {
            pack: "test".into(),
            source,
        })?;
        let joined = compiled.join().unwrap_or(Ok(0))?;
        assert_eq!(joined, 1);
        let value = on_large_stack("test", || {
            let mut probe = [0_u8; 32 * 1024 * 1024];
            probe[probe.len() - 1] = std::hint::black_box(1);
            Ok(std::hint::black_box(&probe)
                .iter()
                .map(|byte| usize::from(*byte))
                .sum::<usize>())
        })?;
        assert_eq!(value, 1);
        Ok(())
    }

    fn names(pack: &CompiledPack) -> Vec<&str> {
        let programs = pack.programs.iter();
        programs.map(|program| program.program.name()).collect()
    }

    #[test]
    fn texture_is_upright_like_colortex0_in_fullscreen_programs() -> Result<(), String> {
        let source = "uniform sampler2D texture; varying vec2 texcoord;
void main() { gl_FragColor = texture2D(texture, texcoord); }";
        let files = [
            ("gbuffers_terrain.fsh", source),
            ("deferred.fsh", source),
            ("composite.fsh", source),
            ("final.fsh", source),
        ];
        let pack = compile(&files, &CompileOptions::default()).map_err(|e| e.to_string())?;
        assert_eq!(pack.programs.len(), files.len());
        for program in &pack.programs {
            assert_eq!(program.textures, [crate::layout::TEXTURE_BINDING]);
            let flipped = program.fragment_wgsl.contains(", 1f);\n");
            let name = program.program.name();
            assert_eq!(flipped, program.program.is_fullscreen(), "{name}");
        }
        Ok(())
    }

    fn with_pictures(
        files: &[(&str, &str)],
        pictures: &[(&str, &[u8])],
    ) -> Result<CompiledPack, ShaderPackError> {
        let files = PackFiles::from_texts(files);
        let files = pictures
            .iter()
            .fold(files, |files, (path, png)| files.with_bytes(path, png));
        ShaderPack::new("test", files).compile(&CompileOptions::default())
    }

    #[test]
    fn pictures_take_the_place_of_samplers() -> Result<(), ShaderPackError> {
        let read = "uniform sampler2D gaux2; varying vec2 texcoord;
void main() { gl_FragColor = texture2D(gaux2, texcoord); }";
        let both = "uniform sampler2D colortex5; uniform sampler2D noisetex; varying vec2 texcoord;
void main() { gl_FragColor = texture2D(colortex5, texcoord) + texture2D(noisetex, texcoord); }";
        let files = [
            ("gbuffers_water.fsh", both),
            ("deferred.fsh", read),
            ("composite.fsh", read),
            ("final.fsh", both),
            (
                "shaders.properties",
                "texture.deferred.gaux2=lut.png\ntexture.gbuffers.colortex5=/lut.png\n\
                 texture.noise=textures/noise.png\ntexture.final.gaux2=textures/broken.png\n\
                 texture.final.gaux3=unread.png\ntexture.composite.gaux2=gone.png\n",
            ),
            (
                "lut.png.mcmeta",
                r#"{"texture":{"blur":true,"clamp":true}}"#,
            ),
            ("textures/noise.png.mcmeta", r#"{"texture":{"blur":true}}"#),
            ("textures/broken.png.mcmeta", r#"{"texture":{"blur":true"#),
        ];
        let pictures: [(&str, &[u8]); 4] = [
            ("lut.png", &[1]),
            ("textures/noise.png", &[2]),
            ("textures/broken.png", &[3]),
            ("unread.png", &[4]),
        ];
        let pack = with_pictures(&files, &pictures)?;
        let custom = |path: &str, png: &[u8], blur, clamp| CustomTexture {
            path: path.to_owned(),
            png: png.into(),
            blur,
            clamp,
        };
        let expected = [
            custom("lut.png", &[1], true, true),
            custom("textures/noise.png", &[2], true, false),
            custom("textures/broken.png", &[3], false, false),
        ];
        assert_eq!(pack.custom_textures, expected);
        // Pictures are read as they are, and the render target upside down.
        for (index, name, custom, flipped) in [
            (0, "gbuffers_water", &[(5, 0), (13, 1)][..], false),
            (1, "deferred", &[(5, 0)], false),
            (2, "composite", &[], true),
            (3, "final", &[(5, 2), (13, 1)], false),
        ] {
            let program = &pack.programs[index];
            assert_eq!(program.program.name(), name);
            let found: Vec<_> = program.custom_textures.clone().into_iter().collect();
            assert_eq!(found, custom, "{name}");
            let wgsl = &program.fragment_wgsl;
            assert_eq!(wgsl.contains("mako_uv"), flipped, "{name}: {wgsl}");
            assert!(program.warnings.is_empty(), "{name}");
        }
        Ok(())
    }

    #[test]
    fn pictures_replace_the_source_and_depth() -> Result<(), ShaderPackError> {
        let source =
            "uniform sampler2D texture; uniform sampler2D depthtex0; varying vec2 texcoord;
uniform sampler2D shadowtex1;
void main() { gl_FragColor = texture2D(texture, texcoord) + texture2D(depthtex0, texcoord)
    + texture2D(shadowtex1, texcoord); }";
        let compared = "uniform sampler2DShadow shadowtex1;
void main() { gl_FragColor = shadow2D(shadowtex1, vec3(0.5)); }";
        let files = [
            ("composite.fsh", source),
            ("composite1.fsh", compared),
            (
                "shaders.properties",
                "texture.composite.texture=a.png\ntexture.composite.depthtex0=a.png\n\
                 texture.composite.shadowtex1=a.png\n",
            ),
        ];
        let pack = with_pictures(&files, &[("a.png", &[1])])?;
        assert_eq!(pack.custom_textures.len(), 1);
        let [first, second] = &pack.programs[..] else {
            panic!("not two programs");
        };
        let custom = BTreeMap::from([(8, 0), (11, 0), (27, 0)]);
        assert_eq!(first.custom_textures, custom);
        assert!(!first.fragment_wgsl.contains("mako_uv"));
        assert!(first.warnings.is_empty());
        // A picture has no depth to compare with.
        assert_eq!(second.comparisons, [27]);
        assert!(second.custom_textures.is_empty());
        assert!(second.fragment_wgsl.contains("mako_uv"));
        assert_eq!(second.warnings.len(), 1);
        Ok(())
    }

    #[test]
    fn packs_choose_the_size_of_the_noise() -> Result<(), ShaderPackError> {
        let size = |files: &[(&str, &str)]| -> Result<u32, ShaderPackError> {
            Ok(compile(files, &CompileOptions::default())?.noise_resolution)
        };
        assert_eq!(size(&[("final.fsh", MAIN)])?, 256);
        for (value, expected) in [
            ("512", 512),
            ("(64)", 64),
            ("1", 16),
            ("0", 16),
            ("-5", 16),
            ("99999", 2048),
            ("2147483647", 2048),
        ] {
            let source = format!("const int noiseTextureResolution = {value};\n{MAIN}");
            assert_eq!(size(&[("final.fsh", &source)])?, expected, "{value}");
        }
        let with = |value: u32| format!("const int noiseTextureResolution = {value};\n{MAIN}");
        let (first, last) = (with(64), with(128));
        let vertex = "const int noiseTextureResolution = 1024;
void main() { gl_Position = ftransform(); }";
        // The last program decides, and one that does not say anything changes nothing.
        let both = [("composite.fsh", first.as_str()), ("final.fsh", &last)];
        assert_eq!(size(&both)?, 128);
        assert_eq!(size(&[("composite.fsh", &first), ("final.fsh", MAIN)])?, 64);
        let stages = [("final.fsh", MAIN), ("final.vsh", vertex)];
        assert_eq!(size(&stages)?, 1024);
        // Not in code that is left out.
        let off = format!("#if 0\nconst int noiseTextureResolution = 64;\n#endif\n{MAIN}");
        assert_eq!(size(&[("final.fsh", &off)])?, 256);
        Ok(())
    }

    #[test]
    fn a_pack_defines_its_own_uniforms() -> Result<(), ShaderPackError> {
        let source = "uniform vec2 pixel; uniform float mixed;
void main() { gl_FragColor = vec4(pixel, mixed, 1.0); }";
        let files = [
            ("final.fsh", source),
            (
                "shaders.properties",
                "variable.float.day=worldTime / 24000.0\nuniform.float.mixed=day * 2.0\n\
                 uniform.vec2.pixel=vec2( \\\n    1.0 / viewWidth, \\\n    1.0 / viewHeight)\n",
            ),
        ];
        let pack = compile(&files, &CompileOptions::default())?;
        assert!(pack.programs[0].warnings.is_empty());
        let slots = pack.properties.custom_slots();
        let slots: Vec<_> = slots.iter().map(|s| (s.name.as_str(), s.slot)).collect();
        assert_eq!(slots, [("mixed", 0), ("pixel", 1)]);
        Ok(())
    }

    #[test]
    fn motion_blur_reads_the_last_frame() -> Result<(), Box<dyn std::error::Error>> {
        let source = "#version 120
uniform sampler2D colortex0; uniform sampler2D depthtex0;
uniform mat4 gbufferModelViewInverse; uniform mat4 gbufferProjectionInverse;
uniform mat4 gbufferPreviousModelView; uniform mat4 gbufferPreviousProjection;
uniform vec3 cameraPosition; uniform vec3 previousCameraPosition;
varying vec2 texcoord;
const int SAMPLES = 6;
void main() {
/* DRAWBUFFERS:0 */
    float depth = texture2D(depthtex0, texcoord).x;
    vec4 now = vec4(vec3(texcoord, depth) * 2.0 - 1.0, 1.0);
    vec4 at = gbufferProjectionInverse * now;
    at = gbufferModelViewInverse * vec4(at.xyz / at.w, 1.0);
    at.xyz += cameraPosition - previousCameraPosition;
    vec4 before = gbufferPreviousProjection * (gbufferPreviousModelView * at);
    vec2 speed = clamp((now.xy - before.xy / before.w) * 0.02, -0.05, 0.05);
    vec3 sum = vec3(0.0);
    for (int i = 0; i < SAMPLES; i++) {
        vec2 uv = clamp(texcoord - speed * float(i), 0.0, 1.0);
        sum += texture2D(colortex0, uv).rgb;
    }
    gl_FragData[0] = vec4(sum / float(SAMPLES), 1.0);
}";
        let pack = compile(&[("composite1.fsh", source)], &CompileOptions::default())?;
        let program = pack.programs.first().ok_or("no program")?;
        assert_eq!(program.program.name(), "composite1");
        assert!(program.warnings.is_empty(), "{:?}", program.warnings);
        let wgsl = &program.fragment_wgsl;
        // With the dot, since the struct always has all fields.
        for field in [
            "gbuffer_previous_model_view",
            "gbuffer_previous_projection",
            "prev_camera_pos",
        ] {
            assert!(wgsl.contains(&format!(".{field}")), "{field}: {wgsl}");
        }
        let module =
            naga::front::wgsl::parse_str(wgsl).map_err(|error| error.emit_to_string(wgsl))?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .map_err(|error| error.emit_to_string(wgsl))?;
        Ok(())
    }

    #[test]
    fn programs_have_names_and_an_order() {
        let order = [
            "shadow",
            "shadowcomp",
            "shadowcomp15",
            "prepare",
            "prepare2",
            "gbuffers_basic",
            "deferred",
            "deferred15",
            "composite",
            "composite15",
            "final",
        ];
        let programs: Vec<Program> = order
            .iter()
            .filter_map(|name| Program::parse(name))
            .collect();
        assert!(programs.is_sorted());
        let back: Vec<&str> = programs.iter().map(|program| program.name()).collect();
        assert_eq!(back, order);
        for bad in ["deferred16", "composite0", "shadow1", "prepare01"] {
            assert_eq!(Program::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn weather_particles_and_cracks_have_stand_ins() -> Result<(), ShaderPackError> {
        let lit = [
            "gbuffers_textured_lit",
            "gbuffers_textured",
            "gbuffers_basic",
        ];
        for (own, more) in [
            ("gbuffers_weather", None),
            ("gbuffers_particles", None),
            ("gbuffers_damagedblock", Some("gbuffers_terrain")),
        ] {
            let chain: Vec<&str> = [own].into_iter().chain(more).chain(lit).collect();
            // Without the first few, the next one is found; without all of them, Mako draws it.
            for first in 0..=chain.len() {
                let left = chain.iter().skip(first).map(|name| format!("{name}.fsh"));
                let left: Vec<String> = left.chain(["final.fsh".to_owned()]).collect();
                let files: Vec<_> = left.iter().map(|name| (name.as_str(), MAIN)).collect();
                let pack = compile(&files, &CompileOptions::default())?;
                let found = pack.gbuffers(own).map(|program| program.program.name());
                assert_eq!(found, chain.get(first).copied(), "{own}");
            }
        }
        Ok(())
    }

    #[test]
    fn programs_turn_on_mipmaps() -> Result<(), ShaderPackError> {
        let with = |settings: &str| format!("{settings}\n{MAIN}");
        let composite = with(
            "const bool colortex0MipmapEnabled = true; const bool gaux3MipmapEnabled = true;
const bool colortex9MipmapEnabled = false; const bool colortex16MipmapEnabled = true;
//const bool colortex2MipmapEnabled = true;
#ifdef NEVER
const bool colortex3MipmapEnabled = true;
#endif",
        );
        let last = with("const bool colortex6MipmapEnabled = false;");
        let vertex = "const bool gaux4MipmapEnabled = true;
varying vec2 texcoord; void main() { gl_Position = ftransform(); texcoord = vec2(0.0); }";
        let files = [
            ("composite.vsh", vertex),
            ("composite.fsh", &composite),
            ("final.fsh", &last),
        ];
        let enabled = |pack: &CompiledPack| -> Vec<usize> {
            let all = pack.mipmap_enabled.iter().enumerate();
            all.filter(|(_, on)| **on).map(|(n, _)| n).collect()
        };
        let pack = compile(&files, &CompileOptions::default())?;
        assert_eq!(enabled(&pack), [0, 6, 7]);
        let names = [
            "gcolor",
            "gdepth",
            "gnormal",
            "composite",
            "gaux1",
            "gaux2",
            "gaux3",
            "gaux4",
        ];
        for (n, name) in names.into_iter().enumerate() {
            let source = with(&format!("const bool {name}MipmapEnabled = true;"));
            let pack = compile(&[("final.fsh", &source)], &CompileOptions::default())?;
            assert_eq!(enabled(&pack), [n], "{name}");
        }
        Ok(())
    }

    #[test]
    fn a_shadow_pack_compiles() -> Result<(), ShaderPackError> {
        let read = "const int shadowMapResolution = 2048; // [1024 2048]
const bool shadowHardwareFiltering1 = true;
const float sunPathRotation = -40.0;
const int colortex9Format = RGBA16F;
uniform sampler2DShadow shadowtex1; uniform sampler2D shadowcolor0;
uniform mat4 shadowModelView; uniform mat4 shadowProjection;
varying vec2 texcoord;
/* RENDERTARGETS: 9,10 */
void main() {
    vec4 at = shadowProjection * (shadowModelView * vec4(texcoord, 0.0, 1.0));
    float lit = shadow2D(shadowtex1, at.xyz * 0.5 + 0.5).r;
    gl_FragData[0] = vec4(lit) * texture2D(shadowcolor0, texcoord) / float(shadowMapResolution);
    gl_FragData[1] = vec4(1.0);
}";
        let files = [
            (
                "shadow.fsh",
                "/* DRAWBUFFERS:01 */\nvoid main() { gl_FragColor = vec4(1.0); }",
            ),
            ("shadowcomp.fsh", MAIN),
            ("prepare.fsh", MAIN),
            ("deferred3.fsh", read),
            ("final.fsh", MAIN),
            (
                "shaders.properties",
                "blend.deferred3.colortex9 = off\nshadowEntities=false",
            ),
        ];
        let pack = compile(&files, &CompileOptions::default())?;
        let expected = ["shadow", "shadowcomp", "prepare", "deferred3", "final"];
        assert_eq!(names(&pack), expected);
        assert!(pack.uses_shadows());
        assert_eq!(pack.shadow.params(), [2048.0, 160.0, 0.0, -40.0]);
        assert_eq!(pack.shadow.hardware_filtering, [false, true]);
        assert_eq!(
            pack.buffers[&9].buffer_format(),
            Some(BufferFormat::Rgba16F)
        );
        let deferred = &pack.programs[3];
        assert_eq!(deferred.draw_buffers, [9, 10]);
        assert_eq!(deferred.comparisons, [SHADOWTEX0_BINDING + 1]);
        assert!(deferred.fragment_wgsl.contains("textureSampleCompare"));
        let properties = &pack.properties.pack;
        assert_eq!(properties.blend("deferred3", 9), Some(BlendOverride::Off));
        assert_eq!(properties.shadow_entities, Some(false));
        // `shadow` can do without a color, but a `shadowcomp` has nothing else to draw.
        let source = "/* DRAWBUFFERS:2 */\nvoid main() {}";
        let depth_only = compile(&[("shadow.fsh", source)], &CompileOptions::default())?;
        assert!(depth_only.programs[0].draw_buffers.is_empty());
        assert_eq!(depth_only.programs[0].warnings.len(), 1);
        let bad = compile(&[("shadowcomp.fsh", source)], &CompileOptions::default());
        assert!(bad.is_err());
        Ok(())
    }

    /// What the fragment shader does after the pack's own `main`.
    fn ending(pack: &CompiledPack, program: Program) -> Result<&str, String> {
        let found = pack.program(program).ok_or("no program")?;
        let wgsl = &found.fragment_wgsl;
        let (_, after) = wgsl
            .rsplit_once("mako_user_main();")
            .ok_or("no call of main")?;
        // Nothing is clamped where a `return` could skip it.
        assert_eq!(
            wgsl.matches("clamp(").count(),
            after.matches("clamp(").count()
        );
        Ok(after)
    }

    const UNORM: &str = ", vec4(0f), vec4(1f))";
    const SNORM: &str = ", vec4(-1f), vec4(1f))";

    #[test]
    fn colors_are_clamped_like_their_buffers() -> Result<(), String> {
        let composite = "#version 120
const int compositeFormat = RGBA16F;
const int gaux1Format = RGBA16;
const int gaux2Format = RGBA8_SNORM;
uniform sampler2D gcolor; uniform vec3 sunPosition; varying vec2 texcoord;
/* DRAWBUFFERS:345 */
void main() {
    vec4 color = texture2D(gcolor, texcoord);
    if (color.a < 0.1) discard;
    float rays = -118000.0 * sunPosition.z;
    gl_FragData[0] = color * 4.0;
    gl_FragData[1] = vec4(color.rgb, rays);
    gl_FragData[2] = vec4(rays);
    if (texcoord.x > 0.5) return;
    gl_FragData[1] = vec4(0.0, 0.0, 0.0, -rays);
}";
        let pack = compile(&[("composite.fsh", composite)], &CompileOptions::default())
            .map_err(|error| error.to_string())?;
        let after = ending(&pack, Program::Composite(0))?;
        let clamps = |name: &str, range: &str| {
            let lines = after.lines().map(str::trim);
            let mut lines = lines.filter(|line| line.starts_with(&format!("{name} = clamp(")));
            lines.next().is_some_and(|line| line.contains(range)) && lines.next().is_none()
        };
        assert!(clamps("mako_out1_", UNORM), "{after}");
        assert!(clamps("mako_out2_", SNORM), "{after}");
        assert!(!after.contains("mako_out0_ = "), "{after}");
        assert_eq!(after.matches("clamp(").count(), 2, "{after}");
        Ok(())
    }

    #[test]
    fn every_kind_of_output_is_clamped() -> Result<(), String> {
        let files = [
            // colortex1 is set by a later program, and colortex0 by none.
            (
                "gbuffers_basic.fsh",
                "/* DRAWBUFFERS:210 */\nvoid main() { gl_FragColor = vec4(-1.0); }",
            ),
            (
                "deferred.fsh",
                "#version 330 core
/* RENDERTARGETS: 2,9 */
layout(location = 1) out float fog; layout(location = 0) out vec3 light;
void main() { fog = -1.0; light = vec3(-1.0); }",
            ),
            (
                "composite.fsh",
                "const int colortex1Format = RGBA32F; const int colortex2Format = R11F_G11F_B10F;
const int shadowcolor0Format = RGB16F; const int shadowcolor1Format = RG16_SNORM;
void main() { gl_FragColor = vec4(-1.0); }",
            ),
            (
                "shadow.fsh",
                "/* DRAWBUFFERS:10 */\nvoid main() { gl_FragColor = vec4(-1.0); }",
            ),
            ("final.fsh", MAIN),
        ];
        let pack = compile(&files, &CompileOptions::default()).map_err(|e| e.to_string())?;
        // How many outputs are clamped from 0 to 1, from -1 to 1 and only from below.
        for (program, expected) in [
            (Program::Gbuffers("gbuffers_basic"), (1, 0, 1)),
            (Program::Deferred(0), (1, 0, 1)),
            (Program::Composite(0), (1, 0, 0)),
            (Program::Shadow, (0, 1, 0)),
            (Program::Final, (0, 0, 0)),
        ] {
            let after = ending(&pack, program)?;
            let count = |text| after.matches(text).count();
            let found = (count(UNORM), count(SNORM), count("max("));
            assert_eq!(found, expected, "{}: {after}", program.name());
        }
        Ok(())
    }

    #[test]
    fn dimensions_and_options_choose_programs() -> Result<(), ShaderPackError> {
        let nether = "uniform float far; void main() { gl_FragColor = vec4(far); }";
        let files = [
            ("composite.fsh", MAIN),
            (
                "final.fsh",
                "#define GLOW // glows\nvoid main() { gl_FragColor = vec4(1.0); }",
            ),
            ("world-1/final.fsh", nether),
            ("world-1/deferred.fsh", MAIN),
            (
                "shaders.properties",
                "program.composite.enabled=GLOW\nprogram.world-1/composite.enabled=!GLOW",
            ),
        ];
        let mut options = CompileOptions::default();
        let root = compile(&files, &options)?;
        assert_eq!(names(&root), ["composite", "final"]);
        options.dimension = Some(-1);
        let nether = compile(&files, &options)?;
        assert_eq!(names(&nether), ["deferred", "final"]);
        assert!(nether.programs[1].fragment_wgsl != root.programs[1].fragment_wgsl);
        options.options.insert("GLOW".into(), "false".into());
        assert_eq!(
            names(&compile(&files, &options)?),
            ["deferred", "composite", "final"]
        );
        options.dimension = Some(1);
        assert_eq!(names(&compile(&files, &options)?), ["final"]);
        let only = [("world0/final.fsh", MAIN), ("world1/final.fsh", MAIN)];
        assert_eq!(
            names(&compile(&only, &CompileOptions::default())?),
            ["final"]
        );
        let pack = ShaderPack::new("test", PackFiles::from_texts(&only));
        assert_eq!(pack.dimensions(), BTreeSet::from([0, 1]));
        Ok(())
    }
}
