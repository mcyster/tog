use std::fs;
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
                let content = fs::read_to_string(&path).map_err(|source| {
                    InstructionPathError::InstructionFileLoad {
                        path: path.clone(),
                        source,
                    }
                })?;
                Ok(InstructionFile { path, content })
            })
            .collect()
    }
}
