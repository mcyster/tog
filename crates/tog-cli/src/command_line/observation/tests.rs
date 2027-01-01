use std::fs;
use std::path::PathBuf;

use tog_engine::ObservationProvider;

use super::WorkingDirectoryProvider;

fn temporary_directory() -> PathBuf {
    std::env::temp_dir().join(format!(
        "tog-working-directory-test-{}",
        uuid::Uuid::now_v7()
    ))
}

#[test]
fn working_directory_provider_proposes_the_working_directory_observation() {
    let directory = temporary_directory();
    fs::create_dir_all(&directory).expect("the working directory should be created");
    let provider = WorkingDirectoryProvider::try_new(directory.clone())
        .expect("the provider should be constructed");

    let proposed = provider.propose().expect("a proposal should be offered");
    assert_eq!(proposed.source().as_str(), "cli.cwd");
    assert_eq!(proposed.content(), directory.to_string_lossy());
}

#[test]
fn working_directory_provider_rejects_a_missing_directory() {
    let directory = temporary_directory();

    let error = WorkingDirectoryProvider::try_new(directory)
        .expect_err("a missing working directory should be rejected");
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn working_directory_provider_rejects_a_file() {
    let directory = temporary_directory();
    fs::create_dir_all(&directory).expect("the directory should be created");
    let file = directory.join("instructions.md");
    fs::write(&file, "content").expect("the file should be written");

    let error = WorkingDirectoryProvider::try_new(file)
        .expect_err("a file working directory should be rejected");
    assert_eq!(error.kind(), std::io::ErrorKind::NotADirectory);
}

#[cfg(unix)]
#[test]
fn working_directory_provider_rejects_a_non_utf8_directory() {
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::ffi::OsStringExt;

    let directory = temporary_directory();
    fs::create_dir_all(&directory).expect("the directory should be created");
    let non_utf8_directory = directory.join(OsString::from_vec(vec![0xc3, 0x28]));
    fs::create_dir(&non_utf8_directory).expect("the non-utf8 directory should be created");

    let error = WorkingDirectoryProvider::try_new(non_utf8_directory)
        .expect_err("a non-utf8 working directory should be rejected");
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("not valid UTF-8"));
}
