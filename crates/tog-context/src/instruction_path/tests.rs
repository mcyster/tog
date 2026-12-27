use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{
    InstructionPath, InstructionPathEntry, InstructionPathError, InvalidInstructionPath, user_id_of,
};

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

fn unowned_user_id(home_directory: &Path) -> u32 {
    user_id_of(home_directory).expect("the home should be readable") ^ u32::MAX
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
        "$HOME/personal.md:@ancestors/AGENTS.md",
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
    write_file(&outermost.join("AGENTS.md"), "content");
    write_file(&middle.join("AGENTS.md"), "content");
    fs::create_dir_all(&working_directory).expect("the working directory should be creatable");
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
fn ancestors_stop_at_the_first_directory_not_owned_by_the_user() {
    let home_directory = unique_directory();
    let working_directory = home_directory.join("project");
    write_file(&working_directory.join("AGENTS.md"), "content");
    let instruction_path = InstructionPath {
        entries: vec![InstructionPathEntry::Ancestors {
            file_name: "AGENTS.md".to_owned(),
        }],
        owned_user_id: unowned_user_id(&home_directory),
    };
    let resolved = instruction_path
        .resolve(&working_directory)
        .expect("resolution should succeed");
    assert!(resolved.is_empty());
}

#[test]
fn an_existing_file_not_owned_by_the_user_is_an_error() {
    let home_directory = unique_directory();
    let owned_file = home_directory.join("owned.md");
    write_file(&owned_file, "content");
    let instruction_path = InstructionPath {
        entries: vec![InstructionPathEntry::Literal(owned_file.clone())],
        owned_user_id: unowned_user_id(&home_directory),
    };
    let resolved = instruction_path
        .resolve(&home_directory)
        .expect_err("an unowned file should fail");
    assert!(matches!(
        resolved,
        InstructionPathError::UnownedInstructionFile(path) if path == canonical(&owned_file)
    ));
}

#[test]
fn duplicates_are_removed_preserving_order() {
    let home_directory = unique_directory();
    let working_directory = home_directory.join("project");
    write_file(&working_directory.join("AGENTS.md"), "content");
    let instruction_path =
        InstructionPath::try_from_entries("AGENTS.md:@ancestors/AGENTS.md", Some(&home_directory))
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
fn entries_require_a_home_directory_unless_empty() {
    assert!(matches!(
        InstructionPath::try_from_entries("AGENTS.md", None),
        Err(InvalidInstructionPath::HomeDirectoryRequired)
    ));
    assert!(InstructionPath::try_from_entries("", None).is_ok());
}

#[test]
fn an_unreadable_home_directory_is_an_error() {
    let missing_home_directory = unique_directory().join("missing-home");
    assert!(matches!(
        InstructionPath::try_from_entries("AGENTS.md", Some(&missing_home_directory)),
        Err(InvalidInstructionPath::HomeDirectoryUnavailable(_))
    ));
}

#[test]
fn empty_token_entries_are_rejected() {
    let home_directory = unique_directory();
    assert!(matches!(
        InstructionPath::try_from_entries("one::two", Some(&home_directory)),
        Err(InvalidInstructionPath::EmptyEntry)
    ));
    assert!(matches!(
        InstructionPath::try_from_entries(":one", Some(&home_directory)),
        Err(InvalidInstructionPath::EmptyEntry)
    ));
    assert!(matches!(
        InstructionPath::try_from_entries("one:", Some(&home_directory)),
        Err(InvalidInstructionPath::EmptyEntry)
    ));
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
