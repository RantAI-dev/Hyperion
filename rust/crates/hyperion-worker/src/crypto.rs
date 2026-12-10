//! AES-256-GCM for stored secrets, with the same `nonce || ciphertext` layout the server writes.
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};

/// Length of the nonce in front of every ciphertext.
pub const NONCE_LEN: usize = 12;
/// Length of the key.
pub const KEY_LEN: usize = 32;

/// A stored value that could not be decrypted. Never carries key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the stored value could not be decrypted")]
pub struct CipherError;

/// The project's encryption key, as the server configured it.
#[derive(Clone)]
pub struct Cipher {
    inner: Aes256Gcm,
}

impl std::fmt::Debug for Cipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cipher(<redacted>)")
    }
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

    /// Builds the cipher from the worker's optional key.
    ///
    /// # Errors
    /// [`CipherError`] when no key is configured or it has the wrong length.
    pub fn from_config(key: Option<&[u8]>) -> Result<Self, CipherError> {
        let key = key.ok_or(CipherError)?;
        Self::new(key)
    }

    /// Decrypts a `nonce || ciphertext` value.
    ///
    /// # Errors
    /// [`CipherError`] when the value is too short, was tampered with, or used another key.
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

    /// Encrypts a value with a fresh nonce. The worker only decrypts; tests use this to seed rows
    /// with the same layout the server writes.
    ///
    /// # Errors
    /// [`CipherError`] when the cipher refuses the input or no randomness is available.
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, CipherError> {
        // A v4 UUID is 122 random bits, enough for a nonce that must never repeat under one key.
        let uuid = uuid::Uuid::new_v4();
        let mut nonce_bytes = [0_u8; NONCE_LEN];
        if let Some(head) = uuid.as_bytes().get(..NONCE_LEN) {
            nonce_bytes.copy_from_slice(head);
        }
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
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn a_value_round_trips_and_another_key_fails() {
        let cipher = Cipher::new(&[7_u8; KEY_LEN]).unwrap();
        let sealed = cipher.encrypt(b"hyp_sk_test").unwrap();
        assert_eq!(cipher.decrypt(&sealed).unwrap(), b"hyp_sk_test");
        let other = Cipher::new(&[9_u8; KEY_LEN]).unwrap();
        assert!(other.decrypt(&sealed).is_err());
        assert!(cipher.decrypt(b"short").is_err());
    }

    #[test]
    fn a_missing_key_is_an_error_not_a_panic() {
        assert!(Cipher::from_config(None).is_err());
    }
}
