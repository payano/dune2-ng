//! The entries of the designer's lists: their names, new and duplicated entries, and
//! removing one (refused while it is still named: [`DataDoc::uses`]).

use game_data::{BuildingDef, Decimal, UnitDef, WeaponDef};

use super::error::{CheckError, EditError};
use super::{DataDoc, Table};

impl DataDoc {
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
    /// the weapons' and the storm's `versus` with it, a unit its model.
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
                for versus in self.versus_tables() {
                    versus.remove(&name);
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
        arc: None,
        versus: std::collections::BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::designer::doc::tests::copy;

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
