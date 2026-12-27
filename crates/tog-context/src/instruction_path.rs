use std::error::Error;
use std::fmt::{Display, Formatter};
use std::io;
use std::path::PathBuf;

mod from_entries;
mod resolve;
#[cfg(test)]
mod tests;

#[derive(Debug)]
pub struct InstructionPath {
    entries: Vec<InstructionPathEntry>,
    owned_user_id: u32,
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
    HomeDirectoryRequired,
    HomeDirectoryUnavailable(io::Error),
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
            Self::HomeDirectoryRequired => {
                write!(formatter, "instruction path requires a home directory")
            }
            Self::HomeDirectoryUnavailable(source) => {
                write!(formatter, "home directory is not readable: {source}")
            }
        }
    }
}

impl Error for InvalidInstructionPath {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::HomeDirectoryUnavailable(source) => Some(source),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub enum InstructionPathError {
    WorkingDirectoryUnavailable(io::Error),
    UnreadableInstructionFile { path: PathBuf, source: io::Error },
    UnownedInstructionFile(PathBuf),
}

impl Display for InstructionPathError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WorkingDirectoryUnavailable(source) => {
                write!(formatter, "working directory is not available: {source}")
            }
            Self::UnreadableInstructionFile { path, source } => {
                write!(
                    formatter,
                    "instruction file {} is not readable: {source}",
                    path.display()
                )
            }
            Self::UnownedInstructionFile(path) => {
                write!(
                    formatter,
                    "instruction file {} is not owned by the user",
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
            Self::UnreadableInstructionFile { source, .. } => Some(source),
            Self::UnownedInstructionFile(_) => None,
        }
    }
}

#[cfg(unix)]
fn user_id_of(path: &std::path::Path) -> io::Result<u32> {
    use std::os::unix::fs::MetadataExt;
    Ok(std::fs::metadata(path)?.uid())
}

#[cfg(not(unix))]
fn user_id_of(path: &std::path::Path) -> io::Result<u32> {
    let _ = path;
    Ok(0)
}
