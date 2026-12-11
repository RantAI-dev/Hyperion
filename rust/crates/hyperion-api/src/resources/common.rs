//! Helpers shared by the resource modules: audit events, slugs, validation, and the config rule
//! that a target never stores a secret value.

use axum::http::HeaderMap;
use hyperion_db::repo::audit;
use hyperion_db::repo::orgs;
use serde::Deserialize;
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

    /// Orders the collected errors by field, so a handler that runs its checks in another order
    /// still answers with one stable list.
    pub fn sort_by_field(&mut self) {
        self.errors
            .sort_by(|left, right| left.field.cmp(&right.field));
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

/// A name is split into segments at camelCase, `_`, `-` and spaces, then lower-cased. Any one
/// segment, or any run of up to three adjacent segments joined, that equals one of these names is
/// a credential: `apiKeyValue` → `api`+`key`+`value` is `apikey`; `AuthorizationHeader` →
/// `authorization`+`header` starts with a word. `tokens` (plural), `tokenizer`, `input`, `budget`
/// and `max` are not here, so a target's usage mappings stay storable.
const CREDENTIAL_NAMES: [&str; 18] = [
    "token",
    "secret",
    "password",
    "passwd",
    "authorization",
    "bearer",
    "credential",
    "apikey",
    "accesstoken",
    "refreshtoken",
    "authtoken",
    "clientsecret",
    "secretkey",
    "privatekey",
    "accesskey",
    "accesskeyid",
    "apikeyid",
    "authtokenid",
];

/// Segments that turn a credential word into a quantity when they are all that follows it:
/// `tokenBudget` and `tokenCount` name a limit, `tokenValue` names the secret itself.
const MEASUREMENT_WORDS: [&str; 15] = [
    "budget", "limit", "count", "max", "min", "size", "cap", "quota", "price", "cost", "options",
    "input", "output", "window", "usage",
];

/// A key that is, or ends with, one of these names, with a `SCREAMING_SNAKE_CASE` value, is a
/// reference to a project secret rather than a value.
const REFERENCE_SUFFIXES: [&str; 3] = ["secret", "secretname", "env"];

/// A value starting with one of these is a credential whatever its key says.
const SECRET_PREFIXES: [&str; 5] = ["Bearer ", "sk-", "sk-ant-", "hyp_sk_", "AKIA"];

/// Rejects a target config that carries a secret value. The whole JSON is walked, including nested
/// objects, arrays and `headers`, so a credential cannot hide one level down.
///
/// # Errors
/// `400 invalid_request` with one entry per offending field path.
pub fn check_no_secrets(config: &Value) -> ApiResult<()> {
    let mut errors = Vec::new();
    scan_keys(config, "", &mut errors);
    scan_values(config, "", &mut errors);
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::fields(errors))
    }
}

/// The same scan at a caller-chosen pointer root, merged into a `Validation` so one response
/// names every bad field instead of stopping at the first scan's errors.
fn check_no_secrets_at(check: &mut Validation, field: &str, value: &Value) {
    let mut errors = Vec::new();
    scan_keys(value, field, &mut errors);
    scan_values(value, field, &mut errors);
    for error in errors {
        check.push(&error.field, &error.message);
    }
}

/// This is the choke point for every save of declarations that store assertions: case create
/// and patch, suite create and patch defaults, `PUT …/source`, import, trace-to-case, dataset
/// to-suite, and online evaluators. A new save path must call it or skip all of the rules below.
/// Every assertion list passes one server-side check: the shape rules the YAML parser runs
/// (threshold in `0.0..=1.0`, `timeoutMs` in 1000–30000, a non-empty `command` …), no `script`
/// scorers (they run only in `hyperion eval run`), `http` scorer URLs inside the egress rule,
/// and `http` scorer headers that name secrets by reference and nothing secret otherwise. Errors
/// point at the assertion: `{field}/<i>` for a script scorer, `{field}/<i>/url`,
/// `{field}/<i>/headers/…`, and `{field}/<i>/<shape field>` for a broken shape rule. Append
/// only: the caller still calls `finish` on its `check`.
pub fn check_assertions_for_server(
    check: &mut Validation,
    field: &str,
    assertions: &[hyperion_core::Assertion],
    allow_private: bool,
) {
    let policy = hyperion_providers::EgressPolicy {
        allow_private_networks: allow_private,
        ..hyperion_providers::EgressPolicy::default()
    };
    for (index, assertion) in assertions.iter().enumerate() {
        if let Some(threshold) = assertion.threshold
            && !(0.0..=1.0).contains(&threshold)
        {
            check.push(
                &format!("{field}/{index}/threshold"),
                "Use between 0 and 1.",
            );
        }
        if let Err((kind_field, message)) = assertion.validate_kind_shape() {
            check.push(&format!("{field}/{index}/{kind_field}"), message);
        }
        match &assertion.kind {
            hyperion_core::AssertionKind::Script { .. } => check.push(
                &format!("{field}/{index}"),
                "Script scorers run only in `hyperion eval run`.",
            ),
            hyperion_core::AssertionKind::Http { url, headers, .. } => {
                if policy.check_url(url).is_err() {
                    check.push(
                        &format!("{field}/{index}/url"),
                        "Use an http:// or https:// URL without private or cloud metadata addresses.",
                    );
                }
                let value = serde_json::json!({"headers": headers});
                check_no_secrets_at(check, &format!("{field}/{index}"), &value);
            }
            _ => {}
        }
    }
}

/// The case invariants of [`CaseSpec::field_errors`](hyperion_core::CaseSpec::field_errors),
/// pushed onto a validation next to the assertion checks. `field` is where the caller wants the
/// case named (e.g. `/spec`). Every path that saves a case — create, patch, `PUT …/source`,
/// import, trace-to-case, dataset to-suite — calls it with the suite's defaults, so a request
/// that does not name exactly one of `input`, `simulate` and `attack` or that pairs a
/// conversation metric with a single-turn case is a `400` before anything is stored.
pub fn check_case(
    check: &mut Validation,
    field: &str,
    spec: &hyperion_core::CaseSpec,
    defaults: &hyperion_core::SuiteDefaults,
) {
    for (error_field, message) in spec.field_errors(defaults, field) {
        check.push(&error_field, &message);
    }
}

/// Rejects conversation metrics where there is no conversation to read: trace-scoped online
/// evaluators and judge calibration items. Session-scoped evaluation is a separate slice.
pub fn check_single_turn_assertion(
    check: &mut Validation,
    field: &str,
    assertion: &hyperion_core::Assertion,
) {
    if assertion.kind.is_conversation() {
        check.push(
            field,
            "Conversation metrics need a multi-turn conversation.",
        );
    }
}

/// Every key that looks like a credential must be a secret reference.
fn scan_keys(value: &Value, pointer: &str, errors: &mut Vec<FieldError>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let field = format!("{pointer}/{key}");
                if is_credential_key(key)
                    && !is_secret_reference(key, child)
                    && !child.as_str().is_some_and(is_secret_template)
                {
                    push_once(errors, &field);
                }
                scan_keys(child, &field, errors);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                scan_keys(child, &format!("{pointer}/{index}"), errors);
            }
        }
        _ => {}
    }
}

/// Every string that begins like a credential is refused, whatever its key is called.
fn scan_values(value: &Value, pointer: &str, errors: &mut Vec<FieldError>) {
    match value {
        Value::String(text) => {
            if SECRET_PREFIXES
                .iter()
                .any(|prefix| text.starts_with(prefix))
                && !is_secret_template(text)
            {
                push_once(errors, if pointer.is_empty() { "/" } else { pointer });
            }
        }
        Value::Object(map) => {
            for (key, child) in map {
                scan_values(child, &format!("{pointer}/{key}"), errors);
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                scan_values(child, &format!("{pointer}/{index}"), errors);
            }
        }
        _ => {}
    }
}

fn push_once(errors: &mut Vec<FieldError>, field: &str) {
    if errors.iter().any(|error| error.field == field) {
        return;
    }
    errors.push(FieldError {
        field: field.to_owned(),
        code: "invalid_request",
        message: "Store a secret as a project secret and reference its name, or remove the value."
            .to_owned(),
    });
}

fn normalise(key: &str) -> String {
    key.to_ascii_lowercase()
        .chars()
        .filter(|character| *character != '_' && *character != '-')
        .collect()
}

/// A credential is a key whose name, read as segments, is or contains a credential name:
/// `apiToken`, `x-api-key`, `clientSecretValue`, `token_value`, `tokenForAgent` and
/// `AuthorizationHeader` all qualify. A name that merely mentions a count — `tokensInput`,
/// `maxTokens`, `tokenBudget`, `tokenizerOptions` — does not, so a target can map its usage.
fn is_credential_key(key: &str) -> bool {
    let segments = segments(key);
    for start in 0..segments.len() {
        let mut joined = String::new();
        for (offset, segment) in segments.iter().skip(start).take(3).enumerate() {
            joined.push_str(segment);
            if !CREDENTIAL_NAMES.contains(&joined.as_str()) {
                continue;
            }
            // `tokenBudget` is a quantity, `tokenValue` is the secret: only a following qualifier
            // that is purely a measurement word exempts the name.
            let followers = segments.get(start + offset + 1..).unwrap_or_default();
            let is_quantity = !followers.is_empty()
                && followers
                    .iter()
                    .all(|segment| MEASUREMENT_WORDS.contains(&segment.as_str()));
            if !is_quantity {
                return true;
            }
        }
    }
    // A run of capitals that never changes case, such as `APIKEY`, stays one segment and is caught
    // above; this also covers a name that is all one word after normalisation.
    CREDENTIAL_NAMES.contains(&normalise(key).as_str())
}

/// The lower-cased words of a key, split at camelCase, digits and any non-alphanumeric character.
fn segments(key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut previous_was_lower = false;
    for character in key.chars() {
        if character.is_ascii_alphanumeric() {
            if character.is_ascii_uppercase() && previous_was_lower && !current.is_empty() {
                out.push(current);
                current = String::new();
            }
            previous_was_lower = character.is_ascii_lowercase();
            current.push(character.to_ascii_lowercase());
        } else {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            previous_was_lower = false;
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// A reference is `…Secret`, `…SecretName` or `…Env` bound to `SCREAMING_SNAKE_CASE`.
fn is_secret_reference(key: &str, value: &Value) -> bool {
    let normalised = normalise(key);
    REFERENCE_SUFFIXES
        .iter()
        .any(|suffix| normalised.ends_with(suffix))
        && value.as_str().is_some_and(is_secret_name)
}

/// Auth scheme words that may precede a reference, as in `Bearer {{ secrets.AGENT_TOKEN }}`.
const SCHEMES: [&str; 4] = ["bearer", "basic", "token", "apikey"];

/// A value made only of `{{ secrets.NAME }}` references, optionally after one auth scheme word, is
/// how targets, the CLI and the web form name a secret; the server fills it in at call time.
fn is_secret_template(text: &str) -> bool {
    let mut rest = text.trim();
    if let Some((word, after)) = rest.split_once(' ')
        && SCHEMES.contains(&word.to_ascii_lowercase().as_str())
    {
        rest = after.trim_start();
    }
    let mut references = 0usize;
    while !rest.is_empty() {
        let Some(body) = rest.strip_prefix("{{") else {
            return false;
        };
        let Some((inner, after)) = body.split_once("}}") else {
            return false;
        };
        let Some(name) = inner.trim().strip_prefix("secrets.") else {
            return false;
        };
        if !is_secret_name(name) {
            return false;
        }
        references += 1;
        rest = after.trim_start();
    }
    references > 0
}

fn is_secret_name(value: &str) -> bool {
    let mut bytes = value.bytes();
    let first = bytes.next();
    first.is_some_and(|byte| byte.is_ascii_uppercase())
        && value.len() <= 64
        && bytes.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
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

/// The `Idempotency-Key` header, when it is one we accept.
///
/// # Errors
/// `400 invalid_request` when the header is present but not 1–200 safe ASCII characters.
pub fn idempotency_key(headers: &HeaderMap) -> ApiResult<Option<&str>> {
    let Some(value) = headers.get("idempotency-key") else {
        return Ok(None);
    };
    let text = value.to_str().map_err(|_| {
        AppError::field("Idempotency-Key", "Use 1 to 200 visible ASCII characters.")
    })?;
    let safe = (1..=200).contains(&text.len())
        && text.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':' | b'/')
        });
    if safe {
        Ok(Some(text))
    } else {
        Err(AppError::field(
            "Idempotency-Key",
            "Use 1 to 200 letters, digits, dots, dashes, underscores, colons or slashes.",
        ))
    }
}

/// Tells a missing field (`None`) from an explicit `null` (`Some(None)`) in a PATCH body: serde's
/// plain `Option<Option<T>>` collapses both to `None`, so the field could never be cleared.
pub fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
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
        assert!(check_no_secrets(&serde_json::json!({"apiKeySecret": "OPENAI_KEY"})).is_ok());
        // A template where a name is expected is a format problem for the target's own parser,
        // not a secret value, so this check lets it through.
        assert!(
            check_no_secrets(&serde_json::json!({"apiKeySecret": "{{ secrets.OPENAI_KEY }}"}))
                .is_ok()
        );
        assert!(check_no_secrets(&serde_json::json!({"apiKey": "plain-text-secret-123"})).is_err());
        assert!(check_no_secrets(&serde_json::json!({"auth": {"bearerToken": "abc"}})).is_err());
        assert!(
            check_no_secrets(&serde_json::json!({
                "headers": {"Authorization": "Bearer abc"}
            }))
            .is_err()
        );
        assert!(check_no_secrets(&serde_json::json!({"url": "sk-live-123"})).is_err());
    }

    #[test]
    fn a_mapping_key_that_mentions_a_count_is_not_a_credential() {
        // A key that names a usage count or a budget is a mapping, not a secret.
        for key in [
            "tokensInput",
            "tokensOutput",
            "inputTokens",
            "outputTokens",
            "prompt_tokens",
            "maxTokens",
            "tokenBudget",
            "tokenizerOptions",
        ] {
            let config = serde_json::json!({"response": {key: "/usage/prompt_tokens"}});
            assert!(check_no_secrets(&config).is_ok(), "{key} was refused");
        }
        assert!(
            check_no_secrets(&serde_json::json!({
                "response": {"text": "/output", "tokensInput": "/usage/prompt_tokens"}
            }))
            .is_ok()
        );

        // A key that is, or ends with, a credential word must still be a reference.
        for (key, value) in [
            ("apiToken", "sk-live-123"),
            ("accessToken", "abc"),
            ("apiKey", "plain-text"),
            ("x-api-key", "plain-text"),
            ("clientSecret", "plain-text"),
            ("secretKey", "hunter2"),
            ("accessKeyId", "abc123"),
            ("apiKeyValue", "plain-text"),
            ("clientSecretValue", "plain-text"),
            ("tokenValue", "abc"),
            ("token_value", "abc"),
            ("tokenForAgent", "abc"),
            ("AuthorizationHeader", "abc"),
            ("password", "hunter2"),
            ("bearerToken", "abc"),
            ("privateKey", "abc"),
            ("credential", "abc"),
        ] {
            let config = serde_json::json!({"headers": {key: value}});
            assert!(check_no_secrets(&config).is_err(), "{key} was accepted");
        }
        assert!(
            check_no_secrets(&serde_json::json!({"headers": {"Authorization": "Bearer abc"}}))
                .is_err()
        );
        // The same keys as references are fine.
        assert!(
            check_no_secrets(&serde_json::json!({
                "headers": {"Authorization": "Bearer {{ secrets.AGENT_TOKEN }}"}
            }))
            .is_ok()
        );
        assert!(
            check_no_secrets(&serde_json::json!({"apiToken": "{{ secrets.API_TOKEN }}"})).is_ok()
        );
    }

    #[test]
    fn a_secret_reference_template_is_accepted_where_a_credential_goes() {
        let ok = |config: serde_json::Value| check_no_secrets(&config).is_ok();
        assert!(ok(
            serde_json::json!({"apiKey": "{{ secrets.OPENAI_KEY }}"})
        ));
        assert!(ok(serde_json::json!({"apiKey": "{{secrets.OPENAI_KEY}}"})));
        assert!(ok(serde_json::json!({
            "headers": {"Authorization": "Bearer {{ secrets.AGENT_TOKEN }}"}
        })));
        assert!(ok(
            serde_json::json!({"auth": {"token": "Basic {{ secrets.A }} {{ secrets.B }}"}})
        ));
        // Anything beside the references is a value, not a reference.
        assert!(!ok(
            serde_json::json!({"apiKey": "sk-{{ secrets.OPENAI_KEY }}"})
        ));
        assert!(!ok(
            serde_json::json!({"apiKey": "{{ secrets.OPENAI_KEY }} extra"})
        ));
        assert!(!ok(serde_json::json!({"apiKey": "{{ input }}"})));
        assert!(!ok(serde_json::json!({"apiKey": "{{ secrets.lower }}"})));
        assert!(!ok(
            serde_json::json!({"headers": {"Authorization": "Bearer abc"}})
        ));
        assert!(!ok(serde_json::json!({"apiKey": "Bearer"})));
    }
}
