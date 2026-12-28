use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::ownership::is_owned_by_current_user;
use super::{InstructionPath, InstructionPathError, InvalidInstructionPath};

static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

fn unique_directory() -> PathBuf {
    let sequence = NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!(
        "tog-instruction-path-{}-{sequence}",
        std::process::id()
    ));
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

fn joined_entries(entries: &[&str]) -> OsString {
    std::env::join_paths(entries).expect("the test entries should join")
}

fn not_owned_named(path: &Path, unowned_name: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == unowned_name)
}

#[test]
fn an_empty_instruction_path_resolves_to_nothing() {
    let working_directory = unique_directory();
    let instruction_path =
        InstructionPath::try_from_entries("", None).expect("an empty path should parse");
    let resolved = instruction_path
        .resolve(&working_directory)
        .expect("an empty path should resolve");
    assert!(resolved.is_empty());
}

#[test]
fn a_home_literal_resolves_to_the_file_in_the_home_directory() {
    let home_directory = unique_directory();
    let personal_instructions = home_directory.join("personal.md");
    write_file(&personal_instructions, "content");
    let instruction_path =
        InstructionPath::try_from_entries("$HOME/personal.md", Some(&home_directory))
            .expect("the entries should parse");
    let working_directory = unique_directory();
    let resolved = instruction_path
        .resolve(&working_directory)
        .expect("resolution should succeed");
    assert_eq!(resolved, vec![canonical(&personal_instructions)]);
}

#[test]
fn a_home_literal_without_a_home_directory_is_an_error() {
    let working_directory = unique_directory();
    let instruction_path = InstructionPath::try_from_entries("$HOME/personal.md", None)
        .expect("parsing should not require a home directory");
    let resolved = instruction_path.resolve(&working_directory);
    assert!(matches!(
        resolved,
        Err(InstructionPathError::HomeDirectoryUnavailable)
    ));
}

#[test]
fn a_relative_literal_resolves_against_the_working_directory() {
    let home_directory = unique_directory();
    let working_directory = home_directory.join("project");
    write_file(&working_directory.join("AGENTS.md"), "content");
    let instruction_path = InstructionPath::try_from_entries("AGENTS.md", Some(&home_directory))
        .expect("the entries should parse");
    let resolved = instruction_path
        .resolve(&working_directory)
        .expect("resolution should succeed");
    assert_eq!(
        resolved,
        vec![canonical(&working_directory.join("AGENTS.md"))]
    );
}

#[test]
fn missing_files_are_ignored() {
    let home_directory = unique_directory();
    let instruction_path = InstructionPath::try_from_entries(
        joined_entries(&["$HOME/personal.md", "@ancestors/AGENTS.md"]),
        Some(&home_directory),
    )
    .expect("the entries should parse");
    let working_directory = unique_directory();
    let resolved = instruction_path
        .resolve(&working_directory)
        .expect("resolution should succeed");
    assert!(resolved.is_empty());
}

#[test]
fn ancestors_expand_from_the_outermost_owned_directory_through_the_working_directory() {
    let home_directory = unique_directory();
    let outermost = home_directory.join("outermost");
    let middle = outermost.join("middle");
    let working_directory = middle.join("working");
    fs::create_dir_all(&working_directory).expect("the working directory should be creatable");
    write_file(&outermost.join("AGENTS.md"), "content");
    write_file(&middle.join("AGENTS.md"), "content");
    let instruction_path =
        InstructionPath::try_from_entries("@ancestors/AGENTS.md", Some(&home_directory))
            .expect("the entries should parse");
    let resolved = instruction_path
        .resolve(&working_directory)
        .expect("resolution should succeed");
    assert_eq!(
        resolved,
        vec![
            canonical(&outermost.join("AGENTS.md")),
            canonical(&middle.join("AGENTS.md")),
        ]
    );
}

#[test]
fn files_owned_by_the_current_user_are_owned() {
    let owned_file = unique_directory().join("owned.md");
    write_file(&owned_file, "content");
    let owned = is_owned_by_current_user(&owned_file).expect("ownership should be readable");
    assert!(owned);
}

#[test]
fn an_unowned_ancestor_terminates_ancestor_traversal_and_excludes_owned_directories_above() {
    let home_directory = unique_directory();
    let outermost = home_directory.join("outermost");
    let unowned = outermost.join("unowned");
    let working_directory = unowned.join("working");
    write_file(&outermost.join("AGENTS.md"), "content");
    write_file(&unowned.join("AGENTS.md"), "content");
    write_file(&working_directory.join("AGENTS.md"), "content");
    let instruction_path =
        InstructionPath::try_from_entries("@ancestors/AGENTS.md", Some(&home_directory))
            .expect("the entries should parse");
    let is_owned = |path: &Path| Ok(!not_owned_named(path, "unowned"));
    let resolved = instruction_path
        .resolve_with_ownership(&working_directory, &is_owned)
        .expect("resolution should succeed");
    let expected = working_directory.join("AGENTS.md");
    let expected = fs::canonicalize(&expected).expect("the file should canonicalize");
    assert_eq!(resolved, vec![expected]);
}

#[test]
fn an_unowned_instruction_file_is_ignored_while_owned_files_are_discovered() {
    let home_directory = unique_directory();
    let working_directory = home_directory.join("project");
    write_file(&working_directory.join("owned.md"), "content");
    write_file(&working_directory.join("unowned.md"), "content");
    let instruction_path = InstructionPath::try_from_entries(
        joined_entries(&["owned.md", "unowned.md"]),
        Some(&home_directory),
    )
    .expect("the entries should parse");
    let is_owned = |path: &Path| Ok(!not_owned_named(path, "unowned.md"));
    let resolved = instruction_path
        .resolve_with_ownership(&working_directory, &is_owned)
        .expect("resolution should succeed");
    let expected = working_directory.join("owned.md");
    let expected = fs::canonicalize(&expected).expect("the file should canonicalize");
    assert_eq!(resolved, vec![expected]);
}

#[test]
fn duplicates_are_removed_preserving_order() {
    let home_directory = unique_directory();
    let working_directory = home_directory.join("project");
    write_file(&working_directory.join("AGENTS.md"), "content");
    let instruction_path = InstructionPath::try_from_entries(
        joined_entries(&["AGENTS.md", "@ancestors/AGENTS.md"]),
        Some(&home_directory),
    )
    .expect("the entries should parse");
    let resolved = instruction_path
        .resolve(&working_directory)
        .expect("resolution should succeed");
    assert_eq!(
        resolved,
        vec![canonical(&working_directory.join("AGENTS.md"))]
    );
}

#[test]
fn a_missing_working_directory_is_an_error() {
    let home_directory = unique_directory();
    let missing_working_directory = home_directory.join("missing");
    let instruction_path = InstructionPath::try_from_entries("AGENTS.md", Some(&home_directory))
        .expect("the entries should parse");
    let resolved = instruction_path.resolve(&missing_working_directory);
    assert!(matches!(
        resolved,
        Err(InstructionPathError::WorkingDirectoryUnavailable(_))
    ));
}

#[test]
fn entries_parse_without_a_home_directory() {
    let instruction_path =
        InstructionPath::try_from_entries("AGENTS.md", None).expect("the entries should parse");
    let resolved = instruction_path
        .resolve(&unique_directory())
        .expect("resolution should succeed");
    assert!(resolved.is_empty());
}

#[test]
fn empty_token_entries_are_rejected() {
    let home_directory = unique_directory();
    for entries in [
        joined_entries(&["one", "", "two"]),
        joined_entries(&["", "one"]),
        joined_entries(&["one", ""]),
    ] {
        let result = InstructionPath::try_from_entries(&entries, Some(&home_directory));
        assert!(
            matches!(result, Err(InvalidInstructionPath::EmptyEntry)),
            "entries {entries:?} should be rejected"
        );
    }
}

#[test]
fn malformed_ancestor_and_unknown_directives_are_rejected() {
    let home_directory = unique_directory();
    assert!(matches!(
        InstructionPath::try_from_entries("@ancestors", Some(&home_directory)),
        Err(InvalidInstructionPath::AncestorFileNameMissing)
    ));
    assert!(matches!(
        InstructionPath::try_from_entries("@ancestors/", Some(&home_directory)),
        Err(InvalidInstructionPath::AncestorFileNameMissing)
    ));
    assert!(matches!(
        InstructionPath::try_from_entries("@other/AGENTS.md", Some(&home_directory)),
        Err(InvalidInstructionPath::UnknownDirective(_))
    ));
}

#[test]
fn loading_reads_discovered_files_in_resolution_order() {
    let directory = unique_directory();
    let first = directory.join("first.md");
    let second = directory.join("second.md");
    write_file(&first, "First instructions.");
    write_file(&second, "Second instructions.");
    let instruction_path =
        InstructionPath::try_from_entries(joined_entries(&["second.md", "first.md"]), None)
            .expect("the entries should parse");

    let loaded = instruction_path
        .load(&directory)
        .expect("the instruction files should load");

    let canonical_second = canonical(&second);
    let canonical_first = canonical(&first);
    assert_eq!(
        loaded
            .iter()
            .map(|file| (file.path(), file.content()))
            .collect::<Vec<_>>(),
        [
            (canonical_second.as_path(), "Second instructions."),
            (canonical_first.as_path(), "First instructions."),
        ]
    );
}

#[test]
fn a_loading_failure_returns_no_partial_collection() {
    let directory = unique_directory();
    write_file(&directory.join("valid.md"), "Valid instructions.");
    fs::write(directory.join("invalid.md"), [0xff])
        .expect("the invalid instruction file should be writable");
    let instruction_path =
        InstructionPath::try_from_entries(joined_entries(&["valid.md", "invalid.md"]), None)
            .expect("the entries should parse");

    let error = instruction_path
        .load(&directory)
        .expect_err("invalid UTF-8 should prevent loading the collection");

    assert!(matches!(
        error,
        InstructionPathError::InstructionFileLoad { path, .. }
            if path == canonical(&directory.join("invalid.md"))
    ));
}
