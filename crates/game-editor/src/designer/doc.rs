//! The data files being designed (X-17): `units.ron`, `buildings.ron`, `weapons.ron`,
//! `ai.ron` and `models.ron` as their serde types, with add, duplicate and delete, a check
//! through the same conversion the game loads them with, and saving that patches the files'
//! text ([`game_data::ron_edit`]) so their comments stay. References stay whole (X-18): a
//! rename carries through to everything naming the entry (a unit's model too), and an entry
//! still named cannot be deleted. A unit's model (X-19) comes and goes with the unit: a new
//! unit gets a copy of another's. No Bevy here.

use std::path::{Path, PathBuf};

use game_client::models::ModelRecipes;
use game_client::models::recipe::{self, MODELS_FILE, ModelsFile, RecipeError};
use game_core::Rules;
use game_data::ron_edit::PatchError;
use game_data::{
    AI_FILE, AiFile, BUILDINGS_FILE, BuildingDef, BuildingsFile, Decimal, UNITS_FILE, UnitDef,
    UnitsFile, WEAPONS_FILE, WeaponDef, WeaponsFile,
};

use super::doc_error::{CheckError, EditError, LoadError, SaveError};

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

    /// What one entry is called, for messages.
    pub(super) fn singular(self) -> &'static str {
        match self {
            Table::Units => "unit",
            Table::Buildings => "building",
            Table::Weapons => "weapon",
            Table::Armours => "armour",
        }
    }
}

/// The rule files, `ai.ron` and `models.ron`: as saved, as edited, and their text on disk.
#[derive(Debug)]
pub struct DataDoc {
    dir: PathBuf,
    pub units: UnitsFile,
    pub buildings: BuildingsFile,
    pub weapons: WeaponsFile,
    /// Only its building names change here, through renames.
    pub ai: AiFile,
    /// The unit models, matched to units by name.
    pub models: ModelsFile,
    saved: Saved,
    /// The files' text as last read or written, which saving patches.
    texts: [String; 5],
}

type Saved = (UnitsFile, BuildingsFile, WeaponsFile, AiFile, ModelsFile);

/// The files, in the order of `Saved` and `DataDoc::texts`.
const FILES: [&str; 5] = [
    UNITS_FILE,
    BUILDINGS_FILE,
    WEAPONS_FILE,
    AI_FILE,
    MODELS_FILE,
];

fn read(dir: &Path, file: &'static str) -> Result<String, LoadError> {
    std::fs::read_to_string(dir.join(file)).map_err(|error| LoadError::Read { file, error })
}

impl DataDoc {
    /// Reads the files in `dir`.
    ///
    /// # Errors
    /// A file that cannot be read or parsed.
    pub fn load(dir: &Path) -> Result<DataDoc, LoadError> {
        let texts = [
            read(dir, FILES[0])?,
            read(dir, FILES[1])?,
            read(dir, FILES[2])?,
            read(dir, FILES[3])?,
            read(dir, FILES[4])?,
        ];
        let units = game_data::parse_units(&texts[0]).map_err(LoadError::Data)?;
        let buildings = game_data::parse_buildings(&texts[1]).map_err(LoadError::Data)?;
        let weapons = game_data::parse_weapons(&texts[2]).map_err(LoadError::Data)?;
        let ai = game_data::parse_ai(&texts[3]).map_err(LoadError::Data)?;
        let models = recipe::parse_file(&texts[4]).map_err(LoadError::Models)?;
        Ok(DataDoc {
            dir: dir.to_owned(),
            saved: (
                units.clone(),
                buildings.clone(),
                weapons.clone(),
                ai.clone(),
                models.clone(),
            ),
            units,
            buildings,
            weapons,
            ai,
            models,
            texts,
        })
    }

    fn current(&self) -> Saved {
        (
            self.units.clone(),
            self.buildings.clone(),
            self.weapons.clone(),
            self.ai.clone(),
            self.models.clone(),
        )
    }

    /// Whether anything changed since the last save.
    pub fn dirty(&self) -> bool {
        (
            &self.units,
            &self.buildings,
            &self.weapons,
            &self.ai,
            &self.models,
        ) != (
            &self.saved.0,
            &self.saved.1,
            &self.saved.2,
            &self.saved.3,
            &self.saved.4,
        )
    }

    /// Whether the files as edited would load in the game: the rules (as the game converts
    /// them), `ai.ron` against them, and the models.
    ///
    /// # Errors
    /// What the game would refuse, naming the entry.
    pub fn check(&self) -> Result<Rules, CheckError> {
        let rules = game_data::to_rules(&self.units, &self.buildings, &self.weapons)
            .map_err(CheckError::Rules)?;
        game_data::to_ai(&self.ai, &rules).map_err(CheckError::Ai)?;
        self.recipes().map_err(CheckError::Models)?;
        Ok(rules)
    }

    /// The models as edited, checked as the game checks them.
    ///
    /// # Errors
    /// What is wrong, naming the model.
    pub fn recipes(&self) -> Result<ModelRecipes, RecipeError> {
        ModelRecipes::new(self.models.clone())
    }

    /// The index in [`DataDoc::models`] of the model drawn for the unit type `unit`.
    pub fn model_of(&self, unit: &str) -> Option<usize> {
        self.models.models.iter().position(|m| m.name == unit)
    }

    /// Gives the unit type `unit` a copy of model `from` (if it has none yet). Returns the
    /// new model's index.
    pub fn copy_model(&mut self, unit: &str, from: usize) -> Option<usize> {
        if self.model_of(unit).is_some() {
            return None;
        }
        let mut model = self.models.models.get(from)?.clone();
        model.name = unit.to_owned();
        self.models.models.push(model);
        Some(self.models.models.len() - 1)
    }

    /// Writes the changed files, keeping their comments. Refused while [`DataDoc::check`]
    /// fails.
    ///
    /// # Errors
    /// Why not: the check, or a file that cannot be patched or written.
    pub fn save(&mut self) -> Result<(), SaveError> {
        self.check()?;
        let patched = [
            patch_if(&self.texts[0], &self.saved.0, &self.units),
            patch_if(&self.texts[1], &self.saved.1, &self.buildings),
            patch_if(&self.texts[2], &self.saved.2, &self.weapons),
            patch_if(&self.texts[3], &self.saved.3, &self.ai),
            patch_if(&self.texts[4], &self.saved.4, &self.models),
        ];
        // Every file is patched before any is written: a failed patch leaves them all as
        // they were.
        let patched = (FILES.into_iter().zip(patched))
            .map(|(file, text)| text.map_err(|error| SaveError::Patch { file, error }))
            .collect::<Result<Vec<_>, _>>()?;
        for ((file, text), slot) in FILES.into_iter().zip(patched).zip(&mut self.texts) {
            if let Some(text) = text {
                std::fs::write(self.dir.join(file), &text)
                    .map_err(|error| SaveError::Write { file, error })?;
                *slot = text;
            }
        }
        self.saved = self.current();
        Ok(())
    }

    /// Back to the last save.
    pub fn revert(&mut self) {
        (
            self.units,
            self.buildings,
            self.weapons,
            self.ai,
            self.models,
        ) = self.saved.clone();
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
    /// blank one. Returns its index. A new unit also gets a copy of the model of the unit it
    /// copies (a blank one: of the first model, which it would be drawn with anyway).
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
                let model = self.model_of(&unit.name).unwrap_or(0);
                self.copy_model(&name, model);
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

    /// Removes entry `i` of `table` (nothing if there is none). An armour takes its entries in
    /// the weapons' `versus` with it, a unit its model.
    ///
    /// # Errors
    /// The entry is still named somewhere ([`DataDoc::uses`]): where.
    pub fn remove(&mut self, table: Table, i: usize) -> Result<(), EditError> {
        let Some(name) = self.names(table).get(i).cloned() else {
            return Ok(());
        };
        let uses = self.uses(table, &name);
        if !uses.is_empty() {
            return Err(EditError::InUse { name, uses });
        }
        match table {
            Table::Units => {
                self.units.units.remove(i);
                if let Some(m) = self.model_of(&name)
                    && self.models.models.len() > 1
                {
                    self.models.models.remove(m);
                }
            }
            Table::Buildings => drop(self.buildings.buildings.remove(i)),
            Table::Weapons => drop(self.weapons.weapons.remove(i)),
            Table::Armours => {
                self.weapons.armours.remove(i);
                for weapon in &mut self.weapons.weapons {
                    weapon.versus.remove(&name);
                }
            }
        }
        Ok(())
    }

    /// Where the entry `name` of `table` is named by other entries, for messages:
    /// "unit `tank` (weapon)". A weapon's `versus` is part of its armour, not a use.
    pub fn uses(&self, table: Table, name: &str) -> Vec<String> {
        let mut uses = Vec::new();
        let units = self.units.units.iter().map(|u| {
            let fields = (
                &u.armour,
                u.weapon.as_ref(),
                u.build.as_ref().map(|b| &b.at),
            );
            (format!("unit `{}`", u.name), fields)
        });
        let buildings = self.buildings.buildings.iter().map(|b| {
            let fields = (
                &b.armour,
                b.weapon.as_ref(),
                b.build.as_ref().map(|b| &b.at),
            );
            (format!("building `{}`", b.name), fields)
        });
        for (who, (armour, weapon, at)) in units.chain(buildings) {
            let field = match table {
                Table::Armours => (armour == name).then_some("armour"),
                Table::Weapons => (weapon.is_some_and(|w| w == name)).then_some("weapon"),
                Table::Buildings => (at.is_some_and(|a| a == name)).then_some("made at"),
                Table::Units => None,
            };
            if let Some(field) = field {
                uses.push(format!("{who} ({field})"));
            }
        }
        if table == Table::Buildings && self.ai.build_order.iter().any(|b| b == name) {
            uses.push(format!("the AI's build order (`{AI_FILE}`)"));
        }
        uses
    }

    /// Renames entry `i` of `table` to `to`, and everything that names it: units' and
    /// buildings' armour, weapon and made-at, weapons' `versus`, the AI's build order, and a
    /// unit's model (unless another model already has the new name: the unit is then drawn
    /// with that one).
    ///
    /// # Errors
    /// `to` is empty or already names another entry of `table`.
    pub fn rename(&mut self, table: Table, i: usize, to: &str) -> Result<(), EditError> {
        let to = to.trim();
        let names = self.names(table);
        let Some(from) = names.get(i).cloned() else {
            return Ok(());
        };
        if to == from {
            return Ok(());
        }
        if to.is_empty() {
            return Err(EditError::NoName(table));
        }
        if names.iter().any(|n| n == to) {
            return Err(EditError::NameTaken {
                table,
                name: to.to_owned(),
            });
        }
        let to = to.to_owned();
        let carry = |name: &mut String| {
            if *name == from {
                name.clone_from(&to);
            }
        };
        match table {
            Table::Units => {
                self.units.units[i].name.clone_from(&to);
                if self.model_of(&to).is_none()
                    && let Some(m) = self.model_of(&from)
                {
                    self.models.models[m].name = to;
                }
            }
            Table::Buildings => {
                self.buildings.buildings[i].name.clone_from(&to);
                let ats = (self.units.units.iter_mut().filter_map(|u| u.build.as_mut())).chain(
                    self.buildings
                        .buildings
                        .iter_mut()
                        .filter_map(|b| b.build.as_mut()),
                );
                ats.for_each(|b| carry(&mut b.at));
                self.ai.build_order.iter_mut().for_each(carry);
            }
            Table::Weapons => {
                self.weapons.weapons[i].name.clone_from(&to);
                let weapons = (self
                    .units
                    .units
                    .iter_mut()
                    .filter_map(|u| u.weapon.as_mut()))
                .chain(
                    self.buildings
                        .buildings
                        .iter_mut()
                        .filter_map(|b| b.weapon.as_mut()),
                );
                weapons.for_each(carry);
            }
            Table::Armours => {
                self.weapons.armours[i].clone_from(&to);
                let armours = (self.units.units.iter_mut().map(|u| &mut u.armour))
                    .chain(self.buildings.buildings.iter_mut().map(|b| &mut b.armour));
                armours.for_each(carry);
                for weapon in &mut self.weapons.weapons {
                    if let Some(pct) = weapon.versus.remove(&from) {
                        weapon.versus.insert(to.clone(), pct);
                    }
                }
            }
        }
        Ok(())
    }

    /// The entry of `table` a failed check is about: the first name in backticks in its
    /// message that names one.
    pub fn entry_in(&self, why: &CheckError, table: Table) -> Option<usize> {
        let names = self.names(table);
        why.to_string()
            .split('`')
            .skip(1)
            .step_by(2)
            .find_map(|quoted| names.iter().position(|n| n == quoted))
    }
}

/// The patched text of a file whose value went from `saved` to `value`; `None` if unchanged.
fn patch_if<T>(text: &str, saved: &T, value: &T) -> Result<Option<String>, PatchError>
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq,
{
    if saved == value {
        return Ok(None);
    }
    game_data::ron_edit::patch(text, value).map(Some)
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
        for file in [
            UNITS_FILE,
            BUILDINGS_FILE,
            WEAPONS_FILE,
            AI_FILE,
            MODELS_FILE,
        ] {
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
        assert!(matches!(doc.save(), Err(SaveError::Check(_))));
        let on_disk = DataDoc::load(&dir).expect("loads");
        assert!(!on_disk.names(Table::Units).contains(&"new_unit".to_owned()));

        doc.revert();
        assert!(!doc.dirty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn what_is_still_named_cannot_be_deleted() {
        let dir = copy("remove");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let index = |doc: &DataDoc, table, name: &str| {
            let names = doc.names(table);
            names.iter().position(|n| n == name).expect(name)
        };
        let cannon = index(&doc, Table::Weapons, "cannon");
        let why = doc
            .remove(Table::Weapons, cannon)
            .expect_err("the tank fires it");
        let used_by = |why: &EditError, user: &str| matches!(why, EditError::InUse { uses, .. } if uses.iter().any(|u| u.contains(user)));
        assert!(used_by(&why, "unit `tank` (weapon)"), "{why}");
        assert!(doc.names(Table::Weapons).contains(&"cannon".to_owned()));
        assert!(!doc.dirty());

        let factory = index(&doc, Table::Buildings, "factory");
        let why = doc
            .remove(Table::Buildings, factory)
            .expect_err("tanks are made there");
        assert!(used_by(&why, "unit `tank` (made at)"), "{why}");
        assert!(used_by(&why, "build order"), "{why}");

        // Unused once nothing names it: a new weapon, and an armour (with its versus entries).
        let spare = doc.add(Table::Weapons, Some(cannon));
        doc.remove(Table::Weapons, spare).expect("unused");
        let armour = doc.add(Table::Armours, None);
        doc.weapons.weapons[cannon]
            .versus
            .insert("new_armour".into(), 50);
        doc.remove(Table::Armours, armour).expect("only in versus");
        assert!(
            !doc.weapons.weapons[cannon]
                .versus
                .contains_key("new_armour")
        );
        assert!(!doc.dirty());
        assert_eq!(doc.uses(Table::Units, "tank"), Vec::<String>::new());

        // A name changed by hand, not by a rename, still fails the check.
        doc.buildings.buildings[factory].name = "works".into();
        assert!(doc.check().is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_rename_carries_through_and_saves() {
        let dir = copy("rename");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let index = |doc: &DataDoc, table, name: &str| {
            let names = doc.names(table);
            names.iter().position(|n| n == name).expect(name)
        };
        let tank = index(&doc, Table::Units, "tank");
        let weapon = doc.units.units[tank].weapon.clone().expect("armed");
        let armour = doc.units.units[tank].armour.clone();
        let at = doc.units.units[tank]
            .build
            .as_ref()
            .expect("built")
            .at
            .clone();

        let w = index(&doc, Table::Weapons, &weapon);
        doc.rename(Table::Weapons, w, "long_gun")
            .expect("free name");
        let a = index(&doc, Table::Armours, &armour);
        doc.rename(Table::Armours, a, " plate ").expect("free name");
        let b = index(&doc, Table::Buildings, &at);
        doc.rename(Table::Buildings, b, "works").expect("free name");
        doc.rename(Table::Units, tank, "battle_tank")
            .expect("free name");

        let unit = &doc.units.units[tank];
        assert_eq!(unit.weapon.as_deref(), Some("long_gun"));
        assert_eq!(unit.armour, "plate");
        assert_eq!(unit.build.as_ref().expect("built").at, "works");
        assert!(doc.ai.build_order.contains(&"works".to_owned()));
        assert!(!doc.ai.build_order.contains(&at));
        let versus = doc.weapons.weapons.iter().flat_map(|w| w.versus.keys());
        assert!(versus.clone().any(|k| k == "plate"));
        assert!(versus.clone().all(|k| *k != armour));
        doc.check().expect("still valid");

        // Taken or empty names are refused and change nothing.
        let harvester = index(&doc, Table::Units, "harvester");
        assert_eq!(
            doc.rename(Table::Units, harvester, "battle_tank"),
            Err(EditError::NameTaken {
                table: Table::Units,
                name: "battle_tank".into()
            })
        );
        assert_eq!(
            doc.rename(Table::Units, harvester, "  "),
            Err(EditError::NoName(Table::Units))
        );
        assert_eq!(doc.units.units[harvester].name, "harvester");

        doc.save().expect("saves");
        let again = DataDoc::load(&dir).expect("loads again");
        assert_eq!(again.units, doc.units);
        assert_eq!(again.ai, doc.ai);
        again.check().expect("valid on disk");
        // ai.ron keeps its comments; the unit's model follows its new name.
        let ai = std::fs::read_to_string(dir.join(AI_FILE)).expect("readable");
        assert!(ai.starts_with("// How computer players play."), "{ai}");
        let models = std::fs::read_to_string(dir.join(MODELS_FILE)).expect("readable");
        assert!(models.contains("name: \"battle_tank\""));
        assert!(!models.contains("name: \"tank\""));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_new_unit_gets_a_copy_of_a_model_and_a_deleted_one_takes_it_along() {
        let dir = copy("model");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let harvester = doc
            .names(Table::Units)
            .iter()
            .position(|n| n == "harvester");
        let i = doc.add(Table::Units, harvester);
        let copied = doc.model_of("harvester_2").expect("a model of its own");
        let original = doc.model_of("harvester").expect("shipped");
        assert_eq!(
            doc.models.models[copied].parts,
            doc.models.models[original].parts
        );
        // A blank unit starts from the first model.
        let blank = doc.add(Table::Units, None);
        let m = doc.model_of("new_unit").expect("a model");
        assert_eq!(doc.models.models[m].parts, doc.models.models[0].parts);
        doc.remove(Table::Units, blank).expect("unused");
        assert_eq!(doc.model_of("new_unit"), None);

        doc.models.models[copied].ring = 0.9;
        doc.check().expect("valid");
        doc.save().expect("saves");
        let again = DataDoc::load(&dir).expect("loads again");
        assert_eq!(again.models, doc.models);
        assert_eq!(again.units.units[i].name, "harvester_2");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_model_value_changed_and_saved_changes_one_line() {
        let dir = copy("slider");
        let before = std::fs::read_to_string(dir.join(MODELS_FILE)).expect("readable");
        let mut doc = DataDoc::load(&dir).expect("loads");
        let tank = doc.model_of("tank").expect("shipped");
        // The barrel, made longer, as its slider would.
        let barrel = &mut doc.models.models[tank].parts[1].shapes[5];
        let recipe::Form::Cylinder { height, .. } = &mut barrel.form else {
            panic!("the barrel is a cylinder: {barrel:?}");
        };
        *height = 0.52;
        assert!(doc.dirty());
        doc.save().expect("saves");
        let after = std::fs::read_to_string(dir.join(MODELS_FILE)).expect("readable");
        let changed: Vec<_> = (before.lines().zip(after.lines()))
            .filter(|(a, b)| a != b)
            .collect();
        assert_eq!(before.lines().count(), after.lines().count());
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert_eq!(
            changed[0].1.replace("0.52", "0.46"),
            changed[0].0,
            "{changed:?}"
        );
        // The other files are untouched.
        assert!(!doc.dirty());

        // An invalid model fails the check, naming it.
        doc.models.models[tank].ring = 0.0;
        let why = doc.check().expect_err("no ring");
        assert!(
            matches!(&why, CheckError::Models(RecipeError::Invalid { model, .. }) if model == "tank"),
            "{why}"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn revert_forgets_renames() {
        let dir = copy("revert");
        let before = std::fs::read_to_string(dir.join(MODELS_FILE)).expect("readable");
        let mut doc = DataDoc::load(&dir).expect("loads");
        doc.rename(Table::Units, 0, "renamed").expect("free name");
        doc.revert();
        assert!(!doc.dirty());
        // A later save of something else leaves the models alone.
        doc.units.units[0].health += 1;
        doc.save().expect("saves");
        let after = std::fs::read_to_string(dir.join(MODELS_FILE)).expect("readable");
        assert_eq!(before, after);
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
        doc.remove(Table::Armours, c).expect("unused");
        doc.remove(Table::Armours, 99).expect("nothing to remove");
        assert!(!doc.weapons.armours.contains(&"new_armour".to_owned()));
        std::fs::remove_dir_all(dir).ok();
    }
}
