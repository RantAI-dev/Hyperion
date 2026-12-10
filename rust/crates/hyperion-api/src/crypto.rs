//! AES-256-GCM for secrets and embed key secrets, plus the small hashing and token helpers the
//! auth layer needs. The key comes from `HYPERION_ENCRYPTION_KEY`.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use rand::distr::{Alphanumeric, SampleString};
use sha2::{Digest, Sha256};

/// Length of an AES-GCM nonce, stored in front of the ciphertext.
pub const NONCE_LEN: usize = 12;
/// Length of the encryption key.
pub const KEY_LEN: usize = 32;

/// A value that could not be encrypted or decrypted. Never carries key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the value could not be encrypted or decrypted")]
pub struct CipherError;

/// AES-256-GCM with a random nonce per value, stored as `nonce || ciphertext`.
#[derive(Clone)]
pub struct Cipher {
    inner: Aes256Gcm,
}

impl Cipher {
    /// Builds the cipher from 32 raw bytes.
    ///
    /// # Errors
    /// [`CipherError`] when the key is not 32 bytes.
    pub fn new(key: &[u8]) -> Result<Self, CipherError> {
        let inner = Aes256Gcm::new_from_slice(key).map_err(|_| CipherError)?;
        Ok(Self { inner })
    }

    /// Encrypts a value.
    ///
    /// # Errors
    /// [`CipherError`] when the cipher refuses the input.
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, CipherError> {
        let mut nonce_bytes = [0_u8; NONCE_LEN];
        rand::rng().fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::try_from(nonce_bytes.as_slice()).map_err(|_| CipherError)?;
        let ciphertext = self
            .inner
            .encrypt(&nonce, plaintext)
            .map_err(|_| CipherError)?;
        let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Decrypts a `nonce || ciphertext` value.
    ///
    /// # Errors
    /// [`CipherError`] when the value is too short, was tampered with, or was encrypted with
    /// another key.
    pub fn decrypt(&self, stored: &[u8]) -> Result<Vec<u8>, CipherError> {
        if stored.len() <= NONCE_LEN {
            return Err(CipherError);
        }
        let (nonce_bytes, ciphertext) = stored.split_at(NONCE_LEN);
        let nonce = Nonce::try_from(nonce_bytes).map_err(|_| CipherError)?;
        self.inner
            .decrypt(&nonce, ciphertext)
            .map_err(|_| CipherError)
    }
}

/// SHA-256 as lower hex; what the database stores for session and API key secrets.
#[must_use]
pub fn sha256_hex(value: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value);
    hex::encode(hasher.finalize())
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
    fn a_value_round_trips_and_a_wrong_key_fails() {
        let cipher = Cipher::new(&[7_u8; KEY_LEN]).unwrap();
        let sealed = cipher.encrypt(b"hyp_sk_secret").unwrap();
        assert_eq!(cipher.decrypt(&sealed).unwrap(), b"hyp_sk_secret");

        let other = Cipher::new(&[9_u8; KEY_LEN]).unwrap();
        assert!(other.decrypt(&sealed).is_err());
    }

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
