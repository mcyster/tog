use std::fs;
use std::io;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

mod lock;

#[cfg(test)]
mod tests;

use tog_session::{Session, SessionKey, SessionStore, SessionStoreError};

use crate::private_directory;

const SESSIONS_DIRECTORY_NAME: &str = "sessions";
const SESSION_FILE_NAME: &str = "session.json";
const LOCK_FILE_NAME: &str = "session.lock";

pub struct FileSessionStore {
    root_directory: PathBuf,
}

impl FileSessionStore {
    pub fn new(root_directory: PathBuf) -> io::Result<Self> {
        private_directory::create(&root_directory)?;
        private_directory::create(&root_directory.join(SESSIONS_DIRECTORY_NAME))?;
        Ok(Self { root_directory })
    }

    fn session_directory(&self, key: &SessionKey) -> PathBuf {
        self.root_directory
            .join(SESSIONS_DIRECTORY_NAME)
            .join(key.storage_key())
    }

    fn session_path(&self, key: &SessionKey) -> PathBuf {
        self.session_directory(key).join(SESSION_FILE_NAME)
    }
}

impl SessionStore for FileSessionStore {
    fn get(&self, key: &SessionKey) -> Result<Option<Session>, SessionStoreError> {
        let session_path = self.session_path(key);
        let bytes = match fs::read(&session_path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(SessionStoreError::from(error)),
        };
        let session = serde_json::from_slice(&bytes).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid session data: {error}"),
            )
        })?;
        Ok(Some(session))
    }

    fn save(&self, key: &SessionKey, session: &Session) -> Result<(), SessionStoreError> {
        let session_directory = self.session_directory(key);
        private_directory::create(&session_directory)?;
        let _lock = lock::exclusive(&session_directory)?;
        let encoded = serde_json::to_vec(session).map_err(io::Error::other)?;
        atomic_write(&session_directory, SESSION_FILE_NAME, &encoded)?;
        Ok(())
    }
}

fn atomic_write(directory: &Path, file_name: &str, bytes: &[u8]) -> io::Result<()> {
    let final_path = directory.join(file_name);
    let temporary_path = directory.join(format!(".{file_name}.tmp"));
    let mut temporary_file = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&temporary_path)?;
    temporary_file.write_all(bytes)?;
    temporary_file.sync_all()?;
    fs::rename(&temporary_path, &final_path)?;
    Ok(())
}
