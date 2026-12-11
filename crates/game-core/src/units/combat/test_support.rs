//! Players, unit types and helpers the combat tests share.

use crate::command::{Command, Order};
use crate::fx::FxVec;
use crate::map::Map;
use crate::rules::tests::rules;
use crate::rules::{PlayerId, UnitKind};
use crate::world::{UnitId, World};

pub(super) const P0: PlayerId = PlayerId(0);
pub(super) const P1: PlayerId = PlayerId(1);
/// The armed unit type of the test rules (gun: 10 damage, 3 tiles, every 5 ticks).
pub(super) const GUN: UnitKind = UnitKind(0);
/// The unarmed, heavily armoured harvester (200 points; the gun does 5 to it).
pub(super) const HARVESTER: UnitKind = UnitKind(1);

pub(super) fn at(x: i32, y: i32) -> FxVec {
    FxVec::tile_center(x, y)
}

pub(super) fn world(width: i32, height: i32) -> World {
    World::new(rules(), Map::new(width, height), 1)
}

pub(super) fn order(player: PlayerId, units: &[UnitId], order: Order, queue: bool) -> Command {
    Command::Order {
        player,
        units: units.to_vec(),
        order,
        queue,
    }
}

pub(super) fn health(world: &World, id: UnitId) -> Option<u32> {
    world.unit(id).map(|u| u.health)
}

/// Steps until `done` holds, at most `limit` ticks; returns the ticks taken.
pub(super) fn run_until(world: &mut World, limit: u32, done: impl Fn(&World) -> bool) -> u32 {
    for tick in 0..limit {
        if done(world) {
            return tick;
        }
        world.step(&[]);
    }
    panic!("not done after {limit} ticks");
}
