use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::{InstructionPath, InstructionPathEntry, InvalidInstructionPath};

const ANCESTORS_DIRECTIVE: &str = "@ancestors/";

impl InstructionPath {
    pub fn try_from_entries(
        unparsed_entries: impl AsRef<OsStr>,
        home_directory: Option<&Path>,
    ) -> Result<Self, InvalidInstructionPath> {
        let unparsed_entries = unparsed_entries.as_ref();
        if unparsed_entries.is_empty() {
            return Ok(Self {
                entries: Vec::new(),
                home_directory: home_directory.map(Path::to_path_buf),
            });
        }
        let entries = env::split_paths(unparsed_entries)
            .map(parse_entry)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            entries,
            home_directory: home_directory.map(Path::to_path_buf),
        })
    }
}

fn parse_entry(unparsed_entry: PathBuf) -> Result<InstructionPathEntry, InvalidInstructionPath> {
    if unparsed_entry.as_os_str().is_empty() {
        return Err(InvalidInstructionPath::EmptyEntry);
    }
    if let Some(unparsed_entry) = unparsed_entry.to_str() {
        if unparsed_entry == "@ancestors" {
            return Err(InvalidInstructionPath::AncestorFileNameMissing);
        }
        if let Some(file_name) = unparsed_entry.strip_prefix(ANCESTORS_DIRECTIVE) {
            if file_name.is_empty() {
                return Err(InvalidInstructionPath::AncestorFileNameMissing);
            }
            return Ok(InstructionPathEntry::Ancestors {
                file_name: file_name.to_owned(),
            });
        }
        if unparsed_entry.starts_with('@') {
            return Err(InvalidInstructionPath::UnknownDirective(
                unparsed_entry.to_owned(),
            ));
        }
    }
    Ok(InstructionPathEntry::Literal(unparsed_entry))
}
