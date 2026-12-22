//! OptiFine-style GLSL shader packs, turned into WGSL.
//!
//! [`load`] reads a pack (folder or `.zip`), [`ShaderPack::compile`] turns its programs into WGSL modules that
//! follow the bindings in [`layout`]. Nothing here touches a GPU.

mod error;
mod files;
pub mod layout;
mod lex;
mod pack;
mod preprocess;
mod properties;
mod translate;

pub use error::{ShaderPackError, SourceError, SourceErrorKind};
pub use pack::{
    BufferSettings, CompileOptions, CompiledPack, CompiledProgram, DUMP_ENV, GBUFFERS, Program,
    ShaderPack, load,
};
pub use preprocess::{OptionDef, OptionKind};
pub use properties::{BlockIds, Profile, Properties};
