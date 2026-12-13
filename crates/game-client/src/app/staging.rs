//! What a screenshot sets up before its first frame ([`Staging`], from the screenshot-only
//! command-line flags): changes to the starting world, scripted input and markers to show.
//!
//! Every name and tile a flag gives is checked here, against the rules and the map the game
//! starts on, and refused with an error naming the flag.

use std::fmt;

use bevy::prelude::*;
use game_core::{
    AiConfig, BuildingKind, Command, FxVec, PlaceError, PlayerId, Rules, UnitKind, World,
};
use game_setup::{PieceProblem, ProduceError};

use crate::args::Staging;
use crate::hud::pings::ShotPing;
use crate::input::orders::ShotOrders;
use crate::input::placement::ShotGhost;
use crate::input::selection::ShotSelect;
use crate::picking::ShotPick;
use crate::sim;
use crate::sim::LOCAL_PLAYER;
use crate::view::buildings::ShotConstruct;
use crate::view::wrecks::StartEvents;

/// Why a screenshot's staging cannot be applied; each names the flag at fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StagingError {
    /// `flag` names a building type the rules lack; `known` lists theirs.
    UnknownBuilding {
        flag: &'static str,
        name: String,
        known: Vec<String>,
    },
    /// `flag` names a unit type the rules lack; `known` lists theirs.
    UnknownUnit {
        flag: &'static str,
        name: String,
        known: Vec<String>,
    },
    /// `--place`: the building does not fit at `origin`.
    Place {
        name: String,
        origin: (i32, i32),
        error: PlaceError,
    },
    /// `--spawn`: the unit cannot stand at `at`.
    Spawn {
        name: String,
        at: (i32, i32),
        problem: PieceProblem,
    },
    /// `--produce`: a name nobody can queue.
    Produce(ProduceError),
    /// `--rally`: the local player has no producer to set it on.
    NoProducer,
}

impl fmt::Display for StagingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StagingError::UnknownBuilding { flag, name, known } => write!(
                f,
                "{flag}: no building type '{name}' (known: {})",
                known.join(", ")
            ),
            StagingError::UnknownUnit { flag, name, known } => write!(
                f,
                "{flag}: no unit type '{name}' (known: {})",
                known.join(", ")
            ),
            StagingError::Place {
                name,
                origin,
                error,
            } => write!(f, "--place {name} at {origin:?}: {error}"),
            StagingError::Spawn { name, at, problem } => {
                write!(f, "--spawn {name} at {at:?}: {problem}")
            }
            StagingError::Produce(error) => write!(f, "--produce: {error}"),
            StagingError::NoProducer => {
                write!(f, "--rally: player {} has no producer", LOCAL_PLAYER.0)
            }
        }
    }
}

impl std::error::Error for StagingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StagingError::Place { error, .. } => Some(error),
            StagingError::Spawn { problem, .. } => Some(problem),
            StagingError::Produce(error) => Some(error),
            StagingError::UnknownBuilding { .. }
            | StagingError::UnknownUnit { .. }
            | StagingError::NoProducer => None,
        }
    }
}

/// Applies `staging`: changes `world` (placed buildings, spawned units, production, the
/// rally point, `ticks` run with the `ai` players thinking by `ai`) and inserts what the app
/// shows or does on its first frame.
///
/// # Errors
/// A flag names a type the rules lack, or something it asks for cannot be done in `world`
/// (a building that does not fit, a unit off open ground, production nobody makes, a rally
/// point without a producer).
pub fn stage(
    app: &mut App,
    staging: &Staging,
    world: &mut World,
    ai: &AiConfig,
) -> Result<(), StagingError> {
    if let Some((x, y)) = staging.pick {
        app.insert_resource(ShotPick(Vec2::new(x, y)));
    }
    if let Some([x0, y0, x1, y1]) = staging.select {
        app.insert_resource(ShotSelect(Rect::new(x0, y0, x1, y1)));
    }
    if let Some((x, y)) = staging.ping {
        app.insert_resource(ShotPing(sim::tile_centre(x, y)));
    }
    if let Some(ghost) = &staging.ghost {
        app.insert_resource(ShotGhost {
            kind: building_kind(world.rules(), "--ghost", &ghost.name)?,
            origin: ghost.origin,
            to: ghost.to,
        });
    }
    if !staging.orders.is_empty() {
        let points = staging.orders.iter().map(|&(x, y)| sim::tile_centre(x, y));
        app.insert_resource(ShotOrders(points.collect()));
    }
    let placed = place(world, &staging.place)?;
    if let Some(percent) = staging.construct {
        app.insert_resource(ShotConstruct {
            buildings: placed,
            progress: f32::from(percent) / 100.0,
        });
    }
    spawn(world, &staging.spawn)?;
    if !staging.produce.is_empty() {
        produce(world, &staging.produce)?;
    }
    if let Some(tile) = staging.rally {
        rally(world, tile)?;
    }
    let events = run_ticks(world, staging.ticks.unwrap_or(0), &staging.ai, ai);
    app.insert_resource(StartEvents(events));
    Ok(())
}

/// `--place`: gives the local player each building, without the distance rule.
fn place(
    world: &mut World,
    buildings: &[(String, (i32, i32))],
) -> Result<Vec<game_core::BuildingId>, StagingError> {
    buildings
        .iter()
        .map(|(name, origin)| {
            let kind = building_kind(world.rules(), "--place", name)?;
            world
                .spawn_building(LOCAL_PLAYER, kind, *origin)
                .map_err(|error| StagingError::Place {
                    name: name.clone(),
                    origin: *origin,
                    error,
                })
        })
        .collect()
}

/// `--spawn`: adds each unit, on open ground only.
fn spawn(world: &mut World, units: &[(String, u8, (i32, i32))]) -> Result<(), StagingError> {
    for (name, player, at) in units {
        unit_kind(world.rules(), "--spawn", name)?;
        let piece = game_data::map_file::Placed::new(*player, name.as_str(), *at);
        let kind = game_setup::check_placed_unit(world, &piece).map_err(|problem| {
            StagingError::Spawn {
                name: name.clone(),
                at: *at,
                problem,
            }
        })?;
        world.spawn_unit(PlayerId(*player), kind, FxVec::tile_center(at.0, at.1));
    }
    Ok(())
}

/// `--produce`: queues each type at the local player's first producer that makes it.
fn produce(world: &mut World, names: &[String]) -> Result<(), StagingError> {
    let orders =
        game_setup::produce_orders(world, LOCAL_PLAYER, names).map_err(StagingError::Produce)?;
    for order in &orders {
        if let Command::Queue { producer, item, .. } = order
            && let Some(b) = world.building(*producer)
        {
            info!("--produce: {item:?} at {producer:?}, origin {:?}", b.origin);
        }
    }
    world.step(&orders);
    Ok(())
}

/// `--rally`: sets the rally point of the local player's first producer.
fn rally(world: &mut World, (x, y): (i32, i32)) -> Result<(), StagingError> {
    let rules = world.rules();
    let producer = world
        .buildings()
        .iter()
        .find(|b| b.owner == LOCAL_PLAYER && rules.is_producer(b.kind))
        .map(|b| b.id)
        .ok_or(StagingError::NoProducer)?;
    world.step(&[Command::SetRally {
        player: LOCAL_PLAYER,
        producer,
        rally: Some(FxVec::tile_center(x, y)),
    }]);
    Ok(())
}

/// `--ticks` with `--ai`: steps `world` `ticks` times, the `players` playing by `config`;
/// gives the events of those ticks, each with its tick.
fn run_ticks(
    world: &mut World,
    ticks: u64,
    players: &[u8],
    config: &AiConfig,
) -> Vec<(u64, game_core::Event)> {
    let mut ais: Vec<_> = players
        .iter()
        .map(|&p| game_core::Ai::new(PlayerId(p), config.clone()))
        .collect();
    let mut events = Vec::new();
    for _ in 0..ticks {
        let commands: Vec<_> = ais.iter_mut().flat_map(|a| a.think(world)).collect();
        world.step(&commands);
        let tick = world.tick() - 1;
        events.extend(world.events().iter().map(|e| (tick, e.clone())));
    }
    events
}

/// The building type `flag` names, or an error listing the known ones.
fn building_kind(
    rules: &Rules,
    flag: &'static str,
    name: &str,
) -> Result<BuildingKind, StagingError> {
    rules
        .building_kind(name)
        .ok_or_else(|| StagingError::UnknownBuilding {
            flag,
            name: name.to_owned(),
            known: rules.buildings.iter().map(|b| b.name.clone()).collect(),
        })
}

/// The unit type `flag` names, or an error listing the known ones.
fn unit_kind(rules: &Rules, flag: &'static str, name: &str) -> Result<UnitKind, StagingError> {
    rules
        .unit_kind(name)
        .ok_or_else(|| StagingError::UnknownUnit {
            flag,
            name: name.to_owned(),
            known: rules.units.iter().map(|u| u.name.clone()).collect(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::GhostSpec;

    fn world() -> World {
        game_setup::start(0, &game_data::load_shipped_rules().expect("shipped data")).world
    }

    fn stage_on(staging: &Staging, world: &mut World) -> Result<App, StagingError> {
        let mut app = App::new();
        let ai = game_data::load_shipped_ai(world.rules()).expect("shipped data");
        stage(&mut app, staging, world, &ai.hard).map(|()| app)
    }

    /// An open tile near the local player's yard.
    fn open_tile(world: &World) -> (i32, i32) {
        let yard = world.buildings()[0].origin;
        (0..20)
            .flat_map(|d| [(yard.0 + d, yard.1 + 4), (yard.0 - d, yard.1 + 4)])
            .find(|&(x, y)| {
                let map = world.map();
                map.is_passable(x, y) && !map.is_blocked(x, y)
            })
            .expect("open ground near the yard")
    }

    #[test]
    fn unknown_names_are_refused_with_the_known_ones() {
        let mut world = world();
        let ghost = Staging {
            ghost: Some(GhostSpec {
                name: "castle".into(),
                origin: (1, 1),
                to: None,
            }),
            ..Staging::default()
        };
        let error = stage_on(&ghost, &mut world).map(drop).expect_err("refused");
        let StagingError::UnknownBuilding { flag, name, known } = &error else {
            panic!("{error}");
        };
        assert_eq!((*flag, name.as_str()), ("--ghost", "castle"));
        assert_eq!(known.len(), world.rules().buildings.len());
        let message = error.to_string();
        assert!(
            message.starts_with("--ghost: no building type 'castle' (known: "),
            "{message}"
        );
        let spawn = Staging {
            spawn: vec![("dragon".into(), 0, (1, 1))],
            ..Staging::default()
        };
        let error = stage_on(&spawn, &mut world).map(drop).expect_err("refused");
        assert!(
            matches!(&error, StagingError::UnknownUnit { flag: "--spawn", name, .. } if name == "dragon"),
            "{error}"
        );
    }

    #[test]
    fn spawned_units_need_open_ground() {
        let mut world = world();
        let unit = world.rules().units[0].name.clone();
        // Under the yard: passable terrain, but blocked.
        let yard = world.buildings()[0].origin;
        let blocked = Staging {
            spawn: vec![(unit.clone(), 0, yard)],
            ..Staging::default()
        };
        let error = stage_on(&blocked, &mut world)
            .map(drop)
            .expect_err("refused");
        assert!(
            matches!(
                error,
                StagingError::Spawn {
                    problem: PieceProblem::NotOpen,
                    ..
                }
            ),
            "{error}"
        );
        let units = world.units().len();
        let open = Staging {
            spawn: vec![(unit, 1, open_tile(&world))],
            ..Staging::default()
        };
        let _staged = stage_on(&open, &mut world).expect("staged");
        assert_eq!(world.units().len(), units + 1);
    }

    #[test]
    fn a_placed_building_that_does_not_fit_keeps_why() {
        use std::error::Error as _;
        let mut world = world();
        let yard = world.buildings()[0].origin;
        let name = world.rules().buildings[0].name.clone();
        let staging = Staging {
            place: vec![(name.clone(), yard)],
            ..Staging::default()
        };
        let error = stage_on(&staging, &mut world)
            .map(drop)
            .expect_err("refused");
        assert_eq!(
            error,
            StagingError::Place {
                name,
                origin: yard,
                error: PlaceError::Building,
            }
        );
        assert!(error.source().is_some());
    }

    #[test]
    fn ticks_run_and_their_events_are_kept() {
        let mut world = world();
        let staging = Staging {
            ticks: Some(5),
            ..Staging::default()
        };
        let app = stage_on(&staging, &mut world).expect("staged");
        assert_eq!(world.tick(), 5);
        assert!(app.world().contains_resource::<StartEvents>());
    }
}
