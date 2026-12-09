//! The data files being designed (X-17): `units.ron`, `buildings.ron` and `weapons.ron` as
//! their serde types, with add, duplicate and delete, a check through the same conversion the
//! game loads them with, and saving that patches the files' text ([`game_data::ron_edit`]) so
//! their comments stay. No Bevy here.

use std::path::{Path, PathBuf};

use game_core::Rules;
use game_data::{
    AI_FILE, BUILDINGS_FILE, BuildingDef, BuildingsFile, Decimal, UNITS_FILE, UnitDef, UnitsFile,
    WEAPONS_FILE, WeaponDef, WeaponsFile,
};

/// One of the designer's lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Units,
    Buildings,
    Weapons,
    Armours,
}

impl Table {
    pub const ALL: [Table; 4] = [
        Table::Units,
        Table::Buildings,
        Table::Weapons,
        Table::Armours,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Table::Units => "Units",
            Table::Buildings => "Buildings",
            Table::Weapons => "Weapons",
            Table::Armours => "Armours",
        }
    }

    /// The name a blank new entry starts from.
    fn blank_name(self) -> &'static str {
        match self {
            Table::Units => "new_unit",
            Table::Buildings => "new_building",
            Table::Weapons => "new_weapon",
            Table::Armours => "new_armour",
        }
    }
}

/// The three rule files: as saved, as edited, and their text on disk.
#[derive(Debug)]
pub struct DataDoc {
    dir: PathBuf,
    pub units: UnitsFile,
    pub buildings: BuildingsFile,
    pub weapons: WeaponsFile,
    saved: (UnitsFile, BuildingsFile, WeaponsFile),
    /// The files' text as last read or written, which saving patches.
    texts: [String; 3],
}

fn read(dir: &Path, name: &str) -> Result<String, String> {
    std::fs::read_to_string(dir.join(name)).map_err(|e| format!("{name}: {e}"))
}

impl DataDoc {
    /// Reads the files in `dir`.
    ///
    /// # Errors
    /// A file that cannot be read or parsed.
    pub fn load(dir: &Path) -> Result<DataDoc, String> {
        let texts = [
            read(dir, UNITS_FILE)?,
            read(dir, BUILDINGS_FILE)?,
            read(dir, WEAPONS_FILE)?,
        ];
        let units = game_data::parse_units(&texts[0]).map_err(|e| e.to_string())?;
        let buildings = game_data::parse_buildings(&texts[1]).map_err(|e| e.to_string())?;
        let weapons = game_data::parse_weapons(&texts[2]).map_err(|e| e.to_string())?;
        Ok(DataDoc {
            dir: dir.to_owned(),
            saved: (units.clone(), buildings.clone(), weapons.clone()),
            units,
            buildings,
            weapons,
            texts,
        })
    }

    /// Whether anything changed since the last save.
    pub fn dirty(&self) -> bool {
        (&self.units, &self.buildings, &self.weapons)
            != (&self.saved.0, &self.saved.1, &self.saved.2)
    }

    /// Whether the files as edited would load in the game: the rules (as the game converts
    /// them) and `ai.ron` against them.
    ///
    /// # Errors
    /// What the game would refuse, naming the entry.
    pub fn check(&self) -> Result<Rules, String> {
        let rules = game_data::to_rules(&self.units, &self.buildings, &self.weapons)
            .map_err(|e| e.to_string())?;
        let ai = read(&self.dir, AI_FILE)?;
        game_data::parse_ai(&ai)
            .and_then(|file| game_data::to_ai(&file, &rules))
            .map_err(|e| e.to_string())?;
        Ok(rules)
    }

    /// Writes the changed files, keeping their comments. Refused while [`DataDoc::check`]
    /// fails.
    ///
    /// # Errors
    /// Why not: the check, or a file that cannot be patched or written.
    pub fn save(&mut self) -> Result<(), String> {
        self.check()?;
        let patched = [
            patch_if(&self.texts[0], &self.saved.0, &self.units)?,
            patch_if(&self.texts[1], &self.saved.1, &self.buildings)?,
            patch_if(&self.texts[2], &self.saved.2, &self.weapons)?,
        ];
        for ((name, text), slot) in [UNITS_FILE, BUILDINGS_FILE, WEAPONS_FILE]
            .into_iter()
            .zip(patched)
            .zip(&mut self.texts)
        {
            if let Some(text) = text {
                std::fs::write(self.dir.join(name), &text).map_err(|e| format!("{name}: {e}"))?;
                *slot = text;
            }
        }
        self.saved = (
            self.units.clone(),
            self.buildings.clone(),
            self.weapons.clone(),
        );
        Ok(())
    }

    /// Back to the last save.
    pub fn revert(&mut self) {
        (self.units, self.buildings, self.weapons) = self.saved.clone();
    }

    /// The entries' names in `table`, in file order.
    pub fn names(&self, table: Table) -> Vec<String> {
        match table {
            Table::Units => self.units.units.iter().map(|u| u.name.clone()).collect(),
            Table::Buildings => (self.buildings.buildings.iter())
                .map(|b| b.name.clone())
                .collect(),
            Table::Weapons => (self.weapons.weapons.iter())
                .map(|w| w.name.clone())
                .collect(),
            Table::Armours => self.weapons.armours.clone(),
        }
    }

    /// `base`, or `base_2`, `base_3`, ... : the first not yet a name in `table`.
    pub fn unique_name(&self, table: Table, base: &str) -> String {
        let names = self.names(table);
        let base = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        let base = if base.is_empty() {
            table.blank_name()
        } else {
            base
        };
        (1..)
            .map(|n| {
                if n == 1 {
                    base.to_owned()
                } else {
                    format!("{base}_{n}")
                }
            })
            .find(|name| !names.contains(name))
            .expect("some name is free")
    }

    /// Adds an entry to the end of `table`: a copy of entry `copy_of` under a new name, or a
    /// blank one. Returns its index.
    pub fn add(&mut self, table: Table, copy_of: Option<usize>) -> usize {
        let base = copy_of
            .and_then(|i| self.names(table).get(i).cloned())
            .unwrap_or_else(|| table.blank_name().to_owned());
        let name = self.unique_name(table, &base);
        let armour = self.weapons.armours.first().cloned().unwrap_or_default();
        match table {
            Table::Units => {
                let mut unit = copy_of
                    .and_then(|i| self.units.units.get(i).cloned())
                    .unwrap_or_else(|| blank_unit(armour));
                unit.name = name;
                self.units.units.push(unit);
                self.units.units.len() - 1
            }
            Table::Buildings => {
                let mut building = copy_of
                    .and_then(|i| self.buildings.buildings.get(i).cloned())
                    .unwrap_or_else(|| blank_building(armour));
                building.name = name;
                self.buildings.buildings.push(building);
                self.buildings.buildings.len() - 1
            }
            Table::Weapons => {
                let mut weapon = copy_of
                    .and_then(|i| self.weapons.weapons.get(i).cloned())
                    .unwrap_or_else(blank_weapon);
                weapon.name = name;
                self.weapons.weapons.push(weapon);
                self.weapons.weapons.len() - 1
            }
            Table::Armours => {
                self.weapons.armours.push(name);
                self.weapons.armours.len() - 1
            }
        }
    }

    /// Removes entry `i` of `table` (nothing if there is none). What still names it then fails
    /// the check until changed.
    pub fn remove(&mut self, table: Table, i: usize) {
        let len = self.names(table).len();
        if i >= len {
            return;
        }
        match table {
            Table::Units => drop(self.units.units.remove(i)),
            Table::Buildings => drop(self.buildings.buildings.remove(i)),
            Table::Weapons => drop(self.weapons.weapons.remove(i)),
            Table::Armours => drop(self.weapons.armours.remove(i)),
        }
    }

    /// The entry of `table` a check message is about: the first name in backticks that names
    /// one.
    pub fn entry_in(&self, message: &str, table: Table) -> Option<usize> {
        let names = self.names(table);
        message
            .split('`')
            .skip(1)
            .step_by(2)
            .find_map(|quoted| names.iter().position(|n| n == quoted))
    }
}

/// The patched text of a file whose value went from `saved` to `value`; `None` if unchanged.
fn patch_if<T>(text: &str, saved: &T, value: &T) -> Result<Option<String>, String>
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq,
{
    if saved == value {
        return Ok(None);
    }
    game_data::ron_edit::patch(text, value)
        .map(Some)
        .map_err(|e| e.to_string())
}

fn decimal(text: &str) -> Decimal {
    text.parse().expect("a valid decimal")
}

fn blank_unit(armour: String) -> UnitDef {
    UnitDef {
        name: String::new(),
        speed: decimal("2"),
        harvester: None,
        build: None,
        health: 100,
        armour,
        weapon: None,
        sight: 5,
    }
}

fn blank_building(armour: String) -> BuildingDef {
    BuildingDef {
        name: String::new(),
        size: (2, 2),
        refinery: false,
        power: 0,
        build: None,
        health: 500,
        armour,
        sight: 4,
        weapon: None,
        wall: false,
    }
}

fn blank_weapon() -> WeaponDef {
    WeaponDef {
        name: String::new(),
        damage: 10,
        range: decimal("4"),
        reload: decimal("1"),
        projectile_speed: decimal("10"),
        versus: std::collections::BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copy of the shipped data files in a fresh directory.
    fn copy(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("designer-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let shipped = game_data::find_data_dir().expect("shipped data");
        for file in [UNITS_FILE, BUILDINGS_FILE, WEAPONS_FILE, AI_FILE] {
            std::fs::copy(shipped.join(file), dir.join(file)).expect("copy");
        }
        dir
    }

    #[test]
    fn the_shipped_files_load_clean() {
        let dir = copy("load");
        let doc = DataDoc::load(&dir).expect("loads");
        assert!(!doc.dirty());
        assert!(doc.check().is_ok());
        assert!(doc.names(Table::Units).contains(&"tank".to_owned()));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_duplicated_unit_is_saved_beside_the_others() {
        let dir = copy("dup");
        let before = std::fs::read_to_string(dir.join(UNITS_FILE)).expect("readable");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let tank = doc.names(Table::Units).iter().position(|n| n == "tank");
        let i = doc.add(Table::Units, tank);
        assert_eq!(doc.units.units[i].name, "tank_2");
        doc.units.units[i].health = 333;
        assert!(doc.dirty());
        let rules = doc.check().expect("valid");
        assert_eq!(
            rules
                .unit(rules.unit_kind("tank_2").expect("added"))
                .unwrap()
                .health,
            333
        );
        doc.save().expect("saves");
        assert!(!doc.dirty());

        let after = std::fs::read_to_string(dir.join(UNITS_FILE)).expect("readable");
        // The old text is kept whole, the field docs included; the new entry is added.
        let end = before.rfind("    ],").expect("list end");
        assert!(after.starts_with(&before[..end]), "{after}");
        assert!(after.contains("name: \"tank_2\""));
        let again = DataDoc::load(&dir).expect("loads again");
        assert_eq!(again.units, doc.units);
        // Files left alone are not written.
        let weapons = std::fs::read_to_string(dir.join(WEAPONS_FILE)).expect("readable");
        assert_eq!(weapons, doc.texts[2]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_invalid_edit_names_its_entry_and_is_not_saved() {
        let dir = copy("invalid");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let i = doc.add(Table::Units, None);
        doc.units.units[i].health = 0;
        let why = doc.check().expect_err("zero health");
        assert_eq!(doc.entry_in(&why, Table::Units), Some(i), "{why}");
        assert!(doc.save().is_err());
        let on_disk = DataDoc::load(&dir).expect("loads");
        assert!(!on_disk.names(Table::Units).contains(&"new_unit".to_owned()));

        doc.revert();
        assert!(!doc.dirty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn removing_what_is_still_named_fails_the_check() {
        let dir = copy("remove");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let cannon = doc.names(Table::Weapons).iter().position(|n| n == "cannon");
        doc.remove(Table::Weapons, cannon.expect("a cannon"));
        let why = doc.check().expect_err("the tank names it");
        assert!(why.contains("cannon"), "{why}");
        // A building the AI builds, renamed: ai.ron no longer loads.
        doc.revert();
        let factory = doc
            .names(Table::Buildings)
            .iter()
            .position(|n| n == "factory");
        let factory = factory.expect("a factory");
        doc.buildings.buildings[factory].name = "works".into();
        assert!(doc.check().is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn new_names_are_unique() {
        let dir = copy("names");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let a = doc.add(Table::Weapons, None);
        let b = doc.add(Table::Weapons, Some(a));
        assert_eq!(doc.weapons.weapons[a].name, "new_weapon");
        assert_eq!(doc.weapons.weapons[b].name, "new_weapon_2");
        let c = doc.add(Table::Armours, None);
        assert_eq!(doc.weapons.armours[c], "new_armour");
        doc.remove(Table::Armours, c);
        doc.remove(Table::Armours, 99);
        assert!(!doc.weapons.armours.contains(&"new_armour".to_owned()));
        std::fs::remove_dir_all(dir).ok();
    }
}
