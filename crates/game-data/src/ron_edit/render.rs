//! Writing a value of the new tree as text: on one line ([`compact`]) or laid out
//! ([`render`]).

use super::tree::{Item, Key, Kind, Node};

/// Lines longer than this are broken over several lines when a value is written out.
const WIDTH: usize = 100;
/// Indentation of one nesting level, in spaces.
pub(super) const INDENT: usize = 4;

/// `key: value` (or the value) of a new entry, laid out at `indent`.
pub(super) fn entry_text(nt: &str, item: &Item, indent: usize) -> String {
    let value = render(nt, &item.value, indent);
    match &item.key {
        Some(Key::Field(f)) => format!("{f}: {value}"),
        Some(Key::Map(k)) => format!("{}: {value}", compact(nt, k)),
        None => value,
    }
}

/// A value on one line: `name(a: 1, b: [2, 3])`.
pub(super) fn compact(text: &str, node: &Node) -> String {
    match &node.kind {
        Kind::Scalar => text[node.start..node.end].to_owned(),
        Kind::Group { name, open, items } => {
            let inner: Vec<String> = items
                .iter()
                .map(|item| {
                    let value = compact(text, &item.value);
                    match &item.key {
                        Some(Key::Field(f)) => format!("{f}: {value}"),
                        Some(Key::Map(k)) => format!("{}: {value}", compact(text, k)),
                        None => value,
                    }
                })
                .collect();
            let (o, c) = brackets(*open);
            format!(
                "{}{o}{}{c}",
                name.as_deref().unwrap_or(""),
                inner.join(", ")
            )
        }
    }
}

fn brackets(open: u8) -> (char, char) {
    match open {
        b'(' => ('(', ')'),
        b'[' => ('[', ']'),
        _ => ('{', '}'),
    }
}

/// A value laid out for a line indented by `indent`: on one line if it fits in [`WIDTH`],
/// else one entry per line.
pub(super) fn render(text: &str, node: &Node, indent: usize) -> String {
    let one_line = compact(text, node);
    let Kind::Group { name, open, items } = &node.kind else {
        return one_line;
    };
    if indent + one_line.len() <= WIDTH || items.is_empty() {
        return one_line;
    }
    let (o, c) = brackets(*open);
    let pad = " ".repeat(indent + INDENT);
    let mut out = format!("{}{o}\n", name.as_deref().unwrap_or(""));
    for item in items {
        out.push_str(&pad);
        out.push_str(&entry_text(text, item, indent + INDENT));
        out.push_str(",\n");
    }
    out.push_str(&" ".repeat(indent));
    out.push(c);
    out
}

#[cfg(test)]
mod tests {
    use super::super::tree::parse;
    use super::*;

    #[test]
    fn a_value_is_written_on_one_line_when_it_fits() {
        let text = "A(\n  b: [1,\n 2],\n  c: {\"k\": x},\n)";
        let root = parse(text).expect("RON").root;
        assert_eq!(compact(text, &root), "A(b: [1, 2], c: {\"k\": x})");
        assert_eq!(render(text, &root, 0), compact(text, &root));
    }

    #[test]
    fn a_long_value_is_laid_out_one_entry_per_line() {
        let long = "x".repeat(WIDTH);
        let text = format!("(a: 1, b: \"{long}\")");
        let root = parse(&text).expect("RON").root;
        let rendered = render(&text, &root, INDENT);
        assert_eq!(
            rendered,
            format!("(\n        a: 1,\n        b: \"{long}\",\n    )")
        );
    }
}
