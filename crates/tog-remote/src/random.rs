use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

pub(crate) fn url_safe_token(byte_length: usize) -> String {
    let mut bytes = vec![0_u8; byte_length];
    getrandom::fill(&mut bytes).expect("the operating system should provide random bytes");
    URL_SAFE_NO_PAD.encode(bytes)
}
