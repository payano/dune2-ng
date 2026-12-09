//! How sim players and unit types are drawn: a team colour per player and a model per unit type.

use bevy::prelude::*;
use game_core::{PlayerId, Rules, UnitKind};

use super::{ModelKind, ModelRecipes, TeamColour};

/// How sim players and unit types are drawn. Purely client-side: the sim knows owners and
/// kinds, this maps them to a team colour and a model.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct Roster {
    /// Model per unit kind, indexed by [`UnitKind`].
    models: Vec<ModelKind>,
}

impl Roster {
    /// The model for unit kinds the client has none for: the first recipe's.
    pub const DEFAULT_MODEL: ModelKind = ModelKind(0);

    /// Models for the unit types in `rules`, matched by name to the `recipes`.
    pub fn new(rules: &Rules, recipes: &ModelRecipes) -> Roster {
        let models = rules
            .units
            .iter()
            .map(|unit| {
                (recipes.recipes().iter())
                    .position(|recipe| recipe.name == unit.name)
                    .and_then(|i| u16::try_from(i).ok())
                    .map_or_else(
                        || {
                            warn!(
                                "no model for unit type `{}`, drawn as `{}`",
                                unit.name,
                                recipes.recipes()[0].name
                            );
                            Self::DEFAULT_MODEL
                        },
                        ModelKind,
                    )
            })
            .collect();
        Roster { models }
    }

    /// The model of a `kind` unit.
    pub fn model(&self, kind: UnitKind) -> ModelKind {
        self.models
            .get(usize::from(kind.0))
            .copied()
            .unwrap_or(Self::DEFAULT_MODEL)
    }

    /// The colour of `player`'s units and buildings: the palette in order, repeating.
    pub fn team(player: PlayerId) -> TeamColour {
        TeamColour::ALL[usize::from(player.0) % TeamColour::ALL.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_roster_maps_unit_types_to_models() {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let recipes = ModelRecipes::load_shipped().unwrap();
        let roster = Roster::new(&rules, &recipes);
        let index = |name: &str| {
            let i = recipes
                .recipes()
                .iter()
                .position(|r| r.name == name)
                .unwrap();
            ModelKind(u16::try_from(i).unwrap())
        };
        let tank = rules.unit_kind("tank").unwrap();
        let harvester = rules.unit_kind("harvester").unwrap();
        assert_eq!(roster.model(tank), index("tank"));
        assert_eq!(roster.model(harvester), index("harvester"));
        assert_eq!(roster.model(UnitKind(999)), Roster::DEFAULT_MODEL);
        assert_eq!(Roster::team(PlayerId(0)), TeamColour::Blue);
        assert_eq!(Roster::team(PlayerId(1)), TeamColour::Red);
        assert_eq!(Roster::team(PlayerId(4)), TeamColour::Blue);
    }
}
