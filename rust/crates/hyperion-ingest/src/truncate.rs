//! Cutting text a producer sent too long, without splitting a character.

/// Appended to text that was cut, so a reader can tell the end is missing.
pub(crate) const TRUNCATION_MARKER: &str = "…[truncated]";

/// Cuts `text` to at most `max_bytes` bytes on a character boundary and ends it with
/// [`TRUNCATION_MARKER`] when anything was removed.
///
/// The marker counts towards the limit. A limit smaller than the marker itself cannot hold both,
/// so the result is the marker alone: a caller that allows zero bytes still learns that text was
/// dropped.
#[must_use]
pub(crate) fn truncate(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let budget = max_bytes.saturating_sub(TRUNCATION_MARKER.len());
    let mut end = budget.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + TRUNCATION_MARKER.len());
    out.push_str(text.get(..end).unwrap_or_default());
    out.push_str(TRUNCATION_MARKER);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_unchanged() {
        assert_eq!(truncate("hello", 5), "hello");
        assert_eq!(truncate("hello", 6), "hello");
    }

    #[test]
    fn long_text_keeps_the_limit_and_marks_the_cut() {
        let limit = TRUNCATION_MARKER.len() + 1;
        let cut = truncate(&"a".repeat(100), limit);
        assert_eq!(cut, "a…[truncated]");
        assert_eq!(cut.len(), limit);
    }

    #[test]
    fn a_multibyte_character_is_never_split() {
        // "é" is two bytes; a byte budget landing inside it must back off to the boundary.
        let cut = truncate(&"é".repeat(20), TRUNCATION_MARKER.len() + 3);
        assert_eq!(cut, "é…[truncated]");
        assert!(cut.starts_with('é'));
    }

    #[test]
    fn a_zero_limit_still_reports_the_cut() {
        assert_eq!(truncate("abc", 0), TRUNCATION_MARKER);
    }
}
