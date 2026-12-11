//! Win and lose conditions (M3-06).
//!
//! # Who is in the game
//! A player is in the game once they own a unit or building at setup ([`World::spawn_unit`],
//! [`World::spawn_building`]). Everything a player gains later comes from what they already
//! own, so no one joins during play. Players who never owned anything are
//! [`Standing::Absent`] and take no part in the outcome.
//!
//! # Defeat
//! At the end of every step, after the destroyed are removed, a player still playing is
//! defeated if they own no building but walls and no armed unit: nothing left that can fight
//! or make anything. Walls and unarmed units (harvesters) alone do not keep a player in the
//! game. They stay on
//! the map, but the player stays defeated. Players are checked in id order, and the
//! [`Event::PlayerDefeated`] events follow that order.
//!
//! No one is defeated once the outcome is decided, so it cannot change, nor while only one
//! player ever took part. If every remaining player loses in the same step, they are all defeated and the
//! game is a draw.
//!
//! # Outcome
//! [`World::outcome`]: none while two or more players are still playing, or while only one
//! player ever took part (a sandbox has no opponent to beat). Otherwise the one left playing
//! has won, or it is a draw if no one is.

use crate::destruction::Event;
use crate::rules::PlayerId;
use crate::world::World;

/// Where a player stands in the game (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Never owned anything: not in the game.
    Absent,
    /// Still in the game.
    Playing,
    /// Lost: the step starting at `tick` left them with nothing that can fight or build.
    Defeated {
        /// The tick of the step in which they lost.
        tick: u64,
    },
}

/// How the game ended (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// This player is the last one standing.
    Won(PlayerId),
    /// Every remaining player lost in the same step.
    Draw,
}

impl World {
    /// Where `player` stands in the game.
    #[must_use]
    pub fn standing(&self, player: PlayerId) -> Standing {
        self.standings
            .get(usize::from(player.0))
            .copied()
            .unwrap_or(Standing::Absent)
    }

    /// Every player's standing, indexed by [`PlayerId`]; players past the end are absent.
    #[must_use]
    pub fn standings(&self) -> &[Standing] {
        &self.standings
    }

    /// How the game ended; `None` while it goes on (see the module docs).
    #[must_use]
    pub fn outcome(&self) -> Option<Outcome> {
        if self.taking_part() < 2 {
            return None;
        }
        let mut playing = self
            .standings
            .iter()
            .enumerate()
            .filter(|(_, s)| **s == Standing::Playing);
        match (playing.next(), playing.next()) {
            (Some(_), Some(_)) => None,
            // Standings are indexed by a `u8` player id, so at most 256: none fails.
            (Some((player, _)), None) => {
                u8::try_from(player).ok().map(|p| Outcome::Won(PlayerId(p)))
            }
            (None, _) => Some(Outcome::Draw),
        }
    }

    /// Marks `player` as in the game (setup).
    pub(crate) fn join(&mut self, player: PlayerId) {
        let i = usize::from(player.0);
        if self.standings.len() <= i {
            self.standings.resize(i + 1, Standing::Absent);
        }
        if self.standings[i] == Standing::Absent {
            self.standings[i] = Standing::Playing;
        }
    }

    /// Defeats the players left with nothing that can fight or build (see the module docs).
    pub(crate) fn check_defeats(&mut self) {
        if self.taking_part() < 2 || self.outcome().is_some() {
            return;
        }
        let tick = self.tick();
        // One standing per player id, so there are at most 256.
        for (i, player) in (0..self.standings.len()).zip((0..=u8::MAX).map(PlayerId)) {
            if self.standings[i] != Standing::Playing {
                continue;
            }
            let rules = &self.rules;
            let holds_on = (self.buildings.iter())
                .any(|b| b.owner == player && rules.building(b.kind).is_some_and(|t| !t.wall))
                || self.units.iter().any(|u| {
                    u.owner == player && rules.unit(u.kind).is_some_and(|t| t.weapon.is_some())
                });
            if !holds_on {
                self.standings[i] = Standing::Defeated { tick };
                self.events.push(Event::PlayerDefeated { player });
            }
        }
    }

    /// How many players ever took part.
    fn taking_part(&self) -> usize {
        self.standings
            .iter()
            .filter(|s| **s != Standing::Absent)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use super::*;
    use crate::command::{Command, Order};
    use crate::fx::FxVec;
    use crate::map::{Map, Terrain};
    use crate::rules::tests::rules;
    use crate::rules::{BuildingKind, UnitKind};
    use crate::units::combat::Target;

    const P0: PlayerId = PlayerId(0);
    const P1: PlayerId = PlayerId(1);
    const P2: PlayerId = PlayerId(2);
    /// The test rules' armed unit and unarmed harvester.
    const GUN: UnitKind = UnitKind(0);
    const HARVESTER: UnitKind = UnitKind(1);
    /// The test rules' 1×1 building.
    const POST: BuildingKind = BuildingKind(2);

    fn at(x: i32, y: i32) -> FxVec {
        FxVec::tile_center(x, y)
    }

    fn world() -> World {
        let mut map = Map::new(16, 16);
        for y in 0..16 {
            for x in 0..16 {
                map.set_terrain(x, y, Terrain::Rock);
            }
        }
        World::new(rules(), map, 1)
    }

    /// Steps until the game has an outcome or `limit` steps, collecting the defeats.
    fn run(world: &mut World, limit: u32) -> Vec<(u64, PlayerId)> {
        let mut defeats = Vec::new();
        for _ in 0..limit {
            world.step(&[]);
            for event in world.events() {
                if let Event::PlayerDefeated { player } = event {
                    defeats.push((world.tick() - 1, *player));
                }
            }
            if world.outcome().is_some() {
                break;
            }
        }
        defeats
    }

    #[test]
    fn players_join_at_setup() {
        let mut world = world();
        assert_eq!(world.standing(P0), Standing::Absent);
        world.spawn_unit(P0, GUN, at(2, 2));
        world.spawn_building(P2, POST, (8, 8)).unwrap();
        assert_eq!(world.standing(P0), Standing::Playing);
        assert_eq!(world.standing(P1), Standing::Absent);
        assert_eq!(world.standing(P2), Standing::Playing);
        assert_eq!(world.outcome(), None);
    }

    #[test]
    fn a_lone_player_never_wins_or_loses() {
        let mut world = world();
        world.spawn_unit(P0, HARVESTER, at(2, 2));
        run(&mut world, 5);
        assert_eq!(world.standing(P0), Standing::Playing);
        assert_eq!(world.outcome(), None);
    }

    #[test]
    fn losing_the_last_armed_unit_and_building_defeats() {
        let mut world = world();
        world.spawn_unit(P0, GUN, at(2, 2));
        let victim = world.spawn_unit(P1, GUN, at(4, 2));
        world.units[1].health = 5;
        // Unarmed units do not keep a player in the game.
        world.spawn_unit(P1, HARVESTER, at(12, 12));
        let defeats = run(&mut world, 200);
        assert!(world.unit(victim).is_none());
        assert_eq!(defeats.len(), 1);
        let (tick, player) = defeats[0];
        assert_eq!(player, P1);
        assert_eq!(world.standing(P1), Standing::Defeated { tick });
        assert_eq!(world.outcome(), Some(Outcome::Won(P0)));
        assert_eq!(
            world.units().iter().filter(|u| u.owner == P1).count(),
            1,
            "the harvester stays"
        );
    }

    #[test]
    fn a_building_keeps_a_player_in_the_game() {
        let mut world = world();
        world.spawn_unit(P0, GUN, at(2, 2));
        world.spawn_unit(P1, HARVESTER, at(4, 2));
        let post = world.spawn_building(P1, POST, (5, 3)).unwrap();
        world.step(&[]);
        assert_eq!(world.standing(P1), Standing::Playing);
        world.step(&[Command::Order {
            player: P0,
            units: vec![crate::world::UnitId(0)],
            order: Order::Attack(Target::Building(post)),
            queue: false,
        }]);
        let defeats = run(&mut world, 2000);
        assert!(world.building(post).is_none());
        assert_eq!(defeats.iter().map(|d| d.1).collect::<Vec<_>>(), [P1]);
        assert_eq!(world.outcome(), Some(Outcome::Won(P0)));
    }

    #[test]
    fn the_outcome_waits_for_the_last_opponent() {
        let mut world = world();
        world.spawn_unit(P0, GUN, at(7, 7));
        world.spawn_unit(P1, GUN, at(9, 7));
        world.spawn_unit(P2, GUN, at(12, 12));
        world.units[1].health = 5;
        let defeats = run(&mut world, 200);
        assert_eq!(defeats.iter().map(|d| d.1).collect::<Vec<_>>(), [P1]);
        assert_eq!(world.outcome(), None, "P2 still plays");
        world.units.retain(|u| u.owner != P2);
        world.step(&[]);
        assert_eq!(world.outcome(), Some(Outcome::Won(P0)));
        assert_eq!(world.events(), [Event::PlayerDefeated { player: P2 }]);
    }

    #[test]
    fn the_winner_cannot_lose_afterwards() {
        let mut world = world();
        world.spawn_unit(P0, GUN, at(2, 2));
        world.spawn_unit(P1, GUN, at(12, 12));
        world.units.retain(|u| u.owner != P1);
        world.step(&[]);
        assert_eq!(world.outcome(), Some(Outcome::Won(P0)));
        world.units.clear();
        world.step(&[]);
        assert_eq!(world.standing(P0), Standing::Playing);
        assert_eq!(world.outcome(), Some(Outcome::Won(P0)));
    }

    #[test]
    fn losing_together_is_a_draw() {
        let mut world = world();
        world.spawn_unit(P0, GUN, at(2, 2));
        world.spawn_unit(P1, GUN, at(12, 12));
        world.units.clear();
        world.step(&[]);
        assert_eq!(
            world.events(),
            [
                Event::PlayerDefeated { player: P0 },
                Event::PlayerDefeated { player: P1 }
            ]
        );
        assert_eq!(world.outcome(), Some(Outcome::Draw));
        assert_eq!(world.standing(P0), Standing::Defeated { tick: 0 });
    }
}
