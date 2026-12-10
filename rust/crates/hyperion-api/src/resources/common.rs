//! Helpers shared by the resource modules: audit events, slugs, validation, and the config rule
//! that a target never stores a secret value.

use hyperion_db::repo::audit;
use hyperion_db::repo::orgs;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::api_error::FieldError;
use crate::auth::Caller;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;

/// Appends one audit event, in the tenant transaction the table's policy needs.
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per column of the audit event"
)]
pub async fn audit(
    state: &AppState,
    org_id: Uuid,
    project_id: Option<Uuid>,
    caller: &Caller,
    action: &str,
    resource_type: &str,
    resource_id: Option<&str>,
    data: &Value,
) -> ApiResult<()> {
    audit_as(
        state,
        org_id,
        project_id,
        caller.actor_type(),
        caller.actor_id().as_deref(),
        action,
        resource_type,
        resource_id,
        data,
    )
    .await
}

/// An audit event with an explicit actor, for a failure that has no authenticated caller.
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per column of the audit event"
)]
pub async fn audit_as(
    state: &AppState,
    org_id: Uuid,
    project_id: Option<Uuid>,
    actor_type: &str,
    actor_id: Option<&str>,
    action: &str,
    resource_type: &str,
    resource_id: Option<&str>,
    data: &Value,
) -> ApiResult<()> {
    let mut tx = state.db().tenant(org_id).await?;
    audit::record(
        &mut tx,
        &audit::NewAuditEvent {
            org_id,
            project_id,
            actor_type,
            actor_id,
            action,
            resource_type,
            resource_id,
            data,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Collects field errors so one response names every bad field.
#[derive(Debug, Default)]
pub struct Validation {
    errors: Vec<FieldError>,
}

impl Validation {
    pub fn new() -> Self {
        Self::default()
    }

    /// A name-like field: not empty, at most `max` characters.
    pub fn name(&mut self, field: &str, value: &str, max: usize) {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            self.push(field, "This field is required.");
        } else if trimmed.chars().count() > max {
            self.push(field, &format!("Use at most {max} characters."));
        }
    }

    /// A value that must be one of `allowed`.
    pub fn one_of(&mut self, field: &str, value: &str, allowed: &[&str]) {
        if !allowed.contains(&value) {
            self.push(field, &format!("Use one of: {}.", allowed.join(", ")));
        }
    }

    pub fn push(&mut self, field: &str, message: &str) {
        self.errors.push(FieldError {
            field: field.to_owned(),
            code: "invalid_request",
            message: message.to_owned(),
        });
    }

    /// True when no field failed.
    pub fn is_clear(&self) -> bool {
        self.errors.is_empty()
    }

    /// `Ok(())` when clear, otherwise one `400 invalid_request` naming every field.
    ///
    /// # Errors
    /// `400 invalid_request`.
    pub fn finish(self) -> ApiResult<()> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(AppError::fields(self.errors))
        }
    }
}

/// A lower-kebab slug for a name, never empty.
pub fn slugify(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut last_dash = true;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "org" } else { slug };
    slug.chars().take(60).collect()
}

/// A slug no other org uses, adding `-2`, `-3` … when needed.
///
/// # Errors
/// A database failure.
pub async fn unique_org_slug(conn: &mut PgConnection, base: &str) -> ApiResult<String> {
    for attempt in 0..50_u32 {
        let candidate = if attempt == 0 {
            base.to_owned()
        } else {
            format!("{base}-{}", attempt + 1)
        };
        if orgs::by_slug(&mut *conn, &candidate).await?.is_none() {
            return Ok(candidate);
        }
    }
    Ok(format!("{base}-{}", Uuid::now_v7().simple()))
}

/// Field names whose string value must be a `{{ secrets.NAME }}` reference, never a value.
const SECRET_FIELDS: [&str; 6] = [
    "apikey",
    "api_key",
    "authorization",
    "token",
    "password",
    "secret",
];

/// Rejects a target config that appears to carry a secret value.
///
/// # Errors
/// `400 invalid_request` naming the field.
pub fn check_no_secrets(config: &Value) -> ApiResult<()> {
    let mut errors = Vec::new();
    scan_secrets(config, "", &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::fields(errors))
    }
}

fn scan_secrets(value: &Value, pointer: &str, errors: &mut Vec<FieldError>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let field = format!("{pointer}/{key}");
                let normalised = key.to_ascii_lowercase().replace(['-', ' '], "_");
                if SECRET_FIELDS.contains(&normalised.as_str())
                    && let Some(text) = child.as_str()
                    && !text.is_empty()
                    && !text.contains("{{")
                {
                    errors.push(FieldError {
                        field: field.clone(),
                        code: "invalid_request",
                        message:
                            "A secret is stored as a secret and referenced as {{ secrets.NAME }}."
                                .to_owned(),
                    });
                }
                scan_secrets(child, &field, errors);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                scan_secrets(child, &format!("{pointer}/{index}"), errors);
            }
        }
        _ => {}
    }
}

/// `scheme://host[:port]`, no path: the only form an embed key's origins may take.
pub fn is_origin(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once("://") else {
        return false;
    };
    if scheme != "http" && scheme != "https" {
        return false;
    }
    if rest.is_empty()
        || rest.contains(['/', '?', '#', '@', ' ', '\t'])
        || rest.starts_with(':')
        || rest.ends_with(':')
    {
        return false;
    }
    match rest.rsplit_once(':') {
        Some((host, port)) => {
            !host.is_empty()
                && !host.contains(':')
                && !port.is_empty()
                && port.bytes().all(|byte| byte.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|port| port > 0)
        }
        None => true,
    }
}

/// `2` for 200, 201 for a create that made something, 200 for an idempotent update.
pub const fn created_status(created: bool) -> axum::http::StatusCode {
    if created {
        axum::http::StatusCode::CREATED
    } else {
        axum::http::StatusCode::OK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_lower_kebab() {
        assert_eq!(slugify("Acme, Inc."), "acme-inc");
        assert_eq!(slugify("  --  "), "org");
        assert_eq!(slugify("A"), "a");
    }

    #[test]
    fn origins_need_a_scheme_host_and_optional_port() {
        assert!(is_origin("https://app.example.com"));
        assert!(is_origin("http://localhost:8080"));
        assert!(!is_origin("https://app.example.com/"));
        assert!(!is_origin("ftp://app.example.com"));
        assert!(!is_origin("app.example.com"));
        assert!(!is_origin("https://app.example.com:0"));
    }

    #[test]
    fn a_secret_value_in_config_is_rejected() {
        assert!(check_no_secrets(&serde_json::json!({"url": "https://example.com"})).is_ok());
        assert!(
            check_no_secrets(&serde_json::json!({"apiKey": "{{ secrets.OPENAI_KEY }}"})).is_ok()
        );
        assert!(check_no_secrets(&serde_json::json!({"apiKey": "plain-text-secret-123"})).is_err());
    }
}
