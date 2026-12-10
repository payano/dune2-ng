//! Production orders by type name, as `--produce` gives them ([`produce_orders`]).

use game_core::{Command, Item, PlayerId, World};

/// Why [`produce_orders`] cannot queue a name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProduceError {
    /// No unit or building type has this name.
    Unknown(String),
    /// The type is not produced anywhere (the construction yard).
    NotProduced(String),
    /// The player has no building that makes the type.
    NoProducer { player: PlayerId, name: String },
}

impl std::fmt::Display for ProduceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProduceError::Unknown(name) => write!(f, "no unit or building type '{name}'"),
            ProduceError::NotProduced(name) => write!(f, "'{name}' is not produced"),
            ProduceError::NoProducer { player, name } => {
                write!(f, "player {} has nothing that makes '{name}'", player.0)
            }
        }
    }
}

impl std::error::Error for ProduceError {}

/// Orders that queue the types named in `names` for `player`, each at the player's
/// producer with the lowest id that makes it.
///
/// # Errors
/// The first name that is no unit or building type, or that no producer of `player` makes.
pub fn produce_orders(
    world: &World,
    player: PlayerId,
    names: &[String],
) -> Result<Vec<Command>, ProduceError> {
    let rules = world.rules();
    names
        .iter()
        .map(|name| {
            let item = rules
                .unit_kind(name)
                .map(Item::Unit)
                .or_else(|| rules.building_kind(name).map(Item::Building))
                .ok_or_else(|| ProduceError::Unknown(name.clone()))?;
            let made_at = rules
                .recipe(item)
                .ok_or_else(|| ProduceError::NotProduced(name.clone()))?
                .made_at;
            let producer = world
                .buildings()
                .iter()
                .find(|b| b.owner == player && b.kind == made_at)
                .ok_or_else(|| ProduceError::NoProducer {
                    player,
                    name: name.clone(),
                })?;
            Ok(Command::Queue {
                player,
                producer: producer.id,
                item,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start;
    use crate::test_support::rules;
    use game_core::BuildingKind;

    #[test]
    fn produce_orders_queue_at_the_players_producer() {
        let world = start(0, &rules()).world;
        let rules = world.rules();
        let names = |list: &[&str]| list.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
        let orders = produce_orders(&world, PlayerId(0), &names(&["power_plant"])).unwrap();
        let yard = world
            .buildings()
            .iter()
            .find(|b| b.owner == PlayerId(0) && b.kind == BuildingKind(0))
            .unwrap();
        assert_eq!(
            orders,
            [Command::Queue {
                player: PlayerId(0),
                producer: yard.id,
                item: Item::Building(rules.building_kind("power_plant").unwrap()),
            }]
        );
        // No factory at the start; the yard itself is not produced; unknown names.
        for bad in ["tank", "construction_yard", "nope"] {
            let error = produce_orders(&world, PlayerId(0), &names(&[bad]))
                .unwrap_err()
                .to_string();
            assert!(error.contains(bad), "{error}");
        }
    }
}
