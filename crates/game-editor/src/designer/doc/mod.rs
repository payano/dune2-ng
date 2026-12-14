//! The data files being designed (X-17): `units.ron`, `buildings.ron`, `weapons.ron`,
//! `ai.ron` and `models.ron` as their serde types, with add, duplicate and delete, a check
//! through the same conversion the game loads them with, and saving that patches the files'
//! text ([`game_data::ron_edit`]) so their comments stay. References stay whole (X-18): a
//! rename carries through to everything naming the entry (a unit's model too), and an entry
//! still named cannot be deleted. Base levels (#30) are added on top and removed from the
//! top ([`DataDoc::add_base_level`]). A unit's model (X-19) comes and goes with the unit: a new
//! unit gets a copy of another's. No Bevy here.

mod entries;
pub mod error;
mod levels;
mod references;

use std::path::{Path, PathBuf};

use game_client::models::ModelRecipes;
use game_client::models::recipe::{self, MODELS_FILE, ModelsFile, RecipeError};
use game_core::Rules;
use game_data::ron_edit::PatchError;
use game_data::{
    AI_FILE, AiFile, BUILDINGS_FILE, BuildingsFile, UNITS_FILE, UnitsFile, WEAPONS_FILE,
    WeaponsFile,
};

use error::{CheckError, LoadError, SaveError};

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

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A copy of the shipped data files in a fresh directory.
    pub(super) fn copy(name: &str) -> PathBuf {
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
}
