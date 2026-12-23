use std::fmt;

use crate::budget::{MAX_ERROR_BYTES, shorten_to};

#[derive(Debug, thiserror::Error)]
pub enum ShaderPackError {
    #[error("\"{0}\" is not a valid shader pack name")]
    BadName(String),
    #[error("{pack}: cannot read the shader pack: {source}")]
    Io {
        pack: String,
        source: std::io::Error,
    },
    #[error("{pack}: cannot open the shader pack: {source}")]
    Zip {
        pack: String,
        source: zip::result::ZipError,
    },
    #[error("{pack}: \"{path}\" leaves the shader pack")]
    PathTraversal { pack: String, path: String },
    #[error("{pack}: {what} is too large")]
    TooLarge { pack: String, what: String },
    #[error("{0}: there are no GLSL programs in shaders/")]
    NoPrograms(String),
    #[error(transparent)]
    Source(#[from] SourceError),
}

impl ShaderPackError {
    /// Where in the pack's own files the error is, if it is about one of them.
    pub fn source_error(&self) -> Option<&SourceError> {
        match self {
            Self::Source(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceErrorKind {
    Include,
    IncludeCycle,
    Preprocess,
    /// Valid for OptiFine, but not something we can run.
    Unsupported,
    Parse,
    Validate,
    Write,
}

/// An error in a pack's source. `file` is relative to `shaders/` and `line` counts from 1 in that file, before
/// includes and translation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceError {
    pub pack: String,
    pub file: String,
    pub line: Option<u32>,
    pub kind: SourceErrorKind,
    pub message: String,
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.pack, self.file)?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        write!(f, ": {}", self.message)
    }
}

impl std::error::Error for SourceError {}

/// A [`SourceError`] before anybody said which pack it is in.
#[derive(Debug)]
pub(crate) struct Fault {
    pub kind: SourceErrorKind,
    pub file: String,
    pub line: Option<u32>,
    pub message: String,
}

impl Fault {
    pub fn in_pack(self, pack: &str) -> ShaderPackError {
        ShaderPackError::Source(SourceError {
            pack: pack.to_owned(),
            file: self.file,
            line: self.line,
            kind: self.kind,
            message: shorten_to(self.message, MAX_ERROR_BYTES),
        })
    }
}
