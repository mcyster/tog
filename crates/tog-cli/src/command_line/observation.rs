use std::fs;
use std::io;
use std::path::PathBuf;

use tog_conversation::{Observation, ObservationSource};
use tog_engine::ObservationProvider;

#[derive(Debug)]
pub(super) struct WorkingDirectoryProvider {
    observation: Observation,
}

impl ObservationProvider for WorkingDirectoryProvider {
    fn propose(&self) -> Option<Observation> {
        Some(self.observation.clone())
    }
}

impl WorkingDirectoryProvider {
    const SOURCE: &str = "cli.cwd";

    pub fn try_new(working_directory: PathBuf) -> io::Result<Self> {
        validate_working_directory(&working_directory)?;
        let content = working_directory
            .into_os_string()
            .into_string()
            .map_err(|path| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "the working directory {} is not valid UTF-8",
                        path.to_string_lossy()
                    ),
                )
            })?;
        let source =
            ObservationSource::try_new(Self::SOURCE.to_owned()).map_err(io::Error::other)?;
        let observation = Observation::try_new(source, content).map_err(io::Error::other)?;
        Ok(Self { observation })
    }
}

fn validate_working_directory(working_directory: &std::path::Path) -> io::Result<()> {
    let metadata = fs::metadata(working_directory)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotADirectory,
            format!(
                "the working directory {} is not a directory",
                working_directory.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
