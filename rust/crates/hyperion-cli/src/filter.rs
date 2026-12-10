//! Case-key globs for `hyperion eval run --filter`.

/// Matches `pattern` against a case key: `*` is any run of characters, `?` one character, and
/// every other character stands for itself.
#[must_use]
pub fn matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    // Where the last `*` was, and how much of `text` it has swallowed so far.
    let mut star: Option<usize> = None;
    let mut mark = 0usize;

    while ti < text.len() {
        let next = pattern.get(pi).copied();
        if next == Some('*') {
            star = Some(pi);
            pi += 1;
            mark = ti;
            continue;
        }
        if let (Some(pc), Some(tc)) = (next, text.get(ti).copied())
            && (pc == '?' || pc == tc)
        {
            pi += 1;
            ti += 1;
            continue;
        }
        match star {
            // Let the star swallow one more character and retry from just after it.
            Some(star_index) => {
                mark += 1;
                if mark > text.len() {
                    return false;
                }
                pi = star_index + 1;
                ti = mark;
            }
            None => return false,
        }
    }
    while pattern.get(pi) == Some(&'*') {
        pi += 1;
    }
    pi == pattern.len()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]
    use super::matches;

    #[test]
    fn star_and_question_mark() {
        assert!(matches("refund-*", "refund-policy"));
        assert!(matches("*-id", "greeting-id"));
        // `*` may match nothing, but the rest of the pattern must still match.
        assert!(matches("*-id", "-id"));
        assert!(!matches("*-id", "id"));
        assert!(matches("*", "anything"));
        assert!(matches("?", "a"));
        assert!(!matches("?", "ab"));
        assert!(matches("a?c", "abc"));
        assert!(!matches("a?c", "ac"));
    }

    #[test]
    fn literals_and_empty_patterns() {
        assert!(matches("refund-policy", "refund-policy"));
        assert!(!matches("refund-policy", "refund-policie"));
        assert!(matches("", ""));
        assert!(!matches("", "a"));
        assert!(!matches("a", ""));
        assert!(matches("**", ""));
        assert!(matches("*-*", "a-b-c"));
    }

    #[test]
    fn a_star_backtracks_over_several_candidates() {
        assert!(matches("a*b*c", "aXXbYYc"));
        assert!(!matches("a*b*c", "aXXbYY"));
        assert!(matches("*b*", "ab"));
        assert!(!matches("*b*", "ac"));
    }
}
