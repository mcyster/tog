use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io;
use std::path::PathBuf;

mod from_entries;
mod load;
mod ownership;
mod resolve;
#[cfg(test)]
mod tests;

#[derive(Debug)]
pub struct InstructionFile {
    path: PathBuf,
    content: String,
}

impl InstructionFile {
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub fn content(&self) -> &str {
        &self.content
    }
}

#[derive(Debug)]
pub struct InstructionPath {
    entries: Vec<InstructionPathEntry>,
    home_directory: Option<PathBuf>,
}

#[derive(Debug)]
enum InstructionPathEntry {
    Literal(PathBuf),
    Ancestors { file_name: String },
}

#[derive(Debug)]
pub enum InvalidInstructionPath {
    EmptyEntry,
    UnknownDirective(String),
    AncestorFileNameMissing,
}

impl Display for InvalidInstructionPath {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyEntry => write!(formatter, "instruction path entry must not be empty"),
            Self::UnknownDirective(directive) => {
                write!(formatter, "unknown instruction path directive {directive}")
            }
            Self::AncestorFileNameMissing => {
                write!(formatter, "@ancestors must name a file")
            }
        }
    }
}

impl Error for InvalidInstructionPath {}

#[derive(Debug)]
pub enum InstructionPathError {
    WorkingDirectoryUnavailable(io::Error),
    HomeDirectoryUnavailable,
    UnreadableInstructionFile { path: PathBuf, source: io::Error },
    InstructionFileLoad { path: PathBuf, source: io::Error },
}

impl Display for InstructionPathError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WorkingDirectoryUnavailable(source) => {
                write!(formatter, "working directory is not available: {source}")
            }
            Self::HomeDirectoryUnavailable => {
                write!(
                    formatter,
                    "$HOME is referenced but no home directory is available"
                )
            }
            Self::UnreadableInstructionFile { path, source } => {
                write!(
                    formatter,
                    "instruction file {} is not readable: {source}",
                    path.display()
                )
            }
            Self::InstructionFileLoad { path, source } => {
                write!(
                    formatter,
                    "instruction file {} could not be loaded: {source}",
                    path.display()
                )
            }
        }
    }
}

impl Error for InstructionPathError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::WorkingDirectoryUnavailable(source) => Some(source),
            Self::UnreadableInstructionFile { source, .. }
            | Self::InstructionFileLoad { source, .. } => Some(source),
            Self::HomeDirectoryUnavailable => None,
        }
    }
}
