//! The one filter form Okta and Entra send: `<attribute> eq "<value>"`. Anything else is
//! `400 invalidFilter`, because the service provider advertises only `eq`.

use super::error::{ScimError, ScimResult};

/// Splits `userName eq "person@example.com"` into `("username", "person@example.com")`. The
/// attribute keeps its lower-case form and the value is unescaped.
pub fn parse_eq(raw: &str) -> ScimResult<(String, String)> {
    let raw = raw.trim();
    let name_end = raw.find(char::is_whitespace).ok_or_else(|| {
        ScimError::invalid_filter("Use a filter of the form attribute eq \"value\".")
    })?;
    let name = raw.get(..name_end).unwrap_or("").trim();
    if name.is_empty() {
        return Err(ScimError::invalid_filter(
            "The filter does not name an attribute.",
        ));
    }
    let rest = raw.get(name_end..).unwrap_or("").trim_start();
    let op_end = rest
        .find(char::is_whitespace)
        .ok_or_else(|| ScimError::invalid_filter("The filter has no operator."))?;
    let operator = rest.get(..op_end).unwrap_or("");
    if !operator.eq_ignore_ascii_case("eq") {
        return Err(ScimError::invalid_filter(
            "Only the eq operator is supported.",
        ));
    }
    let value_text = rest.get(op_end..).unwrap_or("").trim();
    let (value, used) = parse_value(value_text)?;
    let trailing = value_text.get(used..).unwrap_or("").trim();
    if !trailing.is_empty() {
        return Err(ScimError::invalid_filter(
            "Only one eq expression is supported.",
        ));
    }
    Ok((name.to_ascii_lowercase(), value))
}

/// A value is a quoted string with `\"` and `\\` escapes, or a bare word such as `true`.
fn parse_value(raw: &str) -> ScimResult<(String, usize)> {
    if let Some(rest) = raw.strip_prefix('"') {
        let mut out = String::new();
        let mut escaped = false;
        for (index, character) in rest.char_indices() {
            if escaped {
                out.push(character);
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                return Ok((out, 1 + index + character.len_utf8()));
            } else {
                out.push(character);
            }
        }
        return Err(ScimError::invalid_filter("The quoted value is not closed."));
    }
    let end = raw.find(char::is_whitespace).unwrap_or(raw.len());
    let value = raw.get(..end).unwrap_or("");
    if value.is_empty() {
        return Err(ScimError::invalid_filter("The filter has no value."));
    }
    Ok((value.to_owned(), end))
}

#[cfg(test)]
mod tests {
    use super::parse_eq;

    #[test]
    fn parses_the_filters_the_two_idps_send() {
        assert_eq!(
            parse_eq("userName eq \"Person@Example.com\"").ok(),
            Some(("username".to_owned(), "Person@Example.com".to_owned()))
        );
        assert_eq!(
            parse_eq("displayName eq \"Engineering\"").ok(),
            Some(("displayname".to_owned(), "Engineering".to_owned()))
        );
        assert_eq!(
            parse_eq("active eq false").ok(),
            Some(("active".to_owned(), "false".to_owned()))
        );
        assert!(parse_eq("userName co \"x\"").is_err());
        assert!(parse_eq("userName eq \"x\" and active eq true").is_err());
    }
}
