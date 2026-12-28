#[cfg(unix)]
use std::fs;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use super::{InstructionFile, InstructionPath, InstructionPathError};

impl InstructionPath {
    pub fn load(
        &self,
        working_directory: &Path,
    ) -> Result<Vec<InstructionFile>, InstructionPathError> {
        self.resolve(working_directory)?
            .into_iter()
            .map(|path| {
                let content = read_instruction_file(&path).map_err(|source| {
                    InstructionPathError::InstructionFileLoad {
                        path: path.clone(),
                        source,
                    }
                })?;
                if content.trim().is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(InstructionFile { path, content }))
                }
            })
            .filter_map(|result| result.transpose())
            .collect()
    }
}

#[cfg(unix)]
fn read_instruction_file(path: &Path) -> io::Result<String> {
    use std::os::unix::fs::OpenOptionsExt;

    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(path)?;
    read_to_string(file)
}

#[cfg(not(unix))]
fn read_instruction_file(path: &Path) -> io::Result<String> {
    read_to_string(File::open(path)?)
}

fn read_to_string(mut file: File) -> io::Result<String> {
    let mut content = String::new();
    file.read_to_string(&mut content)?;
    Ok(content)
}
