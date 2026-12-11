//! Hashing and token helpers for the auth layer. The cipher itself lives in `hyperion_db::crypto`,
//! beside the repositories that store what it seals, because the worker decrypts the same columns.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use rand::distr::{Alphanumeric, SampleString};
use sha2::{Digest, Sha256};

/// SHA-256 of a value, as the 32 raw bytes PKCE and the cipher columns need.
#[must_use]
pub fn sha256(value: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(value);
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 32];
    bytes.copy_from_slice(&digest);
    bytes
}

/// SHA-256 as lower hex; what the database stores for session and API key secrets.
#[must_use]
pub fn sha256_hex(value: &[u8]) -> String {
    hex::encode(sha256(value))
}

/// `len` characters of `A-Z a-z 0-9`: API key bodies and embed secrets.
#[must_use]
pub fn random_base62(len: usize) -> String {
    Alphanumeric.sample_string(&mut rand::rng(), len)
}

/// Random bytes for a session token (32 of them).
#[must_use]
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0_u8; N];
    rand::rng().fill_bytes(&mut bytes);
    bytes
}

/// URL-safe base64 without padding: the cookie-safe form of an opaque token.
#[must_use]
pub fn encode_token(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Reverses [`encode_token`]. `None` when the text is not URL-safe base64.
#[must_use]
pub fn decode_token(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn tokens_are_url_safe_and_round_trip() {
        let token = encode_token(&random_bytes::<32>());
        assert!(!token.contains('/') && !token.contains('+') && !token.contains('='));
        assert_eq!(decode_token(&token).unwrap().len(), 32);
    }

    #[test]
    fn base62_tokens_have_the_requested_length() {
        let token = random_base62(32);
        assert_eq!(token.len(), 32);
        assert!(token.bytes().all(|b| b.is_ascii_alphanumeric()));
    }
}
