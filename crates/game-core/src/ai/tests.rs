//! Helpers shared by the tests of the AI's modules, and the tests of its decisions as a
//! whole: when it thinks, and that AIs play alike from the same start.

use super::*;
use crate::base::production::Item;
use crate::command::Order;
use crate::map::{Map, Terrain};
use crate::rules::{BaseLevel, BuildingKind, BuildingType, Recipe, Rules, UnitKind};
use alloc::string::ToString;

pub(super) const P0: PlayerId = PlayerId(0);
pub(super) const P1: PlayerId = PlayerId(1);
/// Kinds of [`rules`]: the test rules' 3×3 yard (+20 power, made at the factory), 2×2
/// refinery (−10) and 1×1 post (+30), and a 2×2 factory (−5) made at the yard.
pub(super) const YARD: BuildingKind = BuildingKind(0);
pub(super) const REFINERY: BuildingKind = BuildingKind(1);
pub(super) const POST: BuildingKind = BuildingKind(2);
pub(super) const FACTORY: BuildingKind = BuildingKind(3);
pub(super) const UNIT: UnitKind = UnitKind(0);
pub(super) const HARVESTER: UnitKind = UnitKind(1);

/// The crate's test rules with the units made at a factory instead of the yard, and the yard
/// at the factory.
pub(super) fn rules() -> Rules {
    let mut rules = crate::rules::tests::rules();
    rules.buildings.push(BuildingType {
        name: "factory".to_string(),
        power: -5,
        refinery: false,
        ..rules.buildings[1].clone()
    });
    for unit in &mut rules.units {
        unit.recipe = Some(Recipe {
            made_at: FACTORY,
            ..unit.recipe.expect("made")
        });
    }
    rules.buildings[0].recipe = Some(Recipe {
        made_at: FACTORY,
        cost: 1000,
        ticks: 20,
        needs_base: BaseLevel::FIRST,
    });
    rules
}

pub(super) fn rock_map(width: i32, height: i32) -> Map {
    let mut map = Map::new(width, height);
    for y in 0..height {
        for x in 0..width {
            map.set_terrain(x, y, Terrain::Rock);
        }
    }
    map
}

pub(super) fn config(build_order: &[BuildingKind]) -> AiConfig {
    AiConfig {
        think_interval: 1,
        build_order: build_order.to_vec(),
        ..AiConfig::default()
    }
}

/// A 40×40 rock world with player 0's yard at (4, 4) (centre (5, 5)) and credits.
pub(super) fn base() -> World {
    let mut world = World::new(rules(), rock_map(40, 40), 1);
    world.spawn_building(P0, YARD, (4, 4)).expect("rock");
    world.set_credits(P0, 100_000);
    world
}

pub(super) fn queued(commands: &[Command]) -> Vec<Item> {
    commands
        .iter()
        .filter_map(|c| match c {
            Command::Queue { item, .. } => Some(*item),
            _ => None,
        })
        .collect()
}

/// The orders in `commands`, with their units.
pub(super) fn orders(commands: &[Command]) -> Vec<(Vec<UnitId>, Order)> {
    commands
        .iter()
        .filter_map(|c| match c {
            Command::Order { units, order, .. } => Some((units.clone(), *order)),
            _ => None,
        })
        .collect()
}

#[test]
fn it_thinks_on_its_own_ticks_and_not_once_it_owns_nothing() {
    let mut world = base();
    world.spawn_building(P1, YARD, (30, 30)).expect("rock");
    world.set_credits(P1, 100_000);
    let order = [REFINERY, POST, REFINERY, POST];
    let busy = AiConfig {
        think_interval: 10,
        ..config(&order)
    };
    let mut ais = [Ai::new(P0, busy.clone()), Ai::new(P1, busy)];
    let mut nobody = Ai::new(PlayerId(5), AiConfig::default());
    let mut thought = [Vec::new(), Vec::new()];
    for _ in 0..300 {
        let mut commands = Vec::new();
        for (ai, ticks) in ais.iter_mut().zip(&mut thought) {
            let mine = ai.think(&world);
            if !mine.is_empty() {
                ticks.push(world.tick());
            }
            commands.extend(mine);
        }
        assert!(nobody.think(&world).is_empty(), "player 5 owns nothing");
        world.step(&commands);
    }
    assert!(thought[0].len() > 4 && thought[1].len() > 4, "{thought:?}");
    assert!(thought[0].iter().all(|t| t % 10 == 0), "{thought:?}");
    assert!(thought[1].iter().all(|t| (t + 1) % 10 == 0), "{thought:?}");
}

#[test]
fn ais_play_alike_from_the_same_start() {
    let run = || {
        let mut world = base();
        world.spawn_building(P1, YARD, (30, 30)).expect("rock");
        world.set_credits(P1, 100_000);
        let order = [FACTORY, REFINERY, POST];
        let mut ais = [Ai::new(P0, config(&order)), Ai::new(P1, config(&order))];
        for _ in 0..600 {
            let commands: Vec<Command> = ais.iter_mut().flat_map(|ai| ai.think(&world)).collect();
            world.step(&commands);
        }
        (world.checksum(), world.units().len(), ais)
    };
    let (a, b) = (run(), run());
    assert_eq!(a.0, b.0);
    assert_eq!(a.2, b.2);
    assert!(a.1 > 4, "both made units: {}", a.1);
}
