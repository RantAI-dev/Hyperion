//! A judge's settings: the JSON object the API stores, the worker reads and the SDK types.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One setting that does not fit a [`JudgeConfig`]. `key` is `None` when the whole config is not an
/// object, so the caller can point at `/config` rather than a key below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgeConfigError {
    pub key: Option<String>,
    pub message: &'static str,
}

/// The settings one judge carries. A config names a secret; it never carries the value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JudgeConfig {
    /// The endpoint to call instead of the provider's usual one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    /// The name of the project secret that holds the API key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_secret: Option<String>,
    /// The sampling temperature, 0 to 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
}

impl JudgeConfig {
    /// Parses a request body's config strictly: every key must be a known setting with its type.
    /// All offenders come back together, so one response can name every bad key.
    ///
    /// # Errors
    /// One entry per unknown key or value of the wrong type; the whole config when it is not an
    /// object.
    pub fn from_wire(value: &Value) -> Result<Self, Vec<JudgeConfigError>> {
        let Some(object) = value.as_object() else {
            return Err(vec![JudgeConfigError {
                key: None,
                message: "Config is a JSON object.",
            }]);
        };
        let mut config = Self::default();
        let mut errors = Vec::new();
        for (key, item) in object {
            match key.as_str() {
                "baseUrl" => match item.as_str() {
                    Some(text) => config.base_url = Some(text.to_owned()),
                    None => errors.push(JudgeConfigError {
                        key: Some(key.clone()),
                        message: "Use an http:// or https:// URL.",
                    }),
                },
                "apiKeySecret" => match item.as_str() {
                    Some(text) => config.api_key_secret = Some(text.to_owned()),
                    None => errors.push(JudgeConfigError {
                        key: Some(key.clone()),
                        message: "Use a project secret name.",
                    }),
                },
                "temperature" => match item.as_f64() {
                    Some(number) => config.temperature = Some(number),
                    None => errors.push(JudgeConfigError {
                        key: Some(key.clone()),
                        message: "Use a number.",
                    }),
                },
                _ => errors.push(JudgeConfigError {
                    key: Some(key.clone()),
                    message: "Unknown setting.",
                }),
            }
        }
        if errors.is_empty() {
            Ok(config)
        } else {
            Err(errors)
        }
    }

    /// Reads a stored row leniently: a known setting with the right shape is used, and an unknown
    /// or mistyped key is ignored. A row written before a setting was removed must still load.
    #[must_use]
    pub fn from_stored(value: &Value) -> Self {
        let Some(object) = value.as_object() else {
            return Self::default();
        };
        Self {
            base_url: object
                .get("baseUrl")
                .and_then(Value::as_str)
                .map(str::to_owned),
            api_key_secret: object
                .get("apiKeySecret")
                .and_then(Value::as_str)
                .map(str::to_owned),
            temperature: object.get("temperature").and_then(Value::as_f64),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;
    use serde_json::json;

    #[test]
    fn a_wire_config_reports_every_unknown_key() {
        let errors = JudgeConfig::from_wire(&json!({"temprature": 0.2, "nope": true})).unwrap_err();
        let keys: Vec<Option<&str>> = errors.iter().map(|error| error.key.as_deref()).collect();
        assert_eq!(keys, vec![Some("nope"), Some("temprature")]);
    }

    #[test]
    fn a_stored_config_ignores_an_unknown_key() {
        let config = JudgeConfig::from_stored(&json!({
            "baseUrl": "https://api.example.com/v1",
            "temperature": 0.2,
            "temprature": 0.9
        }));
        assert_eq!(
            config.base_url.as_deref(),
            Some("https://api.example.com/v1")
        );
        assert_eq!(config.temperature, Some(0.2));
    }
}
