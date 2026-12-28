use std::env;
use std::io;
use std::path::{Path, PathBuf};

use super::Environment;
use crate::instruction_path::InstructionPath;

const DEFAULT_INSTRUCTION_PATH_ENTRIES: [&str; 2] =
    ["$HOME/.tog/AGENTS.md", "@ancestors/AGENTS.md"];

impl Environment {
    pub fn try_from_process() -> io::Result<Self> {
        let home_directory = env::var_os("HOME").map(PathBuf::from);
        let data_directory = resolve_data_directory(home_directory.as_deref())?;
        let configured_entries = match env::var("TOG_INSTRUCTION_PATH") {
            Ok(unparsed_entries) => Some(unparsed_entries),
            Err(env::VarError::NotPresent) => None,
            Err(env::VarError::NotUnicode(_)) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "TOG_INSTRUCTION_PATH must be valid UTF-8",
                ));
            }
        };
        let instruction_path =
            instruction_path_from_config(home_directory.as_deref(), configured_entries.as_deref())?;
        Ok(Self {
            data_directory,
            instruction_path,
        })
    }
}

fn resolve_data_directory(home_directory: Option<&Path>) -> io::Result<PathBuf> {
    if let Some(configured_directory) = env::var_os("TOG_DATA_DIR") {
        Ok(PathBuf::from(configured_directory))
    } else if let Some(data_home) = env::var_os("XDG_DATA_HOME") {
        Ok(PathBuf::from(data_home).join("tog"))
    } else if let Some(home_directory) = home_directory {
        Ok(home_directory.join(".local/share/tog"))
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "TOG_DATA_DIR, XDG_DATA_HOME, or HOME must be set",
        ))
    }
}

pub(super) fn instruction_path_from_config(
    home_directory: Option<&Path>,
    configured_entries: Option<&str>,
) -> io::Result<InstructionPath> {
    match (configured_entries, home_directory) {
        (Some(unparsed_entries), _) => parse_instruction_path(unparsed_entries, home_directory),
        (None, Some(_)) => default_instruction_path(home_directory),
        (None, None) => parse_instruction_path("", home_directory),
    }
}

fn default_instruction_path(home_directory: Option<&Path>) -> io::Result<InstructionPath> {
    let joined_entries = env::join_paths(DEFAULT_INSTRUCTION_PATH_ENTRIES)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    parse_instruction_path(joined_entries, home_directory)
}

fn parse_instruction_path(
    unparsed_entries: impl AsRef<std::ffi::OsStr>,
    home_directory: Option<&Path>,
) -> io::Result<InstructionPath> {
    InstructionPath::try_from_entries(unparsed_entries, home_directory)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}
