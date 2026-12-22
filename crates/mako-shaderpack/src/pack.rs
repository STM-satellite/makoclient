use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::error::{Fault, ShaderPackError};
use crate::files::{PackFiles, valid_pack_name};
use crate::lex::lex;
use crate::preprocess::{OptionDef, Preprocessed, preprocess, property_lines, scan_options};
use crate::properties::{BlockIds, Properties};
pub use crate::translate::BufferSettings;
use crate::translate::{DEFAULT_VERTEX, directives, translate};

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

/// In the order they run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Program {
    /// One of the names in [`GBUFFERS`].
    Gbuffers(&'static str),
    Composite(u8),
    Final,
}

impl Program {
    pub fn parse(name: &str) -> Option<Self> {
        if name == "final" {
            return Some(Self::Final);
        }
        if let Some(index) = COMPOSITES.iter().position(|known| *known == name) {
            return u8::try_from(index).ok().map(Self::Composite);
        }
        let (known, _) = GBUFFERS.iter().find(|(known, _)| *known == name)?;
        Some(Self::Gbuffers(known))
    }

    /// The file name without its extension.
    pub fn name(self) -> &'static str {
        match self {
            Self::Gbuffers(name) => name,
            Self::Composite(index) => COMPOSITES.get(usize::from(index)).unwrap_or(&"composite"),
            Self::Final => "final",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CompileOptions {
    /// Chosen values by option name; toggles take `true` and `false`. The rest keep the pack's defaults.
    pub options: BTreeMap<String, String>,
    /// Write the GLSL and WGSL of each stage to `<dir>/<pack>/`.
    pub dump_dir: Option<PathBuf>,
}

impl CompileOptions {
    /// Default options; dumps below `packs_dir` if [`DUMP_ENV`] says so.
    pub fn from_env(packs_dir: &Path) -> Self {
        let dump = std::env::var_os(DUMP_ENV).is_some_and(|value| value == "1");
        Self {
            options: BTreeMap::new(),
            dump_dir: dump.then(|| packs_dir.join(DUMP_DIR)),
        }
    }
}

/// A pack in memory, not translated yet.
#[derive(Debug, Clone)]
pub struct ShaderPack {
    name: String,
    files: PackFiles,
    programs: Vec<Program>,
    options: BTreeMap<String, OptionDef>,
}

/// A program as WGSL. Entry points, bindings and vertex inputs are those in [`crate::layout`].
#[derive(Debug, Clone)]
pub struct CompiledProgram {
    pub program: Program,
    pub vertex_wgsl: String,
    pub fragment_wgsl: String,
    /// Color attachment `i` is `colortex{draw_buffers[i]}`.
    pub draw_buffers: Vec<u8>,
    /// The attachments the fragment shader writes. The others need an empty write mask.
    pub outputs: Vec<u8>,
    /// Locations from [`crate::layout::vertex`] that the vertex shader reads.
    pub vertex_inputs: Vec<u32>,
    /// Bindings in [`crate::layout::TEXTURES_GROUP`] that the program reads, without the samplers.
    pub textures: Vec<u32>,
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
    pub properties: Properties,
    pub block_ids: BlockIds,
}

/// Reads the pack called `name` (a folder or a `.zip`) from the packs folder.
pub fn load(packs_dir: &Path, name: &str) -> Result<ShaderPack, ShaderPackError> {
    if !valid_pack_name(name) {
        return Err(ShaderPackError::BadName(name.escape_debug().to_string()));
    }
    let files = PackFiles::open(&packs_dir.join(name), name)?;
    let mut programs: Vec<Program> = files
        .iter()
        .filter_map(|(path, _)| Program::parse(path.strip_suffix(".fsh")?))
        .collect();
    programs.sort_unstable();
    if programs.is_empty() {
        return Err(ShaderPackError::NoPrograms(name.to_owned()));
    }
    Ok(ShaderPack {
        name: name.to_owned(),
        options: scan_options(&files),
        files,
        programs,
    })
}

impl ShaderPack {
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

    fn lines(&self, path: &str, options: &CompileOptions) -> Result<Vec<String>, ShaderPackError> {
        property_lines(&self.files, path, &self.options, &options.options)
            .map_err(|fault| fault.in_pack(&self.name))
    }

    /// `shaders.properties`; empty if the pack has none.
    pub fn properties(&self, options: &CompileOptions) -> Result<Properties, ShaderPackError> {
        let lines = self.lines("shaders.properties", options)?;
        Ok(Properties::parse(&lines))
    }

    /// `block.properties`; empty if the pack has none.
    pub fn block_ids(&self, options: &CompileOptions) -> Result<BlockIds, ShaderPackError> {
        Ok(BlockIds::parse(&self.lines("block.properties", options)?))
    }

    /// Translates every program. The first error ends it.
    pub fn compile(&self, options: &CompileOptions) -> Result<CompiledPack, ShaderPackError> {
        let mut buffers = BTreeMap::new();
        let mut programs = Vec::with_capacity(self.programs.len());
        for program in &self.programs {
            let compiled = self
                .program(*program, options, &mut buffers)
                .map_err(|fault| fault.in_pack(&self.name))?;
            programs.push(compiled);
        }
        Ok(CompiledPack {
            name: self.name.clone(),
            programs,
            buffers,
            properties: self.properties(options)?,
            block_ids: self.block_ids(options)?,
        })
    }

    fn program(
        &self,
        program: Program,
        options: &CompileOptions,
        buffers: &mut BTreeMap<u8, BufferSettings>,
    ) -> Result<CompiledProgram, Fault> {
        let name = program.name();
        let fragment = preprocess(&self.files, &format!("{name}.fsh"), &options.options)?;
        let path = format!("{name}.vsh");
        let vertex = if self.files.get(&path).is_some() {
            preprocess(&self.files, &path, &options.options)?
        } else {
            let mut tokens = lex(DEFAULT_VERTEX, 0, 1);
            // The version line.
            tokens.retain(|token| token.line > 1);
            Preprocessed {
                tokens,
                comments: Vec::new(),
                files: vec![path],
            }
        };
        let found = directives(&fragment)?;
        let mut dump = |file: &str, text: &str| self.dump(options, name, file, text);
        let translated = translate(vertex, fragment, found.draw_buffers.len(), &mut dump)?;
        for warning in &translated.warnings {
            log::warn!("shader pack {}: {name}: {warning}", self.name);
        }
        for (buffer, settings) in found.settings {
            let known: &mut BufferSettings = buffers.entry(buffer).or_default();
            known.format = settings.format.or(known.format.take());
            known.clear = settings.clear.or(known.clear);
            known.clear_color = settings.clear_color.or(known.clear_color);
        }
        Ok(CompiledProgram {
            program,
            vertex_wgsl: translated.vertex_wgsl,
            fragment_wgsl: translated.fragment_wgsl,
            draw_buffers: found.draw_buffers,
            outputs: translated.outputs,
            vertex_inputs: translated.vertex_inputs,
            textures: translated.textures,
            warnings: translated.warnings,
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

impl CompiledPack {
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
