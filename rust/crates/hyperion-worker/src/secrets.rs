//! Project secrets, decrypted in memory for one handler call. Values never leave this map.
use std::collections::BTreeMap;

use hyperion_db::repo::secrets;
use hyperion_providers::SecretResolver;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::JobError;
use hyperion_db::crypto::Cipher;

/// Project secrets first, then the process environment, which keeps a local deployment working
/// without storing its provider key twice.
#[derive(Clone, Default)]
pub struct Resolver {
    values: BTreeMap<String, String>,
}

// Never print values: a Debug leak would land in a log line.
impl std::fmt::Debug for Resolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolver")
            .field("names", &self.values.keys().collect::<Vec<_>>())
            .field("values", &"<redacted>")
            .finish()
    }
}

impl SecretResolver for Resolver {
    fn get(&self, name: &str) -> Option<String> {
        self.values
            .get(name)
            .cloned()
            .or_else(|| std::env::var(name).ok())
    }
}

/// Decrypts every secret of the project.
///
/// # Errors
/// `JobError::broken` when a stored value cannot be decrypted, for example because the worker has
/// a different encryption key than the server.
pub async fn load(
    conn: &mut PgConnection,
    cipher: Option<&Cipher>,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Resolver, JobError> {
    let names = secrets::list(&mut *conn, org_id, project_id)
        .await
        .map_err(JobError::from)?;
    let mut values = BTreeMap::new();
    for secret in names {
        let Some(cipher) = cipher else {
            return Err(JobError::broken(
                "the project stores secrets but the worker has no encryption key",
            ));
        };
        let ciphertext = secrets::get_ciphertext(&mut *conn, org_id, project_id, &secret.name)
            .await
            .map_err(JobError::from)?;
        let Some(ciphertext) = ciphertext else {
            continue;
        };
        let plaintext = cipher
            .decrypt(&ciphertext)
            .map_err(|_| JobError::broken("a project secret could not be decrypted"))?;
        let value = String::from_utf8(plaintext)
            .map_err(|_| JobError::broken("a project secret is not UTF-8"))?;
        values.insert(secret.name, value);
    }
    Ok(Resolver { values })
}
