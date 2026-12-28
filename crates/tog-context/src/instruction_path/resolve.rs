use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::ownership::is_owned_by_current_user;
use super::{InstructionPath, InstructionPathEntry, InstructionPathError};

const HOME_VARIABLE: &str = "$HOME/";

impl InstructionPath {
    pub fn resolve(&self, working_directory: &Path) -> Result<Vec<PathBuf>, InstructionPathError> {
        self.resolve_with_ownership(working_directory, &is_owned_by_current_user)
    }

    pub(super) fn resolve_with_ownership(
        &self,
        working_directory: &Path,
        is_owned: &dyn Fn(&Path) -> io::Result<bool>,
    ) -> Result<Vec<PathBuf>, InstructionPathError> {
        if self.entries.is_empty() {
            return Ok(Vec::new());
        }
        let canonical_working_directory = fs::canonicalize(working_directory)
            .map_err(InstructionPathError::WorkingDirectoryUnavailable)?;
        let ancestor_directories =
            owned_ancestor_directories(&canonical_working_directory, is_owned);
        let mut resolved: Vec<PathBuf> = Vec::new();
        for entry in &self.entries {
            match entry {
                InstructionPathEntry::Literal(literal) => {
                    let candidate = self.expand_literal(literal, &canonical_working_directory)?;
                    push_if_existing_owned(candidate, is_owned, &mut resolved)?;
                }
                InstructionPathEntry::Ancestors { file_name } => {
                    for directory in &ancestor_directories {
                        let candidate = directory.join(file_name);
                        push_if_existing_owned(candidate, is_owned, &mut resolved)?;
                    }
                }
            }
        }
        Ok(resolved)
    }

    fn expand_literal(
        &self,
        literal: &Path,
        working_directory: &Path,
    ) -> Result<PathBuf, InstructionPathError> {
        if let Some(relative_path) = literal.to_str().and_then(|s| s.strip_prefix(HOME_VARIABLE)) {
            let home_directory = self
                .home_directory
                .as_deref()
                .ok_or(InstructionPathError::HomeDirectoryUnavailable)?;
            return Ok(home_directory.join(relative_path));
        }
        if literal.is_absolute() {
            Ok(literal.to_path_buf())
        } else {
            Ok(working_directory.join(literal))
        }
    }
}

fn owned_ancestor_directories(
    working_directory: &Path,
    is_owned: &dyn Fn(&Path) -> io::Result<bool>,
) -> Vec<PathBuf> {
    let mut owned_directories: Vec<PathBuf> = Vec::new();
    for ancestor in working_directory.ancestors() {
        match is_owned(ancestor) {
            Ok(true) => owned_directories.push(ancestor.to_path_buf()),
            _ => break,
        }
    }
    owned_directories.reverse();
    owned_directories
}

fn push_if_existing_owned(
    candidate: PathBuf,
    is_owned: &dyn Fn(&Path) -> io::Result<bool>,
    resolved: &mut Vec<PathBuf>,
) -> Result<(), InstructionPathError> {
    let candidate_metadata = match fs::symlink_metadata(&candidate) {
        Ok(metadata) if metadata.file_type().is_symlink() => return Ok(()),
        Ok(metadata) => metadata,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(InstructionPathError::UnreadableInstructionFile {
                path: candidate,
                source,
            });
        }
    };
    match fs::canonicalize(&candidate) {
        Ok(canonical_path) => {
            let canonical_metadata = fs::metadata(&canonical_path).map_err(|source| {
                InstructionPathError::UnreadableInstructionFile {
                    path: canonical_path.clone(),
                    source,
                }
            })?;
            if !same_file(&candidate_metadata, &canonical_metadata) {
                return Ok(());
            }
            match is_owned(&canonical_path) {
                Ok(true) => {
                    if !resolved.contains(&canonical_path) {
                        resolved.push(canonical_path);
                    }
                    Ok(())
                }
                Ok(false) => Ok(()),
                Err(source) => Err(InstructionPathError::UnreadableInstructionFile {
                    path: canonical_path,
                    source,
                }),
            }
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(InstructionPathError::UnreadableInstructionFile {
            path: candidate,
            source,
        }),
    }
}

#[cfg(unix)]
fn same_file(first: &fs::Metadata, second: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    first.dev() == second.dev() && first.ino() == second.ino()
}

#[cfg(not(unix))]
fn same_file(_first: &fs::Metadata, _second: &fs::Metadata) -> bool {
    true
}
