use std::str::FromStr;

use super::{InvalidUserPrompt, UserPrompt};

#[test]
fn user_prompt_rejects_empty_text() {
    let parsing_result = UserPrompt::from_str("   ");

    assert_eq!(parsing_result, Err(InvalidUserPrompt));
}

#[test]
fn user_prompt_normalizes_surrounding_whitespace() {
    let user_prompt = UserPrompt::from_str("  explain Rust ownership  ")
        .expect("the user prompt should be valid");

    assert_eq!(user_prompt.text(), "explain Rust ownership");
}
