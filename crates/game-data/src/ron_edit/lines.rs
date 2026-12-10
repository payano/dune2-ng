//! Where lines start and end in a text, and how they are indented.

/// Where the line holding `at` starts.
pub(super) fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |n| n + 1)
}

/// Just past the end of the line holding `at` (after its newline, if any).
pub(super) fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |n| at + n + 1)
}

/// Whether only whitespace precedes `at` on its line.
pub(super) fn starts_line(text: &str, at: usize) -> bool {
    text[line_start(text, at)..at].trim().is_empty()
}

/// Whether only whitespace or a line comment follows `at` on its line.
pub(super) fn ends_line(text: &str, at: usize) -> bool {
    let rest = &text[at..line_end(text, at)];
    let rest = rest.trim();
    rest.is_empty() || rest.starts_with("//")
}

/// The indentation of the line holding `at`.
pub(super) fn indent_at(text: &str, at: usize) -> usize {
    let start = line_start(text, at);
    text[start..].len() - text[start..].trim_start_matches(' ').len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "a\n    b, // note\n  c";

    #[test]
    fn lines_are_found_around_an_offset() {
        let b = TEXT.find('b').unwrap();
        assert_eq!(line_start(TEXT, b), 2);
        assert_eq!(&TEXT[b..line_end(TEXT, b)], "b, // note\n");
        let c = TEXT.find('c').unwrap();
        assert_eq!(
            line_end(TEXT, c),
            TEXT.len(),
            "the last line has no newline"
        );
    }

    #[test]
    fn indentation_and_line_ends_are_read() {
        let b = TEXT.find('b').unwrap();
        assert_eq!(indent_at(TEXT, b), 4);
        assert!(starts_line(TEXT, b));
        assert!(!starts_line(TEXT, b + 1));
        assert!(ends_line(TEXT, b + 2), "only a comment follows");
        assert!(!ends_line(TEXT, b));
    }
}
