use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::private_directory;
use tog_context::session::{Session, SessionId, SessionKey, UnixSessionKey};

const SESSIONS_DIRECTORY_NAME: &str = "sessions";
const BINDINGS_DIRECTORY_NAME: &str = "bindings";
const SESSION_FILE_NAME: &str = "session.json";

#[derive(Deserialize, Serialize)]
pub(super) struct SessionBinding {
    pub(super) key: SessionKey,
    pub(super) session_id: SessionId,
}

pub(super) fn session_path(root_directory: &Path, session_id: SessionId) -> PathBuf {
    root_directory
        .join(SESSIONS_DIRECTORY_NAME)
        .join(session_id.storage_key())
        .join(SESSION_FILE_NAME)
}

pub(super) fn binding_path(root_directory: &Path, key: &SessionKey) -> PathBuf {
    root_directory
        .join(BINDINGS_DIRECTORY_NAME)
        .join(format!("{}.json", key.storage_key()))
}

pub(super) fn read_session(path: &Path) -> io::Result<Option<Session>> {
    read_json(path)
}

pub(super) fn write_session(path: &Path, session: &Session) -> io::Result<()> {
    write_json(path, session)
}

pub(super) fn read_binding(path: &Path) -> io::Result<Option<SessionBinding>> {
    let Some(binding): Option<SessionBinding> = read_json(path)? else {
        return Ok(None);
    };
    validate_key(&binding.key)?;
    Ok(Some(binding))
}

pub(super) fn write_binding(path: &Path, key: SessionKey, session_id: SessionId) -> io::Result<()> {
    write_json(path, &SessionBinding { key, session_id })
}

fn validate_key(key: &SessionKey) -> io::Result<()> {
    match key {
        SessionKey::UnixSession(unix_key) => UnixSessionKey::new(
            unix_key.session_id(),
            unix_key.boot_id().to_owned(),
            unix_key.leader_start_time(),
        )
        .map(|_| ())
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a session binding has an invalid key",
            )
        }),
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    serde_json::from_slice(&bytes).map(Some).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid persisted file: {error}"),
        )
    })
}

fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let parent_directory = path
        .parent()
        .ok_or_else(|| io::Error::other("a persisted file has no parent directory"))?;
    private_directory::create(parent_directory)?;
    let mut bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    File::open(parent_directory)?.sync_all()
}
