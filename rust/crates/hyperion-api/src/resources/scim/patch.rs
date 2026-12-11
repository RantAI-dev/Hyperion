//! `PatchOp` request parsing and the path forms Okta and Entra use, including the
//! `members[value eq "…"]` member path.

use serde::Deserialize;
use serde_json::Value;

use super::error::{ScimError, ScimResult};
use super::filter;

#[derive(Debug, Deserialize)]
pub struct PatchRequest {
    #[serde(default, alias = "Operations", alias = "operations")]
    pub operations: Vec<PatchOperation>,
}

#[derive(Debug, Deserialize)]
pub struct PatchOperation {
    pub op: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub value: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchKind {
    Add,
    Replace,
    Remove,
}

impl PatchOperation {
    /// # Errors
    /// `400 invalidValue` for an operation name SCIM does not define.
    pub fn kind(&self) -> ScimResult<PatchKind> {
        match self.op.trim().to_ascii_lowercase().as_str() {
            "add" => Ok(PatchKind::Add),
            "replace" => Ok(PatchKind::Replace),
            "remove" => Ok(PatchKind::Remove),
            _ => Err(ScimError::invalid_value(
                "Use an operation of add, replace or remove.",
            )),
        }
    }
}

/// The path without a schema URN prefix, trimmed.
#[must_use]
pub fn normalize_path(path: &str) -> String {
    let path = path.trim();
    let path = if path.starts_with("urn:") {
        path.rsplit(':').next().unwrap_or(path)
    } else {
        path
    };
    path.trim().to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberPath {
    /// `members`: every member.
    All,
    /// `members[value eq "…"]`: one member, by the SCIM user id.
    One(String),
}

/// The member path, or `None` when `path` names another attribute.
///
/// # Errors
/// `400 invalidPath` when the path starts with `members` but is not one of the two forms.
pub fn member_path(path: &str) -> ScimResult<Option<MemberPath>> {
    let normalized = normalize_path(path);
    let is_members = normalized
        .get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("members"));
    if !is_members {
        return Ok(None);
    }
    let rest = normalized.get(7..).unwrap_or("").trim();
    if rest.is_empty() {
        return Ok(Some(MemberPath::All));
    }
    let Some(inner) = rest
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return Ok(None);
    };
    let (attribute, value) = filter::parse_eq(inner)
        .map_err(|_| ScimError::invalid_path("Use members[value eq \"<userId>\"]."))?;
    if attribute != "value" {
        return Err(ScimError::invalid_path(
            "A member path selects by the value attribute.",
        ));
    }
    Ok(Some(MemberPath::One(value)))
}

/// A SCIM boolean, including Entra's `"False"` and `"true"` string forms.
#[must_use]
pub fn bool_value(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::String(value) => match value.trim().to_ascii_lowercase().as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        Value::Number(value) => match value.as_i64() {
            Some(1) => Some(true),
            Some(0) => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// A string value, trimmed; `None` for any other JSON type.
#[must_use]
pub fn string_value(value: &Value) -> Option<String> {
    value.as_str().map(|value| value.trim().to_owned())
}

/// `Some(None)` for JSON null, `Some(Some(text))` for a string, `None` for another type.
#[must_use]
pub fn optional_string(value: &Value) -> Option<Option<String>> {
    match value {
        Value::Null => Some(None),
        Value::String(value) => Some(Some(value.trim().to_owned())),
        _ => None,
    }
}

/// The `value` attributes of a member list, in order.
///
/// # Errors
/// `400 invalidValue` when the value is not a member object, a list of them or a single id.
pub fn member_values(value: &Value) -> ScimResult<Vec<String>> {
    match value {
        Value::String(value) => Ok(vec![value.trim().to_owned()]),
        Value::Object(object) => {
            let member = object
                .get("value")
                .and_then(Value::as_str)
                .ok_or_else(|| ScimError::invalid_value("A member needs a value."))?;
            Ok(vec![member.trim().to_owned()])
        }
        Value::Array(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                let member = match item {
                    Value::String(value) => value.trim().to_owned(),
                    Value::Object(object) => object
                        .get("value")
                        .and_then(Value::as_str)
                        .ok_or_else(|| ScimError::invalid_value("A member needs a value."))?
                        .trim()
                        .to_owned(),
                    _ => {
                        return Err(ScimError::invalid_value(
                            "A member list contains a value that is not a member.",
                        ));
                    }
                };
                values.push(member);
            }
            Ok(values)
        }
        _ => Err(ScimError::invalid_value(
            "A member list is a list of member objects.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{MemberPath, bool_value, member_path};
    use serde_json::json;

    #[test]
    fn reads_the_patch_values_the_two_idps_send() {
        assert_eq!(bool_value(&json!("False")), Some(false));
        assert_eq!(bool_value(&json!(true)), Some(true));
        assert_eq!(
            member_path("members[value eq \"0190a5b0-0000-7000-8000-000000000001\"]").ok(),
            Some(Some(MemberPath::One(
                "0190a5b0-0000-7000-8000-000000000001".to_owned()
            )))
        );
        assert_eq!(member_path("members").ok(), Some(Some(MemberPath::All)));
        assert_eq!(member_path("displayName").ok(), Some(None));
    }
}
