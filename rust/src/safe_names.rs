//! Port of `phase1_acquisition/safe_names.py`.

/// Default maximum length of a sanitized path segment, matching the Python default.
pub const DEFAULT_MAX_LEN: usize = 120;
/// Default placeholder for empty input, matching the Python default.
pub const DEFAULT_EMPTY: &str = "UNKNOWN";

/// Sanitize a user-supplied value into a single filesystem-safe path segment,
/// using the Python defaults (`max_len = 120`, `empty = "UNKNOWN"`).
pub fn sanitize_part_token(value: &str) -> String {
    sanitize_part_token_with(Some(value), DEFAULT_MAX_LEN, DEFAULT_EMPTY)
}

/// Sanitize a value into a single filesystem-safe path segment.
///
/// `None` and blank input return `empty`. Whitespace runs become `_`, path
/// separators and `..` are neutralised, any character outside `[A-Za-z0-9._-]`
/// collapses to a single `_`, leading and trailing `.`/`_` are stripped, and the
/// result is truncated to `max_len` characters (not bytes).
pub fn sanitize_part_token_with(value: Option<&str>, max_len: usize, empty: &str) -> String {
    let Some(value) = value else {
        return empty.to_string();
    };
    let text = value.trim();
    if text.is_empty() {
        return empty.to_string();
    }

    // Collapse whitespace runs to "_", then neutralise separators and traversal.
    let mut collapsed = String::with_capacity(text.len());
    let mut in_ws = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                collapsed.push('_');
            }
            in_ws = true;
        } else {
            in_ws = false;
            collapsed.push(ch);
        }
    }
    let collapsed = collapsed.replace(['/', '\\'], "_").replace("..", "_");

    // Replace each run of disallowed characters with a single "_".
    let mut safe = String::with_capacity(collapsed.len());
    let mut in_bad_run = false;
    for ch in collapsed.chars() {
        let allowed = ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-');
        if allowed {
            in_bad_run = false;
            safe.push(ch);
        } else if !in_bad_run {
            in_bad_run = true;
            safe.push('_');
        }
    }

    let stripped = safe.trim_matches(|c| c == '.' || c == '_');
    let stripped = if stripped.is_empty() { empty } else { stripped };
    stripped.chars().take(max_len).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_traversal_and_slashes() {
        assert!(!sanitize_part_token("../../tmp/x").contains(".."));
        assert!(!sanitize_part_token("P291/4053").contains('/'));
        assert!(!sanitize_part_token("a\n\nb").contains('\n'));
        assert_eq!(sanitize_part_token("   "), "UNKNOWN");
        assert_eq!(sanitize_part_token(""), "UNKNOWN");
    }

    #[test]
    fn none_and_blank_use_empty_placeholder() {
        assert_eq!(sanitize_part_token_with(None, 10, "NA"), "NA");
        assert_eq!(sanitize_part_token_with(Some("\t \n"), 10, "NA"), "NA");
    }

    #[test]
    fn collapses_whitespace_and_bad_character_runs() {
        assert_eq!(sanitize_part_token("A  B\tC"), "A_B_C");
        assert_eq!(sanitize_part_token("a@@#b"), "a_b");
        assert_eq!(sanitize_part_token("P291-4053RS"), "P291-4053RS");
    }

    #[test]
    fn strips_leading_and_trailing_dots_and_underscores() {
        assert_eq!(sanitize_part_token("..._abc_..."), "abc");
        assert_eq!(sanitize_part_token("..."), "UNKNOWN");
    }

    #[test]
    fn truncates_by_characters() {
        assert_eq!(sanitize_part_token_with(Some("abcdef"), 3, "X"), "abc");
        // Multi-byte characters are kept whole, not split mid-codepoint.
        assert_eq!(sanitize_part_token_with(Some("ab"), 1, "X"), "a");
    }

    #[test]
    fn traversal_only_input_is_placeholder() {
        assert_eq!(sanitize_part_token("../.."), "UNKNOWN");
        assert!(!sanitize_part_token("part_../../etc/passwd").contains(".."));
    }
}
