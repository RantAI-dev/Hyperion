//! The one encryption key and the one AES-256-GCM cipher. They sit beside the repositories
//! because they seal stored columns: the server encrypts a secret when it writes it, and the
//! worker decrypts the same value when it runs the job.
//!
//! A value is stored as `nonce(12) || ciphertext`. The key is 32 bytes from
//! `HYPERION_ENCRYPTION_KEY`, or from `<HYPERION_DATA_DIR>/encryption.key` when the variable is
//! unset. Only the server and `migrate` create a key file; a worker must read the server's.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use rand::RngCore;

/// Length of an AES-GCM nonce, stored in front of the ciphertext.
pub const NONCE_LEN: usize = 12;
/// Length of the encryption key.
pub const KEY_LEN: usize = 32;
/// Name of the key file inside `HYPERION_DATA_DIR`.
pub const KEY_FILE: &str = "encryption.key";

/// A value that could not be encrypted or decrypted. Never carries key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the value could not be encrypted or decrypted")]
pub struct CipherError;

/// AES-256-GCM with a random nonce per value, stored as `nonce || ciphertext`.
#[derive(Clone)]
pub struct Cipher {
    inner: Aes256Gcm,
}

// A debug print of the state must never show the key.
impl fmt::Debug for Cipher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Cipher(<redacted>)")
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

/// Why the key could not be loaded. The text completes the sentence after the variable's name and
/// never carries the value: an operator reads the message, a log keeps the key out of it.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("must be 64 hexadecimal characters or base64 of exactly 32 bytes")]
    Value,
    #[error("must be 64 hexadecimal characters or base64 of exactly 32 bytes in {}", path.display())]
    FileValue { path: PathBuf },
    #[error("is not set and {} does not exist", path.display())]
    Missing { path: PathBuf },
    #[error("is not set and {} is a symbolic link; use the key file itself", path.display())]
    Symlink { path: PathBuf },
    #[error("could not read {}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("could not create the key file {}: {source}", path.display())]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Loads the 32-byte key from `env_value` or `<data_dir>/encryption.key`.
///
/// `create` is for the server and `migrate`: with no key anywhere, they generate one, write it
/// base64 to the file with mode `0600`, and warn once. A worker passes `false`, because a key of
/// its own would decrypt nothing the server stored.
///
/// # Errors
/// [`KeyError`] when a value has the wrong format, or the file is missing, unreadable or cannot be
/// written. Nothing here ever echoes key material.
pub fn load_key(
    env_value: Option<&str>,
    data_dir: &Path,
    create: bool,
) -> Result<Vec<u8>, KeyError> {
    if let Some(value) = env_value.map(str::trim).filter(|value| !value.is_empty()) {
        return parse_key(value).ok_or(KeyError::Value);
    }
    let path = data_dir.join(KEY_FILE);
    // The file decrypts every stored secret, so it is only ever read where the operator put it:
    // a link could point anywhere, including at a file another user controls.
    if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(KeyError::Symlink { path });
    }
    tighten_mode(&path);
    match std::fs::read_to_string(&path) {
        Ok(text) => parse_key(text.trim()).ok_or(KeyError::FileValue { path }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && create => generate_key(&path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(KeyError::Missing { path })
        }
        Err(source) => Err(KeyError::Read { path, source }),
    }
}

/// Writes a fresh key to `path` without replacing one another process wrote at the same moment.
fn generate_key(path: &Path) -> Result<Vec<u8>, KeyError> {
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(directory).map_err(|source| KeyError::Write {
        path: path.to_path_buf(),
        source,
    })?;

    let mut key = [0_u8; KEY_LEN];
    rand::rng().fill_bytes(&mut key);
    let temp = directory.join(format!(".{KEY_FILE}.{}", uuid::Uuid::now_v7().simple()));
    write_private(&temp, &STANDARD.encode(key))?;

    // A plain `rename` replaces the destination, so two processes starting together would each
    // believe they own the key and only one of them would still read what it wrote. `hard_link` is
    // the same-directory publish without the replace (`renameat2(RENAME_NOREPLACE)` has no `std`
    // wrapper); the loser reads the winner's key, so both processes agree.
    match std::fs::hard_link(&temp, path) {
        Ok(()) => {
            remove_temp(&temp);
            sync_directory(directory);
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            remove_temp(&temp);
            let text = std::fs::read_to_string(path).map_err(|source| KeyError::Read {
                path: path.to_path_buf(),
                source,
            })?;
            return parse_key(text.trim()).ok_or(KeyError::FileValue {
                path: path.to_path_buf(),
            });
        }
        Err(source) => {
            remove_temp(&temp);
            return Err(KeyError::Write {
                path: path.to_path_buf(),
                source,
            });
        }
    }

    tracing::warn!(
        path = %path.display(),
        "generated an encryption key; keep this file, losing it makes stored secrets unreadable"
    );
    Ok(key.to_vec())
}

/// Narrows an existing key file to `0600`, warning once, so a file restored with loose permissions
/// does not stay readable by every user on the host.
fn tighten_mode(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        if meta.permissions().mode() & 0o077 == 0 {
            return;
        }
        match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
            Ok(()) => tracing::warn!(
                path = %path.display(),
                "the encryption key file was readable by other users; narrowed it to 0600"
            ),
            Err(error) => tracing::warn!(
                path = %path.display(),
                error = %error,
                "the encryption key file is readable by other users and could not be narrowed"
            ),
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Makes the new directory entry durable: without it a crash right after publishing could lose the
/// link, and the next start would mint a different key than the one already used to seal secrets.
fn sync_directory(directory: &Path) {
    #[cfg(unix)]
    if let Err(error) = std::fs::File::open(directory).and_then(|dir| dir.sync_all()) {
        tracing::warn!(path = %directory.display(), error = %error, "could not sync the key directory");
    }
    #[cfg(not(unix))]
    let _ = directory;
}

fn remove_temp(path: &Path) {
    if let Err(error) = std::fs::remove_file(path) {
        tracing::warn!(path = %path.display(), error = %error, "could not remove a temporary key file");
    }
}

fn write_private(path: &Path, text: &str) -> Result<(), KeyError> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|source| KeyError::Write {
        path: path.to_path_buf(),
        source,
    })?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|source| KeyError::Write {
            path: path.to_path_buf(),
            source,
        })
}

/// 64 hex characters, or base64 of exactly 32 bytes in either alphabet, padded or not.
fn parse_key(value: &str) -> Option<Vec<u8>> {
    if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return hex::decode(value)
            .ok()
            .filter(|bytes| bytes.len() == KEY_LEN);
    }
    for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
        if let Ok(bytes) = engine.decode(value)
            && bytes.len() == KEY_LEN
        {
            return Some(bytes);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn a_value_round_trips_and_another_key_fails() {
        let cipher = Cipher::new(&[7_u8; KEY_LEN]).unwrap();
        let sealed = cipher.encrypt(b"hyp_sk_secret").unwrap();
        assert_eq!(cipher.decrypt(&sealed).unwrap(), b"hyp_sk_secret");

        let other = Cipher::new(&[9_u8; KEY_LEN]).unwrap();
        assert!(other.decrypt(&sealed).is_err());
        assert!(cipher.decrypt(b"short").is_err());
        assert_eq!(format!("{cipher:?}"), "Cipher(<redacted>)");
    }

    #[test]
    fn a_key_is_hex_or_base64_of_thirty_two_bytes() {
        let key = [3_u8; KEY_LEN];
        assert_eq!(parse_key(&hex::encode(key)).unwrap(), key);
        for engine in [&STANDARD, &STANDARD_NO_PAD, &URL_SAFE, &URL_SAFE_NO_PAD] {
            assert_eq!(parse_key(&engine.encode(key)).unwrap(), key);
        }
        assert!(parse_key("short").is_none());
        assert!(parse_key(&"ab".repeat(31)).is_none(), "62 characters");
    }

    #[test]
    fn an_env_key_wins_and_a_bad_one_is_never_echoed() {
        let directory = tempfile::tempdir().unwrap();
        let key = [5_u8; KEY_LEN];
        assert_eq!(
            load_key(Some(&STANDARD.encode(key)), directory.path(), false).unwrap(),
            key
        );
        // Compose sets an empty value to mean "use the file"; it is not a malformed key.
        assert!(matches!(
            load_key(Some(""), directory.path(), false).unwrap_err(),
            KeyError::Missing { .. }
        ));

        let error = load_key(Some("hyp_sk_not_a_key"), directory.path(), false).unwrap_err();
        let text = error.to_string();
        assert!(
            !text.contains("hyp_sk_not_a_key"),
            "the value is not echoed"
        );
        assert!(text.contains("64 hexadecimal characters"));
        assert!(
            !directory.path().join(KEY_FILE).exists(),
            "a bad value creates nothing"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_linked_key_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = dir.path().join("elsewhere.key");
        std::fs::write(&elsewhere, STANDARD.encode([7_u8; KEY_LEN])).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.path().join(KEY_FILE)).unwrap();
        assert!(matches!(
            load_key(None, dir.path(), true),
            Err(KeyError::Symlink { .. })
        ));
    }

    #[test]
    #[cfg(unix)]
    fn a_loose_key_file_is_narrowed_to_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KEY_FILE);
        std::fs::write(&path, STANDARD.encode([9_u8; KEY_LEN])).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            load_key(None, dir.path(), false).unwrap(),
            vec![9_u8; KEY_LEN]
        );
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn a_generated_key_is_private_and_reused() {
        let directory = tempfile::tempdir().unwrap();
        let first = load_key(None, directory.path(), true).unwrap();
        let path = directory.path().join(KEY_FILE);
        assert_eq!(first.len(), KEY_LEN);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(load_key(None, directory.path(), false).unwrap(), first);
        assert_eq!(load_key(None, directory.path(), true).unwrap(), first);
    }

    #[test]
    fn a_worker_never_invents_a_key() {
        let directory = tempfile::tempdir().unwrap();
        let error = load_key(None, directory.path(), false).unwrap_err();
        assert!(matches!(error, KeyError::Missing { .. }));
        assert!(!directory.path().join(KEY_FILE).exists());
    }

    #[test]
    fn a_bad_key_file_names_its_path_and_not_its_text() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join(KEY_FILE), "not-a-key").unwrap();
        let error = load_key(None, directory.path(), true).unwrap_err();
        let text = error.to_string();
        assert!(text.contains(KEY_FILE));
        assert!(!text.contains("not-a-key"));
    }
}
