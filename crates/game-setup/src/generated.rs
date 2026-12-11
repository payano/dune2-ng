//! Starting worlds on a generated map ([`start`]): the bases sited by the game, paved where
//! they are cramped. Also the map such a start is played on ([`start_map`]) and the seeds R
//! steps through ([`next_seed`]).

use game_core::map::mapgen::{self, MapGenParams};
use game_core::{PlayerId, Rules, World};
use game_data::MapData;

use crate::paving::pave_cramped_bases;
use crate::siting::{set_up_players, world_map_bare};
use crate::{PLAYERS, START_BUILDING, StartError, Started};

/// How many times [`start`] paves cramped bases and seeks the bases again at most.
const PAVE_ROUNDS: usize = 3;

/// Builds the starting world from `seed` (map and simulation alike) with `rules`. Where a base
/// lacks room for a proper base, rock is grown around it (`pave_cramped_bases`) and the
/// bases are placed again on that map. A player without a site for its yard is a [`Note`](crate::Note),
/// not an error: the game still plays.
pub fn start(seed: u64, rules: &Rules) -> Started {
    start_with(&default_params(seed), rules).expect("the default settings are valid")
}

/// The generator settings a game started from `seed` uses: the default mix and size.
pub fn default_params(seed: u64) -> MapGenParams {
    MapGenParams {
        seed,
        ..MapGenParams::default()
    }
}

/// [`start`] on the map `params` generates, the simulation seeded by `params.seed`.
///
/// # Errors
/// [`StartError::InvalidParams`] if `!params.is_valid()`.
pub fn start_with(params: &MapGenParams, rules: &Rules) -> Result<Started, StartError> {
    if !params.is_valid() {
        return Err(StartError::InvalidParams(params.clone()));
    }
    let seed = params.seed;
    let mut world = World::new(rules.clone(), mapgen::generate(params), seed);
    let mut setup = Vec::new();
    set_up_players(&mut world, &mut setup);
    // On a paved map the bases are sought again, and may move to sites still cramped.
    let mut paving = Vec::new();
    for _ in 0..PAVE_ROUNDS {
        let Some(paved) = pave_cramped_bases(&world, world_map_bare(&world), seed, &mut paving)
        else {
            break;
        };
        world = World::new(rules.clone(), paved, seed);
        setup.clear();
        set_up_players(&mut world, &mut setup);
    }
    paving.append(&mut setup);
    Ok(Started {
        world,
        notes: paving,
    })
}

/// The map [`start`] sets up on for `seed` (paved where bases were cramped), without its
/// buildings, with every player's start: the tile its yard is centred on. What `--save-map`
/// writes, so a generated map can be kept, edited and played again with [`start_on_map`](crate::start_on_map).
///
/// Unlike [`start`], a player without a yard is an error here: a map file needs a start for
/// every player.
///
/// # Errors
/// A player got no construction yard on this map.
pub fn start_map(seed: u64, rules: &Rules) -> Result<MapData, StartError> {
    start_map_with(&default_params(seed), rules)
}

/// [`start_map`] for any generator settings: the map [`start_with`] sets up on, with its
/// starts. What the editor's generator makes.
///
/// # Errors
/// The settings are not valid, or a player got no construction yard on this map.
pub fn start_map_with(params: &MapGenParams, rules: &Rules) -> Result<MapData, StartError> {
    let seed = params.seed;
    let world = start_with(params, rules)?.world;
    let yard = world.rules().building_kind(START_BUILDING);
    let starts = (0..PLAYERS)
        .map(|player| {
            world
                .buildings()
                .iter()
                .find(|b| b.owner == PlayerId(player) && Some(b.kind) == yard)
                .map(|b| (b.origin.0 + b.size.0 / 2, b.origin.1 + b.size.1 / 2))
                .ok_or(StartError::NoYardSite { seed, player })
        })
        .collect::<Result<_, _>>()?;
    // The generator's levels and ramps: paving changes only terrain, so they still write
    // the corners of the map played.
    let (_, report) = mapgen::generate_with_report(params);
    let map = world_map_bare(&world);
    let relief = report.relief(&map);
    let data = MapData::new(map, relief, starts);
    debug_assert!(
        data.map == world_map_bare(&world),
        "the generator's relief gives its corners"
    );
    Ok(data)
}

/// The seed after `seed` for R: a fixed sequence (SplitMix64), so a session's maps can be
/// found again from the seeds the overlay shows.
pub fn next_seed(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{bases_room, check_own_ore, rules};
    use crate::{GROUP, Note, START_CREDITS, START_REFINERY};
    use game_core::BuildingKind;

    #[test]
    fn every_player_gets_a_yard_a_refinery_credits_and_a_group() {
        for seed in [0, 1, next_seed(0)] {
            let world = start(seed, &rules()).world;
            let yard = world.rules().building_kind(START_BUILDING).unwrap();
            let refinery = world.rules().building_kind(START_REFINERY).unwrap();
            assert_eq!(
                world.buildings().len(),
                2 * usize::from(PLAYERS),
                "seed {seed}"
            );
            for player in 0..PLAYERS {
                let owner = PlayerId(player);
                let count = |kind| {
                    world
                        .buildings()
                        .iter()
                        .filter(|b| b.owner == owner && b.kind == kind)
                        .count()
                };
                assert_eq!(count(yard), 1, "seed {seed}, player {player}");
                assert_eq!(count(refinery), 1, "seed {seed}, player {player}");
                assert_eq!(world.credits(owner), START_CREDITS);
                let mut names: Vec<&str> = world
                    .units()
                    .iter()
                    .filter(|u| u.owner == owner)
                    .map(|u| world.rules().unit(u.kind).unwrap().name.as_str())
                    .collect();
                names.sort_unstable();
                let mut expected = GROUP.to_vec();
                expected.sort_unstable();
                assert_eq!(names, expected, "seed {seed}, player {player}");
            }
            for unit in world.units() {
                let (x, y) = unit.pos.tile();
                assert!(world.map().is_passable(x, y), "seed {seed}: {unit:?}");
                // The speed is the unit type's.
                assert_eq!(unit.speed, world.rules().unit(unit.kind).unwrap().speed);
            }
        }
    }

    #[test]
    fn the_starting_harvesters_earn_credits() {
        // The first map (seed 0, what the game opens with) and the next eleven R gives: every
        // player's harvesters bring in ore within three minutes of game time. (Checked on the
        // first 100 seeds when M2-14 landed.) Without weapons: this is about the economy, and
        // on some maps the nearest ore lies by the enemy base, whose tanks shoot harvesters.
        let mut unarmed = rules();
        for unit in &mut unarmed.units {
            unit.weapon = None;
        }
        // At least one full harvester load each, whatever the data makes a load.
        let load = (unarmed.units.iter())
            .filter_map(|unit| unit.harvester.as_ref())
            .map(|harvester| harvester.capacity)
            .min()
            .expect("a harvester type");
        let mut seed = 0;
        for _ in 0..12 {
            let mut world = start(seed, &unarmed).world;
            for _ in 0..3 * 60 * game_core::TICKS_PER_SECOND {
                world.step(&[]);
            }
            for player in 0..PLAYERS {
                let credits = world.credits(PlayerId(player));
                assert!(
                    credits >= START_CREDITS + load,
                    "seed {seed:#x}, player {player}: {credits}"
                );
            }
            seed = next_seed(seed);
        }
    }

    #[test]
    fn every_base_has_room_to_grow() {
        // M3-14: seeds 1 and 2 used to put a base on a rock patch with room for nothing past
        // the yard and refinery, and its AI sat on its credits all game.
        // M3-21: room for one of each was too little to play with; 5 of 40 starts had room
        // for no more than 2 to 4 of a kind, seed 0 (the map the game opens with) for 4.
        let mut seeds: Vec<u64> = (0..24).collect();
        seeds.extend(std::iter::successors(Some(next_seed(0)), |&s| Some(next_seed(s))).take(24));
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let rules = rules();
        let failures = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            for chunk in seeds.chunks(seeds.len().div_ceil(threads)) {
                let (rules, failures) = (&rules, &failures);
                scope.spawn(move || {
                    for &seed in chunk {
                        let clock = std::time::Instant::now();
                        let started = start(seed, rules).world;
                        let took = clock.elapsed();
                        for (player, room, full) in bases_room(&started, seed) {
                            println!("seed {seed:#x}, player {player}: room {room}/{full}, setup {took:?}");
                            if room < full {
                                failures.lock().unwrap().push(format!(
                                    "seed {seed:#x}, player {player}: room for {room} of {full}"
                                ));
                            }
                        }
                    }
                });
            }
        });
        let failures = failures.into_inner().unwrap();
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn every_players_nearest_ore_is_its_own() {
        // M3-15: on seed 3 both bases stood on one plateau whose ways out all lie on player
        // 1's side; player 0's nearest fields by path lay 29 and 43 steps from the enemy's
        // refinery but 59 and 72 from its own, and its harvesters drove into the enemy's guns.
        // M3-18: on seeds 15, 22 and 78 no pair of sites fixed it: the plateau both starts
        // share had a single ramp, on one player's side, until large plateaus got more.
        let seeds: Vec<u64> = (0..100).collect();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let rules = rules();
        std::thread::scope(|scope| {
            for chunk in seeds.chunks(seeds.len().div_ceil(threads)) {
                let rules = &rules;
                scope.spawn(move || {
                    for &seed in chunk {
                        check_own_ore(&start(seed, rules).world, seed);
                    }
                });
            }
        });
    }

    #[test]
    fn the_same_seed_gives_the_same_start() {
        let (a, b) = (start(7, &rules()).world, start(7, &rules()).world);
        assert_eq!(a.checksum(), b.checksum());
        assert_ne!(a.checksum(), start(8, &rules()).world.checksum());
    }

    #[test]
    fn seeds_do_not_repeat_soon() {
        let mut seen = std::collections::BTreeSet::new();
        let mut seed = 0;
        for _ in 0..1000 {
            seed = next_seed(seed);
            assert!(seen.insert(seed));
        }
    }

    #[test]
    fn a_start_tells_where_the_yards_went() {
        let started = start(0, &rules());
        for player in 0..PLAYERS {
            let owner = PlayerId(player);
            let yard = (started.world.buildings().iter())
                .find(|b| b.owner == owner && b.kind == BuildingKind(0))
                .expect("a yard");
            let at = (
                yard.origin.0 + yard.size.0 / 2,
                yard.origin.1 + yard.size.1 / 2,
            );
            assert!(
                started.notes.contains(&Note::Yard { player: owner, at }),
                "{:?}",
                started.notes
            );
        }
        assert!(
            started.notes.iter().all(|note| !note.is_warning()),
            "{:?}",
            started.notes
        );
    }

    #[test]
    fn invalid_settings_are_an_error() {
        let params = MapGenParams {
            width: 0,
            ..default_params(0)
        };
        assert_eq!(
            start_with(&params, &rules()).err(),
            Some(StartError::InvalidParams(params))
        );
    }
}
