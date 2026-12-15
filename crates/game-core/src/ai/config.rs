//! How an AI plays ([`AiConfig`]): every number its decisions use.

use alloc::vec::Vec;

use crate::rules::{BaseLevel, BuildingKind};

/// How an AI plays. Loaded from `ai.ron` by the `game-data` crate. Zero turns a behaviour off
/// where its field says so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AiConfig {
    /// Ticks between decisions; at least 1.
    pub think_interval: u32,
    /// What to have, in the order it is made: buildings (a kind listed twice is built twice)
    /// and base levels. A step the player may not make yet ([`World::lock`](crate::World::lock))
    /// is passed over until it may.
    pub build_order: Vec<BuildStep>,
    /// What to add once the build order is complete, over and over in this order, while the
    /// player has [`AiConfig::expand_credits`]: buildings and base levels (each reached once),
    /// passed over like the build order's while locked; empty for none.
    pub expand_order: Vec<BuildStep>,
    /// Credits the player must have to spare before it adds a building of the expand order.
    pub expand_credits: u32,
    /// Harvesters wanted per refinery.
    pub harvesters_per_refinery: u32,
    /// Armed units gathered at home that make the first attack wave.
    pub first_wave: u32,
    /// How many more units each later wave waits for.
    pub wave_growth: u32,
    /// The largest wave it waits for.
    pub max_wave: u32,
    /// Only units this near the gather point (tiles) count toward a wave and leave with it.
    pub muster_radius: i32,
    /// Units of a wave this much farther along than its rear (tiles of driving) wait for it;
    /// 0: nobody waits.
    pub wave_spread: i32,
    /// A wave pulls back when the enemy strength near it is more than this percentage of its
    /// own; 0: it fights until it is destroyed.
    pub retreat_percent: u32,
    /// Enemies this close to a unit of a wave (tiles) count in the strength against it.
    pub fight_radius: i32,
    /// What a wave is drawn to.
    pub targets: TargetWorth,
    /// Enemies this close to one of its buildings (tiles) are attacked by the units at home.
    pub defence_radius: i32,
    /// So are armed enemies this close to one of its harvesters (tiles), if the units at home
    /// are strong enough ([`AiConfig::engage_percent`]); 0: harvesters are on their own.
    pub harvester_defence_radius: i32,
    /// The units at home go out to protect a harvester only with at least this percentage of
    /// the strength of the enemies there.
    pub engage_percent: u32,
    /// How many scouts it sends in a game, one after another: each a unit of its fastest armed
    /// type that explores until it is destroyed; 0 for none.
    pub scouts: u32,
    /// Armed units that must be at home besides the scout before it leaves.
    pub scout_guard: u32,
    /// How far from the base toward the map centre its units gather (tiles).
    pub rally_distance: i32,
    /// They gather on the highest ground within this many tiles of that point; 0: at the point.
    pub high_ground_search: i32,
}

/// One step of an [`AiConfig::build_order`]: something the player should have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildStep {
    /// One more building of this type.
    Building(BuildingKind),
    /// Its base raised to at least this level (the upgrade to it, made at the yard).
    BaseLevel(BaseLevel),
}

/// What each kind of target is worth to a wave, in points, and what counts against it. The
/// wave goes for the target with the most points left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TargetWorth {
    /// A harvester in sight.
    pub harvester: i32,
    /// A refinery.
    pub refinery: i32,
    /// A building that makes units.
    pub factory: i32,
    /// A building that makes buildings.
    pub builder: i32,
    /// An armed building.
    pub turret: i32,
    /// Any other building but a wall.
    pub other: i32,
    /// Points off per tile the wave must drive.
    pub per_tile: i32,
    /// Points off for the armed buildings known to cover the target, in percent of their
    /// price in credits.
    pub defence_percent: i32,
}

impl Default for AiConfig {
    /// A plain player: thinks twice a second; no build order; two harvesters a refinery; waves
    /// of 6, 8, …, 16 that go for the nearest building and fight to the end; defends within 12
    /// tiles; gathers 6 tiles out.
    fn default() -> AiConfig {
        AiConfig {
            think_interval: 10,
            build_order: Vec::new(),
            expand_order: Vec::new(),
            expand_credits: 0,
            harvesters_per_refinery: 2,
            first_wave: 6,
            wave_growth: 2,
            max_wave: 16,
            muster_radius: 8,
            wave_spread: 0,
            retreat_percent: 0,
            fight_radius: 10,
            targets: TargetWorth {
                per_tile: 1,
                ..TargetWorth::default()
            },
            defence_radius: 12,
            harvester_defence_radius: 0,
            engage_percent: 100,
            scouts: 0,
            scout_guard: 0,
            rally_distance: 6,
            high_ground_search: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_player_is_the_plain_one_its_docs_describe() {
        let plain = AiConfig::default();
        // Twice a second at 20 ticks a second.
        assert_eq!(plain.think_interval, 10);
        assert!(plain.build_order.is_empty() && plain.expand_order.is_empty());
        assert_eq!(plain.harvesters_per_refinery, 2);
        // Waves of 6, 8, …, 16.
        let waves: Vec<u32> = (0..)
            .map(|n| (plain.first_wave + n * plain.wave_growth).min(plain.max_wave))
            .take(7)
            .collect();
        assert_eq!(waves, [6, 8, 10, 12, 14, 16, 16]);
        // Every target is worth the same, so the nearest wins; it never pulls back.
        let worth = TargetWorth {
            per_tile: 0,
            ..plain.targets
        };
        assert_eq!(worth, TargetWorth::default());
        assert_eq!(plain.targets.per_tile, 1);
        assert_eq!(plain.retreat_percent, 0);
        assert_eq!((plain.defence_radius, plain.rally_distance), (12, 6));
        // No scouts and no harvester escort.
        assert_eq!((plain.scouts, plain.harvester_defence_radius), (0, 0));
    }
}
