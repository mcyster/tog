use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use rustix::fs::{FlockOperation, flock};

use super::LOCK_FILE_NAME;

pub(super) struct ExclusiveLock {
    file: File,
}

pub(super) fn exclusive(conversation_directory: &Path) -> io::Result<ExclusiveLock> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(conversation_directory.join(LOCK_FILE_NAME))?;
    flock(&file, FlockOperation::LockExclusive).map_err(io::Error::from)?;
    Ok(ExclusiveLock { file })
}

impl Drop for ExclusiveLock {
    fn drop(&mut self) {
        let _ = flock(&self.file, FlockOperation::Unlock);
    }
}
