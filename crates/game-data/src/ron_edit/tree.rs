//! Reading RON text as a syntax tree that knows where each value stands ([`parse`]), comments
//! and layout left out of the tree but kept in the text.

use super::PatchError;

/// A parsed file: its root value and whether it enables `implicit_some`.
pub(super) struct Doc {
    pub(super) root: Node,
    pub(super) implicit_some: bool,
}

/// A value and where it stands in its text (`start..end`).
#[derive(Debug, Clone)]
pub(super) struct Node {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) kind: Kind,
}

#[derive(Debug, Clone)]
pub(super) enum Kind {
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
pub(super) struct Item {
    pub(super) key: Option<Key>,
    pub(super) value: Node,
    /// Where the entry starts (its key, or its value).
    pub(super) start: usize,
    /// Just past its comma, if one follows.
    pub(super) comma_end: Option<usize>,
}

#[derive(Debug, Clone)]
pub(super) enum Key {
    /// A struct field name.
    Field(String),
    /// A map key.
    Map(Node),
}

pub(super) fn parse(text: &str) -> Result<Doc, PatchError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_know_where_they_stand() {
        let text = "#![enable(implicit_some)]\n// a note\nUnit(name: \"t\", list: [1, 2], map: {\"k\": 3})";
        let doc = parse(text).expect("RON");
        assert!(doc.implicit_some);
        assert_eq!(
            &text[doc.root.start..doc.root.end],
            &text[text.find("Unit").unwrap()..]
        );
        let Kind::Group { name, open, items } = &doc.root.kind else {
            panic!("a struct is a group");
        };
        assert_eq!((name.as_deref(), *open), (Some("Unit"), b'('));
        assert!(matches!(&items[0].key, Some(Key::Field(f)) if f == "name"));
        assert_eq!(&text[items[0].value.start..items[0].value.end], "\"t\"");
        assert!(items[0].comma_end.is_some() && items[2].comma_end.is_none());
        let Kind::Group { items: map, .. } = &items[2].value.kind else {
            panic!("a map is a group");
        };
        assert!(matches!(&map[0].key, Some(Key::Map(_))));
    }

    #[test]
    fn comments_are_trivia_and_bad_text_is_refused() {
        let doc = parse("/* a /* nested */ note */ [1, // one\n 2]").expect("RON");
        assert!(matches!(&doc.root.kind, Kind::Group { items, .. } if items.len() == 2));
        assert!(matches!(parse("[1, 2"), Err(PatchError::Syntax(..))));
        assert_eq!(
            parse("1 2").err(),
            Some(PatchError::Syntax(2, "the end of the file"))
        );
    }
}
