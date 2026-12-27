use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{InstructionPath, InstructionPathEntry, InstructionPathError, user_id_of};

impl InstructionPath {
    pub fn resolve(&self, working_directory: &Path) -> Result<Vec<PathBuf>, InstructionPathError> {
        if self.entries.is_empty() {
            return Ok(Vec::new());
        }
        let canonical_working_directory = fs::canonicalize(working_directory)
            .map_err(InstructionPathError::WorkingDirectoryUnavailable)?;
        let ancestor_directories =
            owned_ancestor_directories(&canonical_working_directory, self.owned_user_id);
        let mut resolved: Vec<PathBuf> = Vec::new();
        for entry in &self.entries {
            match entry {
                InstructionPathEntry::Literal(literal) => {
                    let candidate = absolute_candidate(literal, &canonical_working_directory);
                    push_if_existing_owned(candidate, self.owned_user_id, &mut resolved)?;
                }
                InstructionPathEntry::Ancestors { file_name } => {
                    for directory in &ancestor_directories {
                        let candidate = directory.join(file_name);
                        push_if_existing_owned(candidate, self.owned_user_id, &mut resolved)?;
                    }
                }
            }
        }
        Ok(resolved)
    }
}

fn absolute_candidate(literal: &Path, working_directory: &Path) -> PathBuf {
    if literal.is_absolute() {
        literal.to_path_buf()
    } else {
        working_directory.join(literal)
    }
}

fn push_if_existing_owned(
    candidate: PathBuf,
    owned_user_id: u32,
    resolved: &mut Vec<PathBuf>,
) -> Result<(), InstructionPathError> {
    match fs::canonicalize(&candidate) {
        Ok(canonical_path) => {
            let owner_user_id = user_id_of(&canonical_path).map_err(|source| {
                InstructionPathError::UnreadableInstructionFile {
                    path: canonical_path.clone(),
                    source,
                }
            })?;
            if owner_user_id != owned_user_id {
                return Err(InstructionPathError::UnownedInstructionFile(canonical_path));
            }
            if !resolved.contains(&canonical_path) {
                resolved.push(canonical_path);
            }
            Ok(())
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(InstructionPathError::UnreadableInstructionFile {
            path: candidate,
            source,
        }),
    }
}

fn owned_ancestor_directories(working_directory: &Path, owned_user_id: u32) -> Vec<PathBuf> {
    let mut owned_directories: Vec<PathBuf> = Vec::new();
    for ancestor in working_directory.ancestors() {
        match user_id_of(ancestor) {
            Ok(owner_user_id) if owner_user_id == owned_user_id => {
                owned_directories.push(ancestor.to_path_buf());
            }
            _ => break,
        }
    }
    owned_directories.reverse();
    owned_directories
}
