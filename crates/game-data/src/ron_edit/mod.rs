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

mod entries;
mod lines;
mod merge;
mod render;
mod tree;

use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;

use merge::{apply, merge};
use tree::parse;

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
        let turret = (weapons.weapons.iter())
            .position(|w| w.name == "turret_cannon")
            .expect("shipped");
        weapons.weapons.remove(turret);
        let out = patch(&text, &weapons).expect("patches");
        assert!(!out.contains("turret_cannon"));
        assert!(!out.contains("Gun turrets: outranges"), "{out}");
        // The field docs at the top stay.
        assert!(out.contains("projectile_speed: tiles per second"));
        assert_eq!(load::<WeaponsFile>(&out), weapons);
    }

    #[test]
    fn the_last_entries_of_a_one_line_list_go() {
        let text = shipped(crate::AI_FILE);
        let mut ai: AiFile = load(&text);
        ai.medium
            .build_order
            .truncate(ai.medium.build_order.len() - 2);
        let out = patch(&text, &ai).expect("patches");
        assert_eq!(load::<AiFile>(&out), ai);
    }

    #[test]
    fn a_weapon_takes_an_arc_and_gives_it_up() {
        let text = shipped(crate::WEAPONS_FILE);
        let mut weapons: WeaponsFile = load(&text);
        weapons.weapons[0].arc = Some(crate::ArcDef {
            rise: "0.75".parse().expect("a decimal"),
            hit_radius: "0.5".parse().expect("a decimal"),
        });
        let out = patch(&text, &weapons).expect("patches");
        assert_eq!(load::<WeaponsFile>(&out), weapons);
        assert!(out.contains("Gun turrets: outranges"), "{out}");
        weapons.weapons[0].arc = None;
        assert_eq!(patch(&out, &weapons).expect("patches"), text);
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
    fn a_needed_base_level_comes_and_goes() {
        let text = shipped(crate::UNITS_FILE);
        let mut units: UnitsFile = load(&text);
        let tank = (units.units.iter())
            .position(|u| u.name == "tank")
            .expect("shipped");
        let lancer = (units.units.iter())
            .position(|u| u.name == "lancer")
            .expect("shipped");
        fn build(units: &mut UnitsFile, i: usize) -> &mut crate::BuildDef {
            units.units[i].build.as_mut().expect("made")
        }
        build(&mut units, tank).needs_base = 3;
        build(&mut units, lancer).needs_base = 1;
        let out = patch(&text, &units).expect("patches");
        assert_eq!(load::<UnitsFile>(&out), units);
        let (old, new) = changed_lines(&text, &out);
        assert_eq!(old.len(), new.len(), "{old:?} {new:?}");
        assert!(
            new.iter().any(|l| l.ends_with("time: \"11\"),")),
            "the lancer's gone: {new:?}"
        );
        assert!(new.iter().any(|l| l.contains("needs_base: 3)")), "{new:?}");
        build(&mut units, tank).needs_base = 1;
        build(&mut units, lancer).needs_base = 2;
        assert_eq!(patch(&out, &units).expect("patches"), text);
    }

    #[test]
    fn base_levels_are_changed_removed_and_added_back() {
        let text = shipped(crate::BUILDINGS_FILE);
        let mut buildings: BuildingsFile = load(&text);
        let shipped_levels = buildings.base_levels.clone().expect("shipped");

        // A third upgrade, needs dropped from the first and changed in the second.
        let levels = buildings.base_levels.as_mut().expect("shipped");
        levels.upgrades[0].needs.clear();
        levels.upgrades[1].needs = vec!["refinery".into()];
        levels.upgrades.push(crate::LevelUpgradeDef {
            cost: 3000,
            time: "60".parse().expect("a decimal"),
            needs: vec!["factory".into()],
        });
        let out = patch(&text, &buildings).expect("patches");
        assert_eq!(load::<BuildingsFile>(&out), buildings);
        assert!(out.contains("(cost: 1000, time: \"25\"),"), "{out}");
        assert!(
            out.contains("(cost: 3000, time: \"60\", needs: [\"factory\"]),"),
            "{out}"
        );
        assert!(
            out.contains("//   base_levels:"),
            "the field docs stay: {out}"
        );

        // Gone, and back as shipped.
        buildings.base_levels = None;
        let out = patch(&out, &buildings).expect("patches");
        assert_eq!(load::<BuildingsFile>(&out), buildings);
        assert!(!out.contains("base_levels: ("), "{out}");
        buildings.base_levels = Some(shipped_levels);
        let out = patch(&out, &buildings).expect("patches");
        assert_eq!(load::<BuildingsFile>(&out), buildings);
        assert!(out.starts_with(&text[..text.find("    base_levels").expect("shipped")]));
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
