use std::path::{Path, PathBuf};

use super::{InstructionPath, InstructionPathEntry, InvalidInstructionPath, user_id_of};

const ENTRY_SEPARATOR: char = ':';
const ANCESTORS_DIRECTIVE: &str = "@ancestors/";
const HOME_VARIABLE: &str = "$HOME/";

impl InstructionPath {
    pub fn try_from_entries(
        unparsed_entries: &str,
        home_directory: Option<&Path>,
    ) -> Result<Self, InvalidInstructionPath> {
        if unparsed_entries.is_empty() {
            return Ok(Self {
                entries: Vec::new(),
                owned_user_id: 0,
            });
        }
        let home_directory = home_directory.ok_or(InvalidInstructionPath::HomeDirectoryRequired)?;
        let owned_user_id =
            user_id_of(home_directory).map_err(InvalidInstructionPath::HomeDirectoryUnavailable)?;
        let entries = unparsed_entries
            .split(ENTRY_SEPARATOR)
            .map(|unparsed_entry| parse_entry(unparsed_entry.trim(), home_directory))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            entries,
            owned_user_id,
        })
    }
}

fn parse_entry(
    unparsed_entry: &str,
    home_directory: &Path,
) -> Result<InstructionPathEntry, InvalidInstructionPath> {
    if unparsed_entry.is_empty() {
        return Err(InvalidInstructionPath::EmptyEntry);
    }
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
    Ok(InstructionPathEntry::Literal(expand_home_reference(
        unparsed_entry,
        home_directory,
    )))
}

fn expand_home_reference(unparsed_path: &str, home_directory: &Path) -> PathBuf {
    if let Some(relative_path) = unparsed_path.strip_prefix(HOME_VARIABLE) {
        return home_directory.join(relative_path);
    }
    PathBuf::from(unparsed_path)
}
