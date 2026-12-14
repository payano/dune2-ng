//! What an attack wave goes for: the enemy building or harvester worth most for the drive and
//! the defences known around it ([`TargetWorth`](super::TargetWorth)).

use alloc::vec::Vec;

use super::Ai;
use super::strength::turret_strength;
use super::tiles::is_open;
use super::wave::Aim;
use crate::Target;
use crate::base::building::Footprint;
use crate::map::tile_distance_sq;
use crate::map::vision::Remembered;
use crate::rules::{BuildingKind, Rules};
use crate::units::path::Distances;
use crate::world::World;

/// How far beyond its weapon's range an armed building is counted as covering a target, in
/// tiles: attackers stand around the target, not on it.
const COVER_MARGIN: i32 = 2;

/// Another target must be worth as much more than the wave's current one as this many tiles
/// of driving cost, or the wave sticks to the one it has.
const STICK_TILES: i32 = 12;

/// Something a wave could go for.
struct Candidate {
    aim: Aim,
    /// The open tile to attack-move to.
    tile: (i32, i32),
    worth: i32,
}

impl Ai {
    /// The best target the player knows of for a wave whose lead stands at `lead` and that
    /// now goes for `current`, with the tile to send it to. `None` if it knows of none.
    pub(super) fn best_target(
        &self,
        world: &World,
        lead: (i32, i32),
        current: Option<Aim>,
    ) -> Option<(Aim, (i32, i32))> {
        let rules = world.rules();
        let worth = &self.config.targets;
        let known: Vec<&Remembered> = world
            .vision(self.player)?
            .remembered()
            .iter()
            .filter(|r| r.owner != self.player)
            .filter(|r| rules.building(r.kind).is_some_and(|t| !t.wall))
            .collect();
        let turrets: Vec<&Remembered> = (known.iter().copied())
            .filter(|r| rules.building_weapon(r.kind).is_some())
            .collect();
        let buildings = known.iter().filter_map(|r| {
            let ring = Footprint::new(r.origin, r.size)
                .ring()
                .filter(|&(x, y)| is_open(world, x, y));
            Some(Candidate {
                aim: Aim::Building(r.id),
                tile: ring.min_by_key(|&t| (tile_distance_sq(t, lead), t.1, t.0))?,
                worth: self.building_worth(rules, r.kind),
            })
        });
        let harvesters = (world.units().iter())
            .filter(|u| worth.harvester > 0 && u.owner != self.player && u.harvest.is_some())
            .filter(|u| world.sees(self.player, Target::Unit(u.id)))
            .map(|u| Candidate {
                aim: Aim::Unit(u.id),
                tile: u.pos.tile(),
                worth: worth.harvester,
            });
        let candidates: Vec<Candidate> = buildings.chain(harvesters).collect();
        if candidates.is_empty() {
            return None;
        }
        let drive = Distances::from(world.map(), lead);
        candidates
            .into_iter()
            .map(|c| {
                let far = drive.tiles(c.tile);
                let tiles = far.unwrap_or_else(|| world.map().width() + world.map().height());
                let sticks = if current == Some(c.aim) {
                    STICK_TILES
                } else {
                    0
                };
                let against = i64::from(worth.per_tile) * i64::from(tiles - sticks)
                    + covering(rules, &turrets, c.tile) * i64::from(worth.defence_percent) / 100;
                (c, tiles, against)
            })
            .max_by_key(|&(ref c, tiles, against)| {
                use core::cmp::Reverse;
                let points = i64::from(c.worth) - against;
                (points, Reverse((tiles, c.tile.1, c.tile.0)))
            })
            .map(|(c, _, _)| (c.aim, c.tile))
    }

    /// What a `kind` building is worth as a target, before the drive and its defences.
    fn building_worth(&self, rules: &Rules, kind: BuildingKind) -> i32 {
        let worth = &self.config.targets;
        let Some(ty) = rules.building(kind) else {
            return worth.other;
        };
        if ty.weapon.is_some() {
            worth.turret
        } else if ty.refinery {
            worth.refinery
        } else if rules.is_builder(kind) {
            worth.builder
        } else if rules.is_producer(kind) {
            worth.factory
        } else {
            worth.other
        }
    }
}

/// The strength of those of `turrets` that cover `tile`.
fn covering(rules: &Rules, turrets: &[&Remembered], tile: (i32, i32)) -> i64 {
    let sum: u64 = turrets
        .iter()
        .filter(|r| {
            let range = rules
                .building_weapon(r.kind)
                .map_or(0, |w| w.range.to_int_floor());
            tile_distance_sq(Footprint::new(r.origin, r.size).middle_tile(), tile)
                <= (range + COVER_MARGIN).pow(2)
        })
        .map(|r| turret_strength(rules, r))
        .sum();
    i64::try_from(sum).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::{HARVESTER, P0, P1, POST, REFINERY, UNIT, config, rock_map, rules};
    use crate::ai::{AiConfig, TargetWorth};
    use crate::fx::FxVec;
    use crate::rules::{BuildingType, WeaponKind};
    use alloc::string::ToString;

    /// The aim picked by a wave at (5, 10) that has seen a post at (12, 10), a refinery at
    /// (20, 10) and a turret (kind 4) at `turret`.
    fn pick(targets: TargetWorth, turret: Option<(i32, i32)>) -> BuildingKind {
        let mut rules = rules();
        rules.buildings.push(BuildingType {
            name: "turret".to_string(),
            weapon: Some(WeaponKind(0)),
            ..rules.buildings[usize::from(POST.0)].clone()
        });
        let mut world = World::new(rules, rock_map(40, 20), 1);
        for x in [5, 12, 20] {
            world.spawn_unit(P0, UNIT, FxVec::tile_center(x, 12));
        }
        world.spawn_building(P1, POST, (12, 10)).expect("rock");
        world.spawn_building(P1, REFINERY, (20, 9)).expect("rock");
        if let Some(at) = turret {
            world.spawn_building(P1, BuildingKind(4), at).expect("rock");
        }
        world.step(&[]);
        let ai = Ai::new(
            P0,
            AiConfig {
                targets,
                ..config(&[])
            },
        );
        let (aim, _) = ai.best_target(&world, (5, 10), None).expect("known");
        match aim {
            Aim::Building(id) => world.building(id).expect("stands").kind,
            _ => panic!("no building: {aim:?}"),
        }
    }

    #[test]
    fn a_target_is_worth_its_kind_less_the_drive_and_its_turrets() {
        let nearest = TargetWorth {
            per_tile: 1,
            ..TargetWorth::default()
        };
        assert_eq!(pick(nearest, None), POST);
        let worth = TargetWorth {
            refinery: 100,
            other: 20,
            per_tile: 1,
            defence_percent: 200,
            ..TargetWorth::default()
        };
        assert_eq!(pick(worth, None), REFINERY);
        // A turret beside the refinery costs 200% of its price of 50.
        assert_eq!(pick(worth, Some((19, 12))), POST);
        let reckless = TargetWorth {
            defence_percent: 0,
            ..worth
        };
        assert_eq!(pick(reckless, Some((19, 12))), REFINERY);
    }

    #[test]
    fn a_harvester_in_sight_is_a_target() {
        let mut world = World::new(rules(), rock_map(40, 20), 1);
        world.spawn_unit(P0, UNIT, FxVec::tile_center(5, 10));
        let prey = world.spawn_unit(P1, HARVESTER, FxVec::tile_center(8, 10));
        let mut settings = config(&[]);
        assert_eq!(
            Ai::new(P0, settings.clone()).best_target(&world, (5, 10), None),
            None,
            "worth nothing"
        );
        settings.targets.harvester = 100;
        assert_eq!(
            Ai::new(P0, settings).best_target(&world, (5, 10), None),
            Some((Aim::Unit(prey), (8, 10)))
        );
    }
}
