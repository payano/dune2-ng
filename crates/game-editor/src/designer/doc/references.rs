//! References between the designer's entries stay whole (X-18): where an entry is named
//! ([`DataDoc::uses`], which keeps a named entry from being deleted), and a rename that
//! carries through to everything naming it ([`DataDoc::rename`]).

use std::collections::BTreeMap;

use game_data::AI_FILE;

use super::error::EditError;
use super::{DataDoc, Table};

impl DataDoc {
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
        if table == Table::Buildings {
            uses.extend(self.level_uses(name));
        }
        if table == Table::Buildings
            && (self.ai.iter())
                .flat_map(|ai| ai.build_order.iter().chain(&ai.expand_order))
                .any(|b| b == name)
        {
            uses.push(format!("the AI's build order (`{AI_FILE}`)"));
        }
        uses
    }

    /// Where the base levels name the building `name`: where they are made, and the upgrades
    /// that need it.
    fn level_uses(&self, name: &str) -> Vec<String> {
        let Some(levels) = &self.buildings.base_levels else {
            return Vec::new();
        };
        let at = (levels.at == name).then(|| "the base levels (made at)".to_owned());
        let needs = (levels.upgrades.iter().zip(2..))
            .filter(|(u, _)| u.needs.iter().any(|n| n == name))
            .map(|(_, level)| format!("the upgrade to base level {level} (needs)"));
        at.into_iter().chain(needs).collect()
    }

    /// Renames entry `i` of `table` to `to`, and everything that names it: units' and
    /// buildings' armour, weapon and made-at, weapons' and the storm's `versus`, the base
    /// levels' made-at and needs, the AI's build order, and a unit's model (unless another model already has the new name: the unit is then drawn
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
        self.carry_rename(table, i, &from, to);
        Ok(())
    }

    /// The damage percentages by armour name: each weapon's `versus`, then the storm's.
    pub(super) fn versus_tables(&mut self) -> impl Iterator<Item = &mut BTreeMap<String, u32>> {
        let weapons = self.weapons.weapons.iter_mut().map(|w| &mut w.versus);
        weapons.chain(self.weapons.storm.as_mut().map(|s| &mut s.versus))
    }

    /// Renames entry `i` of `table`, named `from`, to `to`, and everything naming it.
    fn carry_rename(&mut self, table: Table, i: usize, from: &str, to: &str) {
        let carry = |name: &mut String| {
            if name == from {
                *name = to.to_owned();
            }
        };
        match table {
            Table::Units => {
                self.units.units[i].name = to.to_owned();
                if self.model_of(to).is_none()
                    && let Some(m) = self.model_of(from)
                {
                    self.models.models[m].name = to.to_owned();
                }
            }
            Table::Buildings => {
                self.buildings.buildings[i].name = to.to_owned();
                let ats = (self.units.units.iter_mut().filter_map(|u| u.build.as_mut()))
                    .chain((self.buildings.buildings.iter_mut()).filter_map(|b| b.build.as_mut()));
                ats.for_each(|b| carry(&mut b.at));
                if let Some(levels) = &mut self.buildings.base_levels {
                    carry(&mut levels.at);
                    (levels.upgrades.iter_mut())
                        .flat_map(|u| &mut u.needs)
                        .for_each(carry);
                }
                (self.ai.iter_mut())
                    .flat_map(|ai| ai.build_order.iter_mut().chain(&mut ai.expand_order))
                    .for_each(carry);
            }
            Table::Weapons => {
                self.weapons.weapons[i].name = to.to_owned();
                let weapons = (self
                    .units
                    .units
                    .iter_mut()
                    .filter_map(|u| u.weapon.as_mut()))
                .chain((self.buildings.buildings.iter_mut()).filter_map(|b| b.weapon.as_mut()));
                weapons.for_each(carry);
            }
            Table::Armours => {
                self.weapons.armours[i] = to.to_owned();
                let armours = (self.units.units.iter_mut().map(|u| &mut u.armour))
                    .chain(self.buildings.buildings.iter_mut().map(|b| &mut b.armour));
                armours.for_each(carry);
                for versus in self.versus_tables() {
                    if let Some(pct) = versus.remove(from) {
                        versus.insert(to.to_owned(), pct);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::designer::doc::tests::copy;
    use game_client::models::recipe::MODELS_FILE;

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
        assert!(used_by(&why, "upgrade to base level 3 (needs)"), "{why}");
        let yard = index(&doc, Table::Buildings, "construction_yard");
        let why = doc
            .remove(Table::Buildings, yard)
            .expect_err("it makes the upgrades");
        assert!(used_by(&why, "the base levels (made at)"), "{why}");

        // Unused once nothing names it: a new weapon, and an armour (with its versus entries).
        let spare = doc.add(Table::Weapons, Some(cannon));
        doc.remove(Table::Weapons, spare).expect("unused");
        let armour = doc.add(Table::Armours, None);
        doc.weapons.weapons[cannon]
            .versus
            .insert("new_armour".into(), 50);
        fn storm(doc: &mut DataDoc) -> &mut BTreeMap<String, u32> {
            &mut doc.weapons.storm.as_mut().expect("shipped").versus
        }
        storm(&mut doc).insert("new_armour".into(), 70);
        doc.remove(Table::Armours, armour).expect("only in versus");
        assert!(
            !doc.weapons.weapons[cannon]
                .versus
                .contains_key("new_armour")
        );
        assert!(!storm(&mut doc).contains_key("new_armour"));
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
        let yard = index(&doc, Table::Buildings, "construction_yard");
        doc.rename(Table::Buildings, yard, "yard")
            .expect("free name");
        doc.rename(Table::Units, tank, "battle_tank")
            .expect("free name");

        let unit = &doc.units.units[tank];
        assert_eq!(unit.weapon.as_deref(), Some("long_gun"));
        assert_eq!(unit.armour, "plate");
        assert_eq!(unit.build.as_ref().expect("built").at, "works");
        for ai in doc.ai.iter() {
            assert!(ai.build_order.contains(&"works".to_owned()));
            assert!(!ai.build_order.contains(&at));
            assert!(!ai.expand_order.contains(&at));
        }
        assert!(doc.ai.hard.expand_order.contains(&"works".to_owned()));
        let levels = doc.buildings.base_levels.as_ref().expect("shipped");
        assert_eq!(levels.at, "yard");
        assert!((levels.upgrades.iter()).all(|u| u.needs.contains(&"works".to_owned())));
        assert!((levels.upgrades.iter()).all(|u| !u.needs.contains(&at)));
        let versus = doc.weapons.weapons.iter().flat_map(|w| w.versus.keys());
        assert!(versus.clone().any(|k| k == "plate"));
        assert!(versus.clone().all(|k| *k != armour));
        let storm = &doc.weapons.storm.as_ref().expect("shipped").versus;
        assert!(storm.contains_key("plate") && !storm.contains_key(&armour));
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
        assert_eq!(again.buildings, doc.buildings);
        again.check().expect("valid on disk");
        // ai.ron keeps its comments; the unit's model follows its new name.
        let ai = std::fs::read_to_string(dir.join(AI_FILE)).expect("readable");
        assert!(ai.starts_with("// How computer players play."), "{ai}");
        let models = std::fs::read_to_string(dir.join(MODELS_FILE)).expect("readable");
        assert!(models.contains("name: \"battle_tank\""));
        assert!(!models.contains("name: \"tank\""));
        std::fs::remove_dir_all(dir).ok();
    }
}
