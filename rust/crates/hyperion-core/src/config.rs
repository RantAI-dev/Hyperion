//! Environment parsing shared by the server and the worker.
//!
//! Values come from an injected [`Lookup`], not from `std::env`, so this module does no I/O and a
//! test can supply its own environment without racing another test over the process environment.
//! Every variable is named where it is read, and [`ConfigError`] carries the name to the operator,
//! never the value.

use std::borrow::Cow;
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

/// Something the environment got wrong. The message names the variable, never its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub variable: &'static str,
    pub reason: Cow<'static, str>,
}

impl ConfigError {
    /// A fixed reason.
    #[must_use]
    pub const fn new(variable: &'static str, reason: &'static str) -> Self {
        Self {
            variable,
            reason: Cow::Borrowed(reason),
        }
    }

    /// A reason built at runtime, such as the path a key file was expected at.
    #[must_use]
    pub fn with(variable: &'static str, reason: impl Into<Cow<'static, str>>) -> Self {
        Self {
            variable,
            reason: reason.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.variable, self.reason)
    }
}

impl std::error::Error for ConfigError {}

/// Where one configuration value comes from. `Ok(None)` means unset; an `Err` is the source
/// holding bytes that are not UTF-8. Variables are string literals, so a name can be carried into
/// an error without copying it.
pub type Lookup<'a> = &'a dyn Fn(&'static str) -> Result<Option<String>, ConfigError>;

/// `HYPERION_DATA_DIR`'s default when nothing sets it.
pub const DEFAULT_DATA_DIR: &str = "./.hyperion";

/// `HYPERION_MAX_BODY_BYTES` is shared: the server's largest request body and the worker's largest
/// upstream response. One range, so `serve --with-worker` never accepts a value one half refuses;
/// the floor keeps an ordinary JSON error or health answer readable.
pub const MAX_BODY_BYTES_RANGE: (usize, usize) = (1_024, 1_073_741_824);
/// The default for `HYPERION_MAX_BODY_BYTES`: 10 MiB.
pub const DEFAULT_MAX_BODY_BYTES: usize = 10 * 1024 * 1024;

/// Reads `HYPERION_MAX_BODY_BYTES` for either process.
///
/// # Errors
/// [`ConfigError`] naming the variable when it is not a whole number inside the range.
pub fn max_body_bytes(lookup: Lookup<'_>) -> Result<usize, ConfigError> {
    let (min, max) = MAX_BODY_BYTES_RANGE;
    Ok(bounded(lookup, "HYPERION_MAX_BODY_BYTES", min, max)?.unwrap_or(DEFAULT_MAX_BODY_BYTES))
}

/// A variable that must be present.
///
/// # Errors
/// [`ConfigError`] naming `name` when it is unset or empty.
pub fn required(lookup: Lookup<'_>, name: &'static str) -> Result<String, ConfigError> {
    match lookup(name)? {
        Some(value) if !value.trim().is_empty() => Ok(value),
        Some(_) => Err(ConfigError::new(name, "must not be empty")),
        None => Err(ConfigError::new(name, "is required")),
    }
}

/// A variable that may be absent; an empty value counts as absent.
///
/// # Errors
/// [`ConfigError`] from the lookup when the source holds non-UTF-8 bytes.
pub fn optional(lookup: Lookup<'_>, name: &'static str) -> Result<Option<String>, ConfigError> {
    match lookup(name)? {
        Some(value) if value.trim().is_empty() => Ok(None),
        Some(value) => Ok(Some(value)),
        None => Ok(None),
    }
}

/// A variable that is exactly `true` or `false`, or absent.
///
/// # Errors
/// [`ConfigError`] naming `name` for any other value.
pub fn boolean(lookup: Lookup<'_>, name: &'static str) -> Result<Option<bool>, ConfigError> {
    match optional(lookup, name)?.as_deref() {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(_) => Err(ConfigError::new(name, "must be `true` or `false`")),
    }
}

/// A whole number inside `min..=max`, or absent.
///
/// # Errors
/// [`ConfigError`] naming `name` when the value is not a number or falls outside the range.
pub fn bounded<T>(
    lookup: Lookup<'_>,
    name: &'static str,
    min: T,
    max: T,
) -> Result<Option<T>, ConfigError>
where
    T: FromStr + PartialOrd + fmt::Display + Copy,
{
    let Some(value) = optional(lookup, name)? else {
        return Ok(None);
    };
    let parsed = value
        .parse::<T>()
        .map_err(|_| ConfigError::new(name, "is not a whole number"))?;
    if parsed < min || parsed > max {
        return Err(ConfigError::with(
            name,
            format!("must be between {min} and {max}"),
        ));
    }
    Ok(Some(parsed))
}

/// `HYPERION_DATA_DIR`, which may not exist yet: the server's key loader creates it when it writes
/// a key.
///
/// # Errors
/// [`ConfigError`] from the lookup when the source holds non-UTF-8 bytes.
pub fn data_directory(lookup: Lookup<'_>) -> Result<PathBuf, ConfigError> {
    Ok(match optional(lookup, "HYPERION_DATA_DIR")? {
        Some(value) => PathBuf::from(value),
        None => PathBuf::from(DEFAULT_DATA_DIR),
    })
}

/// `HYPERION_PUBLIC_URL`, the base of every absolute link Hyperion builds: the SSO callback, the
/// sign-in link and a Slack alert's button. Read by the server and the worker, so the rule and the
/// trailing-slash trim are one copy.
///
/// # Errors
/// [`ConfigError`] naming the variable when it is not an `http://` or `https://` URL.
pub fn public_url(lookup: Lookup<'_>) -> Result<Option<String>, ConfigError> {
    let Some(value) = optional(lookup, "HYPERION_PUBLIC_URL")? else {
        return Ok(None);
    };
    let value = value.trim().trim_end_matches('/');
    if value.starts_with("http://") || value.starts_with("https://") {
        Ok(Some(value.to_owned()))
    } else {
        Err(ConfigError::new(
            "HYPERION_PUBLIC_URL",
            "must be an http:// or https:// URL",
        ))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]
    use super::*;

    fn lookup(
        pairs: &[(&'static str, &'static str)],
    ) -> impl Fn(&'static str) -> Result<Option<String>, ConfigError> {
        move |name| {
            Ok(pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned()))
        }
    }

    #[test]
    fn a_public_url_is_trimmed_and_must_be_http_or_https() {
        let url = public_url(&lookup(&[(
            "HYPERION_PUBLIC_URL",
            "https://hyperion.example.com//",
        )]))
        .unwrap();
        assert_eq!(url.as_deref(), Some("https://hyperion.example.com"));
        assert_eq!(public_url(&lookup(&[])).unwrap(), None);
        let error =
            public_url(&lookup(&[("HYPERION_PUBLIC_URL", "hyperion.example.com")])).unwrap_err();
        assert_eq!(error.variable, "HYPERION_PUBLIC_URL");
    }
}
