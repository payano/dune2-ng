//! The base levels of `buildings.ron` (#30) as the designer edits them: a level is added on
//! top or the top one removed, so the levels stay numbered 1, 2, 3, ... and nothing made is
//! left needing a level that is gone.

use game_data::{BaseLevelsDef, Decimal, LevelUpgradeDef};

use super::DataDoc;

/// Credits the first upgrade costs when the designer adds one to a file without levels.
const FIRST_UPGRADE_COST: u32 = 1000;
/// Seconds at 1x game speed the first upgrade takes when the designer adds one.
const FIRST_UPGRADE_TIME: i64 = 30;

impl DataDoc {
    /// The highest base level the buildings file lets a player reach: 1 without upgrades.
    pub fn top_base_level(&self) -> u8 {
        let upgrades = (self.buildings.base_levels.as_ref()).map_or(0, |l| l.upgrades.len());
        u8::try_from(upgrades + 1).unwrap_or(u8::MAX)
    }

    /// Adds the upgrade to the level above the top one: a copy of the top upgrade, or, for the
    /// first, one made at the first building that is no wall. Nothing past level 255.
    pub fn add_base_level(&mut self) {
        if self.top_base_level() == u8::MAX {
            return;
        }
        match &mut self.buildings.base_levels {
            Some(levels) => {
                let top = (levels.upgrades.last().cloned()).unwrap_or_else(first_upgrade);
                levels.upgrades.push(top);
            }
            None => {
                let at = (self.buildings.buildings.iter())
                    .find(|b| !b.wall)
                    .map(|b| b.name.clone())
                    .unwrap_or_default();
                self.buildings.base_levels = Some(BaseLevelsDef {
                    at,
                    upgrades: vec![first_upgrade()],
                });
            }
        }
    }

    /// Removes the upgrade to the top level; without upgrades left, the base levels go. Units
    /// and buildings that needed the removed level need the new top one. Returns their names.
    pub fn remove_top_base_level(&mut self) -> Vec<String> {
        let Some(levels) = &mut self.buildings.base_levels else {
            return Vec::new();
        };
        levels.upgrades.pop();
        if levels.upgrades.is_empty() {
            self.buildings.base_levels = None;
        }
        let top = self.top_base_level();
        let units = (self.units.units.iter_mut()).map(|u| (&u.name, u.build.as_mut()));
        let buildings = (self.buildings.buildings.iter_mut()).map(|b| (&b.name, b.build.as_mut()));
        let mut lowered = Vec::new();
        for (name, build) in units.chain(buildings) {
            if let Some(build) = build
                && build.needs_base > top
            {
                build.needs_base = top;
                lowered.push(name.clone());
            }
        }
        lowered
    }
}

fn first_upgrade() -> LevelUpgradeDef {
    LevelUpgradeDef {
        cost: FIRST_UPGRADE_COST,
        time: Decimal::new(FIRST_UPGRADE_TIME, 0),
        needs: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::designer::doc::Table;
    use crate::designer::doc::tests::copy;
    use game_core::BaseLevel;

    #[test]
    fn levels_are_added_on_top_and_removed_from_it() {
        let dir = copy("levels");
        let mut doc = DataDoc::load(&dir).expect("loads");
        assert_eq!(doc.top_base_level(), 3, "as shipped");
        let artillery = doc
            .names(Table::Units)
            .iter()
            .position(|n| n == "artillery");
        let needs = |doc: &DataDoc| {
            let unit = &doc.units.units[artillery.expect("shipped")];
            unit.build.as_ref().expect("made").needs_base
        };
        assert_eq!(needs(&doc), 3);

        doc.add_base_level();
        let levels = doc.buildings.base_levels.as_ref().expect("shipped");
        assert_eq!(doc.top_base_level(), 4);
        assert_eq!(
            levels.upgrades[2], levels.upgrades[1],
            "a copy of the top one"
        );
        doc.check().expect("valid");

        assert!(
            doc.remove_top_base_level().is_empty(),
            "nothing needed level 4"
        );
        assert_eq!(doc.remove_top_base_level(), ["artillery"]);
        assert_eq!((doc.top_base_level(), needs(&doc)), (2, 2));
        doc.check().expect("still valid");
        doc.remove_top_base_level();
        assert_eq!(doc.buildings.base_levels, None);
        assert_eq!(needs(&doc), BaseLevel::FIRST.0);
        assert!(doc.units.units.iter().all(|u| {
            u.build
                .as_ref()
                .is_none_or(|b| b.needs_base == BaseLevel::FIRST.0)
        }));
        doc.check().expect("valid without levels");
        assert!(doc.remove_top_base_level().is_empty(), "none left");

        // The first new level is made at the first building that is no wall.
        doc.add_base_level();
        let levels = doc.buildings.base_levels.as_ref().expect("added");
        assert_eq!(levels.at, doc.buildings.buildings[0].name);
        assert_eq!(levels.upgrades, [first_upgrade()]);
        doc.save().expect("saves");
        let again = DataDoc::load(&dir).expect("loads again");
        assert_eq!((again.units, again.buildings), (doc.units, doc.buildings));
        std::fs::remove_dir_all(dir).ok();
    }
}
