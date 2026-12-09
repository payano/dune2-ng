//! Saving data files without losing their comments or layout (X-10).
//!
//! The RON files carry their field docs and notes as comments and are laid out by hand (a
//! model's shapes one per line or two). Serialising a changed value afresh would erase all of
//! that, so [`patch`] edits the file's text instead: it reads the old text and the new value
//! as syntax trees and rewrites only what differs. A changed number or string is replaced
//! where it stands; an added field, list entry or map entry is inserted in the style of its
//! neighbours (one per line or inline); a removed one goes with the comment lines right above
//! it. List entries that have a `name` field are matched by name, so adding a unit in the
//! middle leaves the others untouched; other lists by position. Where the shape of a value
//! changed (another enum variant, entries reordered), that value is written out again whole.
//!
//! The result is checked: it must read back as the new value, else [`patch`] fails and the
//! file should not be written.

use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Lines longer than this are broken over several lines when a value is written out.
const WIDTH: usize = 100;
/// Indentation of one nesting level.
const INDENT: usize = 4;

/// Why a file could not be patched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    /// The old text is not RON this module can read (byte offset, what was expected).
    Syntax(usize, &'static str),
    /// The value could not be serialised.
    Serialize(String),
    /// The patched text did not read back as the new value (a bug in this module).
    Mismatch(String),
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::Syntax(at, what) => write!(f, "byte {at}: expected {what}"),
            PatchError::Serialize(e) => write!(f, "cannot write the value: {e}"),
            PatchError::Mismatch(e) => write!(f, "the saved text would not read back: {e}"),
        }
    }
}

impl std::error::Error for PatchError {}

/// The text of a data file holding `value`, made from `old` (the file as it is) by changing
/// only what differs. `old` must be readable RON; it need not hold a valid value.
///
/// # Errors
/// `old` is not RON, `value` cannot be serialised, or the result does not read back as
/// `value`.
pub fn patch<T>(old: &str, value: &T) -> Result<String, PatchError>
where
    T: Serialize + DeserializeOwned + PartialEq,
{
    let old_doc = parse(old)?;
    let mut options = ron::Options::default();
    if old_doc.implicit_some {
        options = options.with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    }
    let new_text = options
        .to_string(value)
        .map_err(|e| PatchError::Serialize(e.to_string()))?;
    let new_doc = parse(&new_text)?;
    let mut edits = Vec::new();
    merge(old, &old_doc.root, &new_text, &new_doc.root, &mut edits);
    let patched = apply(old, edits);
    let back: T = options
        .from_str(&patched)
        .map_err(|e| PatchError::Mismatch(e.to_string()))?;
    if back != *value {
        return Err(PatchError::Mismatch("a different value".into()));
    }
    Ok(patched)
}

/// A parsed file: its root value and whether it enables `implicit_some`.
struct Doc {
    root: Node,
    implicit_some: bool,
}

/// A value and where it stands in its text (`start..end`).
#[derive(Debug, Clone)]
struct Node {
    start: usize,
    end: usize,
    kind: Kind,
}

#[derive(Debug, Clone)]
enum Kind {
    /// A number, string, char, `true`/`false` or a bare identifier (unit variant, `None`).
    Scalar,
    /// `name(...)`, `(...)`, `[...]` or `{...}`.
    Group {
        name: Option<String>,
        open: u8,
        items: Vec<Item>,
    },
}

/// One entry of a group: a value, maybe with a field name or a map key.
#[derive(Debug, Clone)]
struct Item {
    key: Option<Key>,
    value: Node,
    /// Where the entry starts (its key, or its value).
    start: usize,
    /// Just past its comma, if one follows.
    comma_end: Option<usize>,
}

#[derive(Debug, Clone)]
enum Key {
    /// A struct field name.
    Field(String),
    /// A map key.
    Map(Node),
}

fn parse(text: &str) -> Result<Doc, PatchError> {
    let mut p = Parser {
        s: text.as_bytes(),
        i: 0,
    };
    let mut implicit_some = false;
    loop {
        p.trivia();
        if p.s[p.i..].starts_with(b"#![") {
            let start = p.i;
            while p.i < p.s.len() && p.s[p.i] != b']' {
                p.i += 1;
            }
            p.expect(b']', "`]`")?;
            implicit_some |= text[start..p.i].contains("implicit_some");
        } else {
            break;
        }
    }
    let root = p.value()?;
    p.trivia();
    if p.i != p.s.len() {
        return Err(PatchError::Syntax(p.i, "the end of the file"));
    }
    Ok(Doc {
        root,
        implicit_some,
    })
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    /// Skips whitespace and comments.
    fn trivia(&mut self) {
        loop {
            while self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                self.i += 1;
            }
            if self.s[self.i..].starts_with(b"//") {
                while self.peek().is_some_and(|c| c != b'\n') {
                    self.i += 1;
                }
            } else if self.s[self.i..].starts_with(b"/*") {
                let mut depth = 0;
                while self.i < self.s.len() {
                    if self.s[self.i..].starts_with(b"/*") {
                        depth += 1;
                        self.i += 2;
                    } else if self.s[self.i..].starts_with(b"*/") {
                        depth -= 1;
                        self.i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        self.i += 1;
                    }
                }
            } else {
                return;
            }
        }
    }

    fn expect(&mut self, c: u8, what: &'static str) -> Result<(), PatchError> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(PatchError::Syntax(self.i, what))
        }
    }

    fn ident(&mut self) -> Option<String> {
        let start = self.i;
        if !self
            .peek()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        {
            return None;
        }
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            self.i += 1;
        }
        Some(String::from_utf8_lossy(&self.s[start..self.i]).into_owned())
    }

    fn value(&mut self) -> Result<Node, PatchError> {
        self.trivia();
        let start = self.i;
        let Some(c) = self.peek() else {
            return Err(PatchError::Syntax(self.i, "a value"));
        };
        match c {
            b'(' | b'[' | b'{' => self.group(start, None),
            b'"' => {
                self.string()?;
                Ok(self.scalar(start))
            }
            b'r' if matches!(self.s.get(self.i + 1), Some(b'"' | b'#')) => {
                self.raw_string()?;
                Ok(self.scalar(start))
            }
            b'\'' => {
                self.i += 1;
                if self.peek() == Some(b'\\') {
                    self.i += 1;
                }
                while self.peek().is_some_and(|c| c != b'\'') {
                    self.i += 1;
                }
                self.expect(b'\'', "`'`")?;
                Ok(self.scalar(start))
            }
            b'-' | b'+' | b'.' | b'0'..=b'9' => {
                self.i += 1;
                while self.peek().is_some_and(|c| {
                    c.is_ascii_alphanumeric()
                        || matches!(c, b'.' | b'_')
                        || (matches!(c, b'-' | b'+') && matches!(self.s[self.i - 1], b'e' | b'E'))
                }) {
                    self.i += 1;
                }
                Ok(self.scalar(start))
            }
            _ => {
                let Some(name) = self.ident() else {
                    return Err(PatchError::Syntax(self.i, "a value"));
                };
                let after = self.i;
                self.trivia();
                if self.peek() == Some(b'(') {
                    self.group(start, Some(name))
                } else {
                    self.i = after;
                    Ok(self.scalar(start))
                }
            }
        }
    }

    fn scalar(&self, start: usize) -> Node {
        Node {
            start,
            end: self.i,
            kind: Kind::Scalar,
        }
    }

    fn string(&mut self) -> Result<(), PatchError> {
        self.i += 1;
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                b'\\' => self.i += 1,
                b'"' => return Ok(()),
                _ => {}
            }
        }
        Err(PatchError::Syntax(self.i, "`\"`"))
    }

    fn raw_string(&mut self) -> Result<(), PatchError> {
        self.i += 1;
        let mut hashes = 0;
        while self.peek() == Some(b'#') {
            hashes += 1;
            self.i += 1;
        }
        self.expect(b'"', "`\"`")?;
        let mut close = vec![b'"'];
        close.extend(std::iter::repeat_n(b'#', hashes));
        while self.i < self.s.len() {
            if self.s[self.i..].starts_with(&close) {
                self.i += close.len();
                return Ok(());
            }
            self.i += 1;
        }
        Err(PatchError::Syntax(self.i, "the end of a raw string"))
    }

    fn group(&mut self, start: usize, name: Option<String>) -> Result<Node, PatchError> {
        let open = self.peek().expect("an opening bracket");
        let close = match open {
            b'(' => b')',
            b'[' => b']',
            _ => b'}',
        };
        self.i += 1;
        let mut items = Vec::new();
        loop {
            self.trivia();
            if self.peek() == Some(close) {
                self.i += 1;
                break;
            }
            let item_start = self.i;
            let key = match open {
                b'{' => {
                    let key = self.value()?;
                    self.trivia();
                    self.expect(b':', "`:`")?;
                    Some(Key::Map(key))
                }
                b'(' => {
                    let before = self.i;
                    match self.ident() {
                        Some(field) => {
                            self.trivia();
                            if self.peek() == Some(b':') && self.s.get(self.i + 1) != Some(&b':') {
                                self.i += 1;
                                Some(Key::Field(field))
                            } else {
                                self.i = before;
                                None
                            }
                        }
                        None => None,
                    }
                }
                _ => None,
            };
            let value = self.value()?;
            self.trivia();
            let comma_end = if self.peek() == Some(b',') {
                self.i += 1;
                Some(self.i)
            } else if self.peek() == Some(close) {
                None
            } else {
                return Err(PatchError::Syntax(self.i, "`,` or a closing bracket"));
            };
            items.push(Item {
                key,
                value,
                start: item_start,
                comma_end,
            });
        }
        Ok(Node {
            start,
            end: self.i,
            kind: Kind::Group { name, open, items },
        })
    }
}

/// A text change: replace `start..end` of the old text.
struct Edit {
    start: usize,
    end: usize,
    text: String,
}

fn apply(old: &str, mut edits: Vec<Edit>) -> String {
    // Back to front, so earlier offsets stay valid; at one spot, a removal before an insert.
    edits.sort_by(|a, b| b.start.cmp(&a.start).then(b.end.cmp(&a.end)));
    let mut text = old.to_owned();
    for e in edits {
        text.replace_range(e.start..e.end, &e.text);
    }
    text
}

/// Whether two scalars mean the same: equal numbers (`1` and `1.0`), or equal text.
fn same_scalar(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let num = |s: &str| {
        s.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
            .then(|| s.replace('_', "").parse::<f64>().ok())
            .flatten()
    };
    matches!((num(a), num(b)), (Some(x), Some(y)) if x == y)
}

/// The text of a key, for matching entries.
fn key_text(text: &str, key: &Option<Key>) -> Option<String> {
    match key {
        Some(Key::Field(f)) => Some(f.clone()),
        Some(Key::Map(n)) => Some(text[n.start..n.end].to_owned()),
        None => None,
    }
}

/// The `name` field's text of a struct entry, if it has one.
fn entry_name(text: &str, node: &Node) -> Option<String> {
    let Kind::Group { items, .. } = &node.kind else {
        return None;
    };
    items
        .iter()
        .find_map(|item| match (&item.key, &item.value.kind) {
            (Some(Key::Field(f)), Kind::Scalar) if f == "name" => {
                Some(text[item.value.start..item.value.end].to_owned())
            }
            _ => None,
        })
}

/// Adds the edits that turn `old` (in `ot`) into `new` (in `nt`).
fn merge(ot: &str, old: &Node, nt: &str, new: &Node, edits: &mut Vec<Edit>) {
    match (&old.kind, &new.kind) {
        (Kind::Scalar, Kind::Scalar) => {
            let (a, b) = (&ot[old.start..old.end], &nt[new.start..new.end]);
            if !same_scalar(a, b) {
                edits.push(Edit {
                    start: old.start,
                    end: old.end,
                    text: b.to_owned(),
                });
            }
        }
        (
            Kind::Group {
                name: on,
                open: oo,
                items: oi,
            },
            Kind::Group {
                name: nn,
                open: no,
                items: ni,
            },
        ) if on == nn && oo == no && !oi.is_empty() => {
            if !merge_items(ot, old, oi, nt, ni, edits) {
                replace(ot, old, nt, new, edits);
            }
        }
        _ => {
            if !same_text(ot, old, nt, new) {
                replace(ot, old, nt, new, edits);
            }
        }
    }
}

/// Whether two values are written alike once laid out the same way.
fn same_text(ot: &str, old: &Node, nt: &str, new: &Node) -> bool {
    match (&old.kind, &new.kind) {
        (Kind::Scalar, Kind::Scalar) => {
            same_scalar(&ot[old.start..old.end], &nt[new.start..new.end])
        }
        _ => compact(ot, old) == compact(nt, new),
    }
}

fn replace(ot: &str, old: &Node, nt: &str, new: &Node, edits: &mut Vec<Edit>) {
    edits.push(Edit {
        start: old.start,
        end: old.end,
        text: render(nt, new, indent_at(ot, old.start)),
    });
}

/// Matches the entries of a group and adds their edits. False if they cannot be matched in
/// order (the group is then written out again whole).
fn merge_items(
    ot: &str,
    old: &Node,
    oi: &[Item],
    nt: &str,
    ni: &[Item],
    edits: &mut Vec<Edit>,
) -> bool {
    // How entries are matched: by key, by `name`, or by position.
    let keyed = oi.iter().chain(ni).all(|i| i.key.is_some());
    let named = !keyed
        && oi.iter().all(|i| entry_name(ot, &i.value).is_some())
        && ni.iter().all(|i| entry_name(nt, &i.value).is_some());
    let id = |text: &str, i: &Item, at: usize| -> String {
        if keyed {
            key_text(text, &i.key).unwrap_or_default()
        } else if named {
            entry_name(text, &i.value).unwrap_or_default()
        } else {
            at.to_string()
        }
    };
    let old_ids: Vec<String> = oi.iter().enumerate().map(|(n, i)| id(ot, i, n)).collect();
    let mut found: Vec<Option<usize>> = Vec::with_capacity(ni.len());
    for (n, item) in ni.iter().enumerate() {
        let key = id(nt, item, n);
        match old_ids.iter().position(|k| *k == key) {
            Some(o) if found.contains(&Some(o)) => return false,
            o => found.push(o),
        }
    }
    if named {
        pair_renamed(&mut found, oi.len());
    }
    let mut matched = vec![false; oi.len()];
    // Inserts, grouped by the old entry they follow (`None`: before the first).
    let mut inserts: Vec<(Option<usize>, Vec<String>)> = Vec::new();
    let mut last: Option<usize> = None;
    for (item, found) in ni.iter().zip(found) {
        match found {
            Some(o) => {
                // Fields and map entries may stand in any order; list entries keep theirs.
                if !keyed && last.is_some_and(|l| o < l) {
                    return false;
                }
                matched[o] = true;
                last = Some(o);
                merge(ot, &oi[o].value, nt, &item.value, edits);
            }
            None => {
                let indent = item_indent(ot, old, oi, last);
                let text = entry_text(nt, item, indent);
                match inserts.iter_mut().find(|(anchor, _)| *anchor == last) {
                    Some((_, texts)) => texts.push(text),
                    None => inserts.push((last, vec![text])),
                }
            }
        }
    }
    for (o, _) in matched.iter().enumerate().filter(|(_, m)| !**m) {
        edits.push(removal(ot, oi, o));
    }
    for (anchor, texts) in inserts {
        edits.push(insertion(ot, oi, anchor, &texts));
    }
    true
}

/// Takes entries renamed in place for the same entry: where a run of new entries matching
/// no old one stands between the same matched neighbours as as many old entries matching no
/// new one, they are paired in order (`found` maps new entries to old ones).
fn pair_renamed(found: &mut [Option<usize>], old_len: usize) {
    let mut n = 0;
    while n < found.len() {
        if found[n].is_some() {
            n += 1;
            continue;
        }
        let run_end = (n..found.len())
            .find(|&k| found[k].is_some())
            .unwrap_or(found.len());
        let before = found[..n].iter().rev().find_map(|f| *f);
        let after = found.get(run_end).copied().flatten().unwrap_or(old_len);
        let from = before.map_or(0, |b| b + 1);
        if from <= after {
            let free: Vec<usize> = (from..after)
                .filter(|o| !found.contains(&Some(*o)))
                .collect();
            if free.len() == run_end - n {
                for (slot, o) in found[n..run_end].iter_mut().zip(free) {
                    *slot = Some(o);
                }
            }
        }
        n = run_end;
    }
}

/// `key: value` (or the value) of a new entry, laid out at `indent`.
fn entry_text(nt: &str, item: &Item, indent: usize) -> String {
    let value = render(nt, &item.value, indent);
    match &item.key {
        Some(Key::Field(f)) => format!("{f}: {value}"),
        Some(Key::Map(k)) => format!("{}: {value}", compact(nt, k)),
        None => value,
    }
}

/// The indentation of entries in `old`'s group: that of the entry `near` (or the first).
fn item_indent(ot: &str, old: &Node, oi: &[Item], near: Option<usize>) -> usize {
    let item = &oi[near.unwrap_or(0)];
    if starts_line(ot, item.start) {
        indent_at(ot, item.start)
    } else {
        indent_at(ot, old.start) + INDENT
    }
}

/// Where the line holding `at` starts.
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |n| n + 1)
}

/// Just past the end of the line holding `at` (after its newline, if any).
fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |n| at + n + 1)
}

/// Whether only whitespace precedes `at` on its line.
fn starts_line(text: &str, at: usize) -> bool {
    text[line_start(text, at)..at].trim().is_empty()
}

/// Whether only whitespace or a line comment follows `at` on its line.
fn ends_line(text: &str, at: usize) -> bool {
    let rest = &text[at..line_end(text, at)];
    let rest = rest.trim();
    rest.is_empty() || rest.starts_with("//")
}

/// The indentation of the line holding `at`.
fn indent_at(text: &str, at: usize) -> usize {
    let start = line_start(text, at);
    text[start..].len() - text[start..].trim_start_matches(' ').len()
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
fn removal(ot: &str, oi: &[Item], i: usize) -> Edit {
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
fn insertion(ot: &str, oi: &[Item], anchor: Option<usize>, texts: &[String]) -> Edit {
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

/// A value on one line: `name(a: 1, b: [2, 3])`.
fn compact(text: &str, node: &Node) -> String {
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
fn render(text: &str, node: &Node, indent: usize) -> String {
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
    use super::*;
    use crate::{AiFile, BuildingsFile, UnitsFile, WeaponsFile};
    use serde::Deserialize;

    fn shipped(name: &str) -> String {
        let dir = crate::find_data_dir().expect("data dir");
        std::fs::read_to_string(dir.join(name)).expect("readable")
    }

    fn load<T: DeserializeOwned>(text: &str) -> T {
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(text)
            .expect("reads")
    }

    /// The lines of `a` and `b` that differ, as (old, new) after removing the common start
    /// and end.
    fn changed_lines<'a>(a: &'a str, b: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
        let (a, b): (Vec<_>, Vec<_>) = (a.lines().collect(), b.lines().collect());
        let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let tail = a[head..]
            .iter()
            .rev()
            .zip(b[head..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        (
            a[head..a.len() - tail].to_vec(),
            b[head..b.len() - tail].to_vec(),
        )
    }

    #[test]
    fn an_unchanged_value_leaves_every_shipped_file_as_it_is() {
        fn same<T: Serialize + DeserializeOwned + PartialEq>(name: &str) {
            let text = shipped(name);
            let value: T = load(&text);
            assert_eq!(patch(&text, &value).expect("patches"), text, "{name}");
        }
        same::<UnitsFile>(crate::UNITS_FILE);
        same::<BuildingsFile>(crate::BUILDINGS_FILE);
        same::<WeaponsFile>(crate::WEAPONS_FILE);
        same::<AiFile>(crate::AI_FILE);
    }

    #[test]
    fn a_changed_value_changes_only_its_line() {
        let text = shipped(crate::UNITS_FILE);
        let mut units: UnitsFile = load(&text);
        units.units[0].health += 1;
        let out = patch(&text, &units).expect("patches");
        let (old, new) = changed_lines(&text, &out);
        assert_eq!(old.len(), 1, "{old:?}");
        assert_eq!(new, [old[0].replace("250", "251")]);
    }

    #[test]
    fn an_added_unit_is_written_like_its_neighbours() {
        let text = shipped(crate::UNITS_FILE);
        let mut units: UnitsFile = load(&text);
        let mut scout = units.units[0].clone();
        scout.name = "scout".into();
        scout.harvester = None;
        units.units.push(scout);
        let out = patch(&text, &units).expect("patches");
        assert!(out.starts_with(&text[..text.find("    ],").expect("list end")]));
        let added = &out[out.find("\"scout\"").expect("added")..];
        // Too long for one line at this depth: one field per line, as the others.
        assert!(added.contains("\n            speed: \"2.5\",\n"), "{out}");
        assert_eq!(load::<UnitsFile>(&out), units);
    }

    #[test]
    fn a_unit_added_in_the_middle_leaves_the_others_alone() {
        let text = shipped(crate::UNITS_FILE);
        let mut units: UnitsFile = load(&text);
        let mut scout = units.units[0].clone();
        scout.name = "scout".into();
        units.units.insert(1, scout);
        let out = patch(&text, &units).expect("patches");
        let (old, new) = changed_lines(&text, &out);
        assert!(old.is_empty(), "{old:?}");
        assert!(new.iter().any(|l| l.contains("\"scout\"")));
    }

    #[test]
    fn a_renamed_entry_keeps_its_place_and_notes() {
        let text = shipped(crate::WEAPONS_FILE);
        let mut weapons: WeaponsFile = load(&text);
        weapons.weapons[0].name = "long_gun".into();
        weapons.weapons[0].damage += 1;
        let last = weapons.weapons.len() - 1;
        weapons.weapons[last].name = "turret_gun".into();
        let out = patch(&text, &weapons).expect("patches");
        let (old, new) = changed_lines(&text, &out);
        // Only the names and the damage change, where they stand.
        assert_eq!(old.len(), new.len(), "{old:?} {new:?}");
        assert!(new.iter().any(|l| l.contains("\"long_gun\"")), "{new:?}");
        assert!(out.contains("Gun turrets: outranges"), "{out}");
        assert_eq!(load::<WeaponsFile>(&out), weapons);
    }

    #[test]
    fn the_first_entry_replaced_by_a_new_one() {
        let text = shipped(crate::WEAPONS_FILE);
        let mut weapons: WeaponsFile = load(&text);
        // One taken out at the front, two new ones put there: written out, not paired.
        let mut first = weapons.weapons.remove(0);
        first.name = "a".into();
        let mut second = first.clone();
        second.name = "b".into();
        weapons.weapons.insert(0, second);
        weapons.weapons.insert(0, first);
        let out = patch(&text, &weapons).expect("patches");
        assert_eq!(load::<WeaponsFile>(&out), weapons);
        assert!(out.contains("projectile_speed: tiles per second"), "{out}");
    }

    #[test]
    fn a_removed_entry_takes_its_comment_with_it() {
        let text = shipped(crate::WEAPONS_FILE);
        let mut weapons: WeaponsFile = load(&text);
        weapons.weapons.pop();
        let out = patch(&text, &weapons).expect("patches");
        assert!(!out.contains("turret_cannon"));
        assert!(!out.contains("Gun turrets: outranges"), "{out}");
        // The field docs at the top stay.
        assert!(out.contains("projectile_speed: tiles per second"));
        assert_eq!(load::<WeaponsFile>(&out), weapons);
    }

    #[test]
    fn optional_fields_come_and_go() {
        let text = shipped(crate::UNITS_FILE);
        let mut units: UnitsFile = load(&text);
        units.units[0].weapon = None;
        units.units[1].weapon = Some("cannon".into());
        units.units[1].harvester = None;
        let out = patch(&text, &units).expect("patches");
        assert_eq!(load::<UnitsFile>(&out), units);
        // Two lines gone, one added (written as the lines around it), nothing else touched.
        assert_eq!(out.lines().count(), text.lines().count() - 1, "{out}");
        assert!(out.lines().all(|l| text.lines().any(|t| t == l)), "{out}");
    }

    #[test]
    fn map_entries_are_matched_by_key() {
        let text = shipped(crate::WEAPONS_FILE);
        let mut weapons: WeaponsFile = load(&text);
        weapons.weapons[0].versus.insert("light".into(), 80);
        weapons.weapons[0].versus.remove("structure");
        let out = patch(&text, &weapons).expect("patches");
        assert!(
            out.contains("versus: {\"light\": 80, \"heavy\": 75},"),
            "{out}"
        );
        assert_eq!(load::<WeaponsFile>(&out), weapons);
    }

    /// A file shaped like `models.ron`: inline entries over several lines, comments between.
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Shapes {
        shapes: Vec<Shape>,
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum Form {
        Box { size: (f32, f32, f32) },
        Cylinder { radius: f32, height: f32 },
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Shape {
        form: Form,
        #[serde(default)]
        at: (f32, f32, f32),
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paint: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mirror: bool,
    }

    const SHAPES: &str = "\
// Header.
#![enable(implicit_some)]
(
    shapes: [
        // Tracks.
        (form: Box(size: (0.15, 0.17, 0.92)), at: (0.24, 0.085, 0),
            paint: \"rubber\", mirror: true),
        // Barrel.
        (form: Cylinder(radius: 0.024, height: 0.46), at: (0, 0.055, -0.26), paint: \"dark\"),
    ],
)
";

    #[test]
    fn hand_laid_out_shapes_keep_their_layout() {
        let mut shapes: Shapes = load(SHAPES);
        assert_eq!(patch(SHAPES, &shapes).expect("patches"), SHAPES);

        shapes.shapes[1].form = Form::Cylinder {
            radius: 0.03,
            height: 0.46,
        };
        shapes.shapes[0].mirror = false;
        shapes.shapes[1].mirror = true;
        let out = patch(SHAPES, &shapes).expect("patches");
        assert_eq!(
            out,
            SHAPES
                .replace("radius: 0.024", "radius: 0.03")
                .replace("\"rubber\", mirror: true)", "\"rubber\")")
                .replace("paint: \"dark\")", "paint: \"dark\", mirror: true)")
        );

        shapes.shapes[0].form = Form::Cylinder {
            radius: 0.1,
            height: 0.2,
        };
        let out = patch(SHAPES, &shapes).expect("patches");
        assert!(
            out.contains("(form: Cylinder(radius: 0.1, height: 0.2), at:"),
            "{out}"
        );
        assert!(out.contains("// Tracks.") && out.contains("// Header."));
    }

    #[test]
    fn text_that_is_not_ron_is_refused() {
        let units: UnitsFile = load(&shipped(crate::UNITS_FILE));
        assert!(matches!(
            patch("(units: [", &units),
            Err(PatchError::Syntax(..))
        ));
    }
}
