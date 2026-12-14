//! Checking new rule tables against a running world's ([`Rules::check_change`]).

use alloc::string::String;
use core::fmt;

use super::{Recipe, Rules, RulesError};

/// Why new rules cannot replace the rules of a running world ([`Rules::check_change`]).
///
/// A world holds units, buildings and shots of the old types, so the new tables keep every
/// type the world can hold, and keep what the world built around each one: footprints (the
/// map is blocked under buildings), harvesters (their loads and jobs), arms (their aims and
/// orders), refineries and walls, and what is made where (production queues).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RulesChangeError {
    /// The new rules fail [`Rules::validate`].
    Invalid(RulesError),
    /// The unit or building types differ in names or order, or weapon or armour types were
    /// removed, renamed or reordered (new ones may be added at the end). Names the table.
    Types(&'static str),
    /// A building type's footprint changed.
    Footprint(String),
    /// A unit type became or stopped being a harvester.
    Harvester(String),
    /// A unit or building type became armed or unarmed.
    Armed(String),
    /// A building type became or stopped being a refinery or a wall.
    Role(String),
    /// A type's recipe was added or removed, or is now made at another building.
    MadeAt(String),
    /// The base levels were added or removed, changed in number, or are now made at another
    /// building (players hold levels and queue upgrades by number).
    BaseLevels,
}

impl fmt::Display for RulesChangeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RulesChangeError::Invalid(error) => write!(f, "{error}"),
            RulesChangeError::Types(table) => write!(
                f,
                "the {table} types changed; a running game keeps its types (new weapons and \
                 armours may be added at the end)"
            ),
            RulesChangeError::Footprint(name) => {
                write!(f, "building `{name}`: a running game keeps its footprint")
            }
            RulesChangeError::Harvester(name) => write!(
                f,
                "unit `{name}`: a running game cannot make it a harvester or stop it being one"
            ),
            RulesChangeError::Armed(name) => {
                write!(f, "`{name}`: a running game cannot arm or disarm it")
            }
            RulesChangeError::Role(name) => write!(
                f,
                "building `{name}`: a running game keeps it a refinery or a wall, or neither"
            ),
            RulesChangeError::MadeAt(name) => write!(
                f,
                "`{name}`: a running game keeps whether and where it is made"
            ),
            RulesChangeError::BaseLevels => write!(
                f,
                "a running game keeps its number of base levels and where they are made"
            ),
        }
    }
}

impl core::error::Error for RulesChangeError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            RulesChangeError::Invalid(error) => Some(error),
            RulesChangeError::Types(_)
            | RulesChangeError::Footprint(_)
            | RulesChangeError::Harvester(_)
            | RulesChangeError::Armed(_)
            | RulesChangeError::Role(_)
            | RulesChangeError::MadeAt(_)
            | RulesChangeError::BaseLevels => None,
        }
    }
}

impl Rules {
    /// Whether `new` can replace these rules in a running world ([`Command::SetRules`]):
    /// valid, and keeping every type and what a world builds around it (see
    /// [`RulesChangeError`]). Everything else may change: speeds, health, costs, times,
    /// power, sight, damage, ranges, the base levels things need and the upgrades' needs, and
    /// the global values.
    ///
    /// [`Command::SetRules`]: crate::Command::SetRules
    ///
    /// # Errors
    /// The first difference found, units first, then buildings.
    pub fn check_change(&self, new: &Rules) -> Result<(), RulesChangeError> {
        new.validate().map_err(RulesChangeError::Invalid)?;
        if !self
            .units
            .iter()
            .map(|u| &u.name)
            .eq(new.units.iter().map(|u| &u.name))
        {
            return Err(RulesChangeError::Types("unit"));
        }
        if !(self.buildings.iter().map(|b| &b.name)).eq(new.buildings.iter().map(|b| &b.name)) {
            return Err(RulesChangeError::Types("building"));
        }
        // Weapons and armours only referred to by the new tables may be added at the end.
        let kept = self.weapons.len() <= new.weapons.len()
            && (self.weapons.iter().zip(&new.weapons)).all(|(a, b)| a.name == b.name);
        if !kept {
            return Err(RulesChangeError::Types("weapon"));
        }
        if !new.armours.starts_with(&self.armours) {
            return Err(RulesChangeError::Types("armour"));
        }
        let made_at = |r: &Option<Recipe>| r.map(|r| r.made_at);
        for (old, ty) in self.units.iter().zip(&new.units) {
            let name = || ty.name.clone();
            if old.harvester.is_some() != ty.harvester.is_some() {
                return Err(RulesChangeError::Harvester(name()));
            }
            if old.weapon.is_some() != ty.weapon.is_some() {
                return Err(RulesChangeError::Armed(name()));
            }
            if made_at(&old.recipe) != made_at(&ty.recipe) {
                return Err(RulesChangeError::MadeAt(name()));
            }
        }
        for (old, ty) in self.buildings.iter().zip(&new.buildings) {
            let name = || ty.name.clone();
            if (old.width, old.height) != (ty.width, ty.height) {
                return Err(RulesChangeError::Footprint(name()));
            }
            if old.weapon.is_some() != ty.weapon.is_some() {
                return Err(RulesChangeError::Armed(name()));
            }
            if (old.refinery, old.wall) != (ty.refinery, ty.wall) {
                return Err(RulesChangeError::Role(name()));
            }
            if made_at(&old.recipe) != made_at(&ty.recipe) {
                return Err(RulesChangeError::MadeAt(name()));
            }
        }
        let levels = |r: &Rules| r.base_levels.as_ref().map(|l| (l.at, l.upgrades.len()));
        if levels(self) != levels(new) {
            return Err(RulesChangeError::BaseLevels);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Fx;
    use crate::rules::tests::{WALL, rules, with_wall};
    use crate::rules::{BuildingKind, WeaponKind, WeaponType};
    use alloc::string::ToString;

    #[test]
    fn a_running_game_takes_new_values_but_keeps_its_types() {
        let old = rules();
        let mut tuned = old.clone();
        tuned.units[0].speed = Fx::ONE;
        tuned.units[0].health = 300;
        tuned.units[1]
            .harvester
            .as_mut()
            .expect("harvester")
            .capacity = 50;
        tuned.buildings[1].power = -40;
        tuned.weapons[0].damage = 99;
        tuned.build_distance = 4;
        tuned.armours.push("new".into());
        for w in &mut tuned.weapons {
            w.versus.push(100);
        }
        tuned.weapons.push(WeaponType {
            name: "new gun".into(),
            ..tuned.weapons[0].clone()
        });
        tuned.units[0].weapon = Some(WeaponKind(1));
        assert_eq!(old.check_change(&tuned), Ok(()));

        let refused = |change: fn(&mut Rules), want: RulesChangeError| {
            let mut new = old.clone();
            change(&mut new);
            assert_eq!(old.check_change(&new), Err(want));
        };
        let name = |n: &str| n.to_string();
        refused(
            |r| r.units[0].health = 0,
            RulesChangeError::Invalid(RulesError::BadHealth(name("unit"))),
        );
        refused(|r| r.units.swap(0, 1), RulesChangeError::Types("unit"));
        refused(
            |r| r.units[0].name = "tank".into(),
            RulesChangeError::Types("unit"),
        );
        refused(
            |r| {
                r.buildings.pop();
            },
            RulesChangeError::Types("building"),
        );
        refused(
            |r| r.weapons[0].name = "cannon".into(),
            RulesChangeError::Types("weapon"),
        );
        refused(|r| r.armours.swap(0, 1), RulesChangeError::Types("armour"));
        refused(
            |r| r.buildings[1].width = 3,
            RulesChangeError::Footprint(name("plant")),
        );
        refused(
            |r| r.units[1].harvester = None,
            RulesChangeError::Harvester(name("harvester")),
        );
        refused(
            |r| r.units[0].weapon = None,
            RulesChangeError::Armed(name("unit")),
        );
        refused(
            |r| r.buildings[0].weapon = Some(WeaponKind(0)),
            RulesChangeError::Armed(name("yard")),
        );
        refused(
            |r| r.buildings[1].refinery = false,
            RulesChangeError::Role(name("plant")),
        );
        refused(
            |r| r.buildings[2].recipe = None,
            RulesChangeError::MadeAt(name("post")),
        );
        refused(
            |r| r.units[0].recipe.as_mut().expect("made").made_at = BuildingKind(1),
            RulesChangeError::MadeAt(name("unit")),
        );
    }

    #[test]
    fn walls_and_removed_weapons_are_refused() {
        let old = with_wall();
        let mut new = old.clone();
        new.buildings[usize::from(WALL.0)].recipe = new.buildings[2].recipe;
        new.buildings[usize::from(WALL.0)].wall = false;
        assert_eq!(
            old.check_change(&new),
            Err(RulesChangeError::Role("wall".into()))
        );
        let old = rules();
        let mut new = old.clone();
        new.units[0].weapon = None;
        new.weapons.clear();
        assert_eq!(
            old.check_change(&new),
            Err(RulesChangeError::Types("weapon"))
        );
        assert_eq!(old.check_change(&old), Ok(()));
    }
}
