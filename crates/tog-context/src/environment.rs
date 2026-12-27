use std::path::{Path, PathBuf};

use crate::instruction_path::InstructionPath;

mod from_process;
#[cfg(test)]
mod tests;

pub struct Environment {
    data_directory: PathBuf,
    instruction_path: InstructionPath,
}

impl Environment {
    pub fn data_directory(&self) -> &Path {
        &self.data_directory
    }

    pub fn instruction_path(&self) -> &InstructionPath {
        &self.instruction_path
    }
}
