//! OptiFine-style GLSL shader packs, turned into WGSL.
//!
//! [`load`] reads a pack (folder or `.zip`), [`ShaderPack::compile`] turns its programs into WGSL modules that
//! follow the bindings in [`layout`]. Nothing here touches a GPU.

mod budget;
mod error;
pub mod expr;
mod files;
pub mod layout;
mod lex;
mod options;
mod pack;
mod preprocess;
mod properties;
mod translate;

pub use error::{ShaderPackError, SourceError, SourceErrorKind};
pub use options::{
    Language, OptionDef, OptionKind, changed_options, load_option_values, options_path,
    parse_option_values, save_option_values, write_option_values,
};
pub use pack::{
    BufferSettings, CompileOptions, CompiledPack, CompiledProgram, DUMP_ENV, GBUFFERS, Program,
    ShaderPack, load,
};
pub use properties::{BlockIds, Profile, Properties};
