use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::from_process::instruction_path_from_config;

static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

fn unique_home_directory() -> PathBuf {
    let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
    let directory =
        std::env::temp_dir().join(format!("tog-environment-{}-{sequence}", std::process::id()));
    fs::create_dir_all(&directory).expect("the test directory should be creatable");
    directory
}

fn write_file(path: &Path, content: &str) {
    let parent = path.parent().expect("the file should have a parent");
    fs::create_dir_all(parent).expect("the parent directory should be creatable");
    fs::write(path, content).expect("the file should be writable");
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).expect("the path should canonicalize")
}

fn joined_entries(entries: &[&str]) -> String {
    std::env::join_paths(entries)
        .expect("the test entries should join")
        .into_string()
        .expect("the joined entries should be valid UTF-8")
}

#[test]
fn the_default_instruction_path_uses_the_home_directory_and_ancestors() {
    let home_directory = unique_home_directory();
    write_file(&home_directory.join(".tog/AGENTS.md"), "content");
    let project = home_directory.join("project");
    write_file(&project.join("AGENTS.md"), "content");

    let instruction_path = instruction_path_from_config(Some(&home_directory), None)
        .expect("the default config should parse");
    let resolved = instruction_path
        .resolve(&project)
        .expect("resolution should succeed");

    assert_eq!(
        resolved,
        vec![
            canonical(&home_directory.join(".tog/AGENTS.md")),
            canonical(&project.join("AGENTS.md")),
        ]
    );
}

#[test]
fn an_explicit_instruction_path_overrides_the_default() {
    let home_directory = unique_home_directory();
    write_file(&home_directory.join("personal.md"), "content");
    let configured = joined_entries(&["$HOME/personal.md", "@ancestors/CLAUDE.md"]);

    let instruction_path = instruction_path_from_config(Some(&home_directory), Some(&configured))
        .expect("the configured instruction path should parse");
    let resolved = instruction_path
        .resolve(&home_directory)
        .expect("resolution should succeed");

    assert_eq!(
        resolved,
        vec![canonical(&home_directory.join("personal.md"))]
    );
}

#[test]
fn an_empty_instruction_path_disables_instructions() {
    let home_directory = unique_home_directory();
    write_file(&home_directory.join("AGENTS.md"), "content");

    let instruction_path = instruction_path_from_config(Some(&home_directory), Some(""))
        .expect("an empty instruction path should parse");
    let resolved = instruction_path
        .resolve(&home_directory)
        .expect("resolution should succeed");

    assert!(resolved.is_empty());
}

#[test]
fn without_a_home_directory_the_default_is_disabled() {
    let instruction_path =
        instruction_path_from_config(None, None).expect("the absence of home should be handled");
    let resolved = instruction_path
        .resolve(std::path::Path::new("/"))
        .expect("resolution should succeed");
    assert!(resolved.is_empty());
}

#[test]
fn a_configured_path_referencing_home_requires_a_home_directory_at_resolution() {
    let instruction_path = instruction_path_from_config(None, Some("$HOME/personal.md"))
        .expect("parsing should not require a home directory");
    let resolved = instruction_path.resolve(std::path::Path::new("/"));
    assert!(matches!(
        resolved,
        Err(crate::instruction_path::InstructionPathError::HomeDirectoryUnavailable)
    ));
}
