use std::io;
use std::path::Path;

#[cfg(unix)]
pub(super) fn is_owned_by_current_user(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let effective_user_id = rustix::process::geteuid().as_raw();
    Ok(std::fs::metadata(path)?.uid() == effective_user_id)
}

#[cfg(not(unix))]
pub(super) fn is_owned_by_current_user(_path: &Path) -> io::Result<bool> {
    Ok(true)
}
