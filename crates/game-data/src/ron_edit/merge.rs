//! Matching the old and new trees and collecting the text edits between them ([`merge`]), and
//! applying those ([`apply`]).

use super::entries::{insertion, item_indent, removal};
use super::lines::indent_at;
use super::render::{compact, entry_text, render};
use super::tree::{Item, Key, Kind, Node};

/// A text change: replace `start..end` of the old text.
pub(super) struct Edit {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) text: String,
}

/// `old` with `edits` made, which must not overlap.
pub(super) fn apply(old: &str, mut edits: Vec<Edit>) -> String {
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
pub(super) fn merge(ot: &str, old: &Node, nt: &str, new: &Node, edits: &mut Vec<Edit>) {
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

/// How the entries of an old and a new group are matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Matching {
    /// By field name or map key: every entry has one. Such entries may stand in any order.
    Keyed,
    /// By the `name` field: every entry is a struct with one.
    Named,
    /// By position.
    Positional,
}

impl Matching {
    /// How the entries `oi` (in `ot`) and `ni` (in `nt`) are matched.
    fn of(ot: &str, oi: &[Item], nt: &str, ni: &[Item]) -> Matching {
        if oi.iter().chain(ni).all(|i| i.key.is_some()) {
            Matching::Keyed
        } else if oi.iter().all(|i| entry_name(ot, &i.value).is_some())
            && ni.iter().all(|i| entry_name(nt, &i.value).is_some())
        {
            Matching::Named
        } else {
            Matching::Positional
        }
    }

    /// What entry `item`, number `at` of its group in `text`, is matched by.
    fn id(self, text: &str, item: &Item, at: usize) -> String {
        match self {
            Matching::Keyed => key_text(text, &item.key).unwrap_or_default(),
            Matching::Named => entry_name(text, &item.value).unwrap_or_default(),
            Matching::Positional => at.to_string(),
        }
    }
}

/// For each new entry, the old entry it matches, if any; `None` if two new entries match one
/// old entry.
fn match_entries(
    matching: Matching,
    (ot, oi): (&str, &[Item]),
    (nt, ni): (&str, &[Item]),
) -> Option<Vec<Option<usize>>> {
    let old_ids: Vec<String> = (oi.iter().enumerate())
        .map(|(n, i)| matching.id(ot, i, n))
        .collect();
    let mut found: Vec<Option<usize>> = Vec::with_capacity(ni.len());
    for (n, item) in ni.iter().enumerate() {
        let key = matching.id(nt, item, n);
        match old_ids.iter().position(|k| *k == key) {
            Some(o) if found.contains(&Some(o)) => return None,
            o => found.push(o),
        }
    }
    if matching == Matching::Named {
        pair_renamed(&mut found, oi.len());
    }
    Some(found)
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
    let matching = Matching::of(ot, oi, nt, ni);
    let Some(found) = match_entries(matching, (ot, oi), (nt, ni)) else {
        return false;
    };
    let mut matched = vec![false; oi.len()];
    // Inserts, grouped by the old entry they follow (`None`: before the first).
    let mut inserts: Vec<(Option<usize>, Vec<String>)> = Vec::new();
    let mut last: Option<usize> = None;
    for (item, found) in ni.iter().zip(found) {
        match found {
            Some(o) => {
                // Fields and map entries may stand in any order; list entries keep theirs.
                if matching != Matching::Keyed && last.is_some_and(|l| o < l) {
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
        edits.extend(removal(ot, oi, &matched, o));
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

#[cfg(test)]
mod tests {
    use super::super::tree::parse;
    use super::*;

    /// The entries of the root group of `text`.
    fn items(text: &str) -> Vec<Item> {
        match parse(text).expect("RON").root.kind {
            Kind::Group { items, .. } => items,
            Kind::Scalar => panic!("a group"),
        }
    }

    /// `old` turned into `new` by the edits [`merge`] finds.
    fn merged(old: &str, new: &str) -> String {
        let mut edits = Vec::new();
        let (o, n) = (parse(old).expect("RON"), parse(new).expect("RON"));
        merge(old, &o.root, new, &n.root, &mut edits);
        apply(old, edits)
    }

    #[test]
    fn numbers_written_differently_are_the_same() {
        assert!(same_scalar("1", "1.0") && same_scalar("1_000", "1000"));
        assert!(!same_scalar("1", "2") && !same_scalar("\"1\"", "1"));
    }

    #[test]
    fn entries_are_matched_by_key_name_or_position() {
        let (ot, nt) = ("(a: 1, b: 2)", "(b: 3, c: 4)");
        let (oi, ni) = (items(ot), items(nt));
        assert_eq!(Matching::of(ot, &oi, nt, &ni), Matching::Keyed);
        assert_eq!(
            match_entries(Matching::Keyed, (ot, &oi), (nt, &ni)),
            Some(vec![Some(1), None])
        );
        let (ot, nt) = ("[(name: \"x\"), (name: \"y\")]", "[(name: \"y\")]");
        let (oi, ni) = (items(ot), items(nt));
        assert_eq!(Matching::of(ot, &oi, nt, &ni), Matching::Named);
        let (ot, nt) = ("[1, 2]", "[1, 2, 3]");
        assert_eq!(
            Matching::of(ot, &items(ot), nt, &items(nt)),
            Matching::Positional
        );
    }

    #[test]
    fn a_renamed_entry_pairs_with_the_old_one_in_its_place() {
        let mut found = vec![Some(0), None, Some(2)];
        pair_renamed(&mut found, 3);
        assert_eq!(found, [Some(0), Some(1), Some(2)]);
        let mut found = vec![Some(0), None, None];
        pair_renamed(&mut found, 2);
        assert_eq!(
            found,
            [Some(0), None, None],
            "two new entries, one free old one"
        );
    }

    #[test]
    fn only_what_differs_is_edited() {
        assert_eq!(
            merged("(a: 1, // one\n b: 2)", "(a: 5, b: 2)"),
            "(a: 5, // one\n b: 2)"
        );
        assert_eq!(merged("[1, 2]", "[1, 2, 3]"), "[1, 2, 3]");
        assert_eq!(
            merged("A(x: 1)", "B(y: 2)"),
            "B(y: 2)",
            "another shape is rewritten"
        );
    }
}
