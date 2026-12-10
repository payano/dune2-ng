//! The text edits that remove an entry of a group ([`removal`]) or insert new ones
//! ([`insertion`]), in the style of the entries around them.

use super::lines::{ends_line, indent_at, line_end, line_start, starts_line};
use super::merge::Edit;
use super::render::INDENT;
use super::tree::{Item, Node};

/// The indentation of entries in `old`'s group: that of the entry `near` (or the first).
pub(super) fn item_indent(ot: &str, old: &Node, oi: &[Item], near: Option<usize>) -> usize {
    let item = &oi[near.unwrap_or(0)];
    if starts_line(ot, item.start) {
        indent_at(ot, item.start)
    } else {
        indent_at(ot, old.start) + INDENT
    }
}

/// Where an entry ends: after its comma, or its value.
fn item_end(item: &Item) -> usize {
    item.comma_end.unwrap_or(item.value.end)
}

/// Whether entry `i` stands on lines of its own: it starts a line and its comma ends one.
fn own_lines(ot: &str, oi: &[Item], i: usize) -> bool {
    let item = &oi[i];
    starts_line(ot, item.start) && item.comma_end.is_some_and(|e| ends_line(ot, e))
}

/// Where the line holding `at` starts, or the comment lines right above it.
fn noted_start(ot: &str, at: usize) -> usize {
    let mut start = line_start(ot, at);
    while start > 0 {
        let above = line_start(ot, start - 1);
        if ot[above..start].trim_start().starts_with("//") {
            start = above;
        } else {
            break;
        }
    }
    start
}

/// The edit removing entry `i`: its lines and the comment lines right above, or inline its
/// text and one comma.
pub(super) fn removal(ot: &str, oi: &[Item], i: usize) -> Edit {
    if own_lines(ot, oi, i) {
        let start = noted_start(ot, oi[i].start);
        let end = line_end(ot, item_end(&oi[i]));
        return Edit {
            start,
            end,
            text: String::new(),
        };
    }
    match oi.get(i + 1) {
        Some(next) => Edit {
            start: oi[i].start,
            end: next.start,
            text: String::new(),
        },
        // The last entry inline: from the end of the one before (dropping its comma).
        None if i > 0 => Edit {
            start: oi[i - 1].value.end,
            end: item_end(&oi[i]),
            text: String::new(),
        },
        None => Edit {
            start: oi[i].start,
            end: item_end(&oi[i]),
            text: String::new(),
        },
    }
}

/// The edit inserting `texts` (whole entries, no commas) after entry `anchor` (or before the
/// first entry), in the style of that entry.
pub(super) fn insertion(ot: &str, oi: &[Item], anchor: Option<usize>, texts: &[String]) -> Edit {
    match anchor {
        Some(a) => {
            let item = &oi[a];
            if starts_line(ot, item.start) && item.comma_end.is_none_or(|e| ends_line(ot, e)) {
                let indent = " ".repeat(indent_at(ot, item.start));
                let lines: String = texts.iter().map(|t| format!("\n{indent}{t},")).collect();
                match item.comma_end {
                    Some(end) => {
                        // After the comma's line, before its newline (keep a trailing comment).
                        let eol = line_end(ot, end);
                        let at = if ot[..eol].ends_with('\n') {
                            eol - 1
                        } else {
                            eol
                        };
                        Edit {
                            start: at,
                            end: at,
                            text: lines,
                        }
                    }
                    None => Edit {
                        start: item.value.end,
                        end: item.value.end,
                        text: format!(",{lines}"),
                    },
                }
            } else {
                let joined: String = texts.iter().map(|t| format!(", {t}")).collect();
                Edit {
                    start: item.value.end,
                    end: item.value.end,
                    text: joined,
                }
            }
        }
        None => {
            let first = &oi[0];
            if own_lines(ot, oi, 0) {
                let indent = " ".repeat(indent_at(ot, first.start));
                // Above the first entry's notes, which belong to it (and may go with it).
                let at = noted_start(ot, first.start);
                let lines: String = texts.iter().map(|t| format!("{indent}{t},\n")).collect();
                Edit {
                    start: at,
                    end: at,
                    text: lines,
                }
            } else {
                let joined: String = texts.iter().map(|t| format!("{t}, ")).collect();
                Edit {
                    start: first.start,
                    end: first.start,
                    text: joined,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::merge::apply;
    use super::super::tree::{Kind, parse};
    use super::*;

    /// The entries of the root group of `text`.
    fn items(text: &str) -> Vec<Item> {
        match parse(text).expect("RON").root.kind {
            Kind::Group { items, .. } => items,
            Kind::Scalar => panic!("a group"),
        }
    }

    const LINES: &str = "[\n    1,\n    // two\n    2,\n    3,\n]";

    #[test]
    fn an_entry_on_its_own_lines_goes_with_its_notes() {
        let oi = items(LINES);
        assert_eq!(
            apply(LINES, vec![removal(LINES, &oi, 1)]),
            "[\n    1,\n    3,\n]"
        );
    }

    #[test]
    fn an_inline_entry_goes_with_one_comma() {
        let text = "[1, 2, 3]";
        let oi = items(text);
        assert_eq!(apply(text, vec![removal(text, &oi, 1)]), "[1, 3]");
        assert_eq!(apply(text, vec![removal(text, &oi, 2)]), "[1, 2]");
    }

    #[test]
    fn new_entries_follow_the_style_of_their_neighbour() {
        let oi = items(LINES);
        let new = ["9".to_owned()];
        let after_first = apply(LINES, vec![insertion(LINES, &oi, Some(0), &new)]);
        assert_eq!(
            after_first,
            "[\n    1,\n    9,\n    // two\n    2,\n    3,\n]"
        );
        let first = apply(LINES, vec![insertion(LINES, &oi, None, &new)]);
        assert!(first.starts_with("[\n    9,\n    1,"), "{first}");
        let text = "[1, 2]";
        let inline = apply(text, vec![insertion(text, &items(text), Some(1), &new)]);
        assert_eq!(inline, "[1, 2, 9]");
    }
}
