use super::CapabilitySecret;

#[test]
fn generate_produces_a_url_safe_base64_encoding_of_256_bits() {
    let secret = CapabilitySecret::generate();
    assert_eq!(secret.as_str().len(), 43);
    assert!(
        secret
            .as_str()
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    );
}

#[test]
fn generate_produces_a_fresh_secret_each_time() {
    let first = CapabilitySecret::generate();
    let second = CapabilitySecret::generate();
    assert_ne!(first, second);
}
