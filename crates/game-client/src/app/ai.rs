//! Computer players in the client: each [`Ai`] of [`AiPlayers`] thinks before every tick and
//! its commands join the tick's, after the local player's (see `game_core::ai`).

use bevy::prelude::*;
use game_core::{Ai, PlayerId};
use game_data::{AiLevels, Difficulty};

use game_setup::PLAYERS;

use crate::sim::{LOCAL_PLAYER, PendingCommands, Sim, step_world};

/// The computer players and how strong they are.
#[derive(Resource)]
pub struct AiPlayers {
    /// In player order.
    pub ais: Vec<Ai>,
    /// The level all of them play at, for the whole run of the program.
    difficulty: Difficulty,
}

impl AiPlayers {
    /// An AI playing at `difficulty` for every player of the starting setup but the local one.
    pub fn for_opponents(levels: &AiLevels, difficulty: Difficulty) -> AiPlayers {
        let config = levels.get(difficulty);
        AiPlayers {
            ais: opponents().map(|p| Ai::new(p, config.clone())).collect(),
            difficulty,
        }
    }

    /// Puts changed settings into play, each AI keeping its level and what it is doing; gives
    /// whether any AI plays differently for it.
    pub fn set_levels(&mut self, levels: &AiLevels) -> bool {
        let config = levels.get(self.difficulty);
        let changed = self.ais.iter().any(|ai| ai.config() != config);
        if changed {
            for ai in &mut self.ais {
                ai.set_config(config.clone());
            }
        }
        changed
    }

    /// Fresh AIs for the same players at the same level (a new world: R).
    pub fn restart(&mut self) {
        for ai in &mut self.ais {
            *ai = Ai::new(ai.player(), ai.config().clone());
        }
    }
}

/// Every player of the starting setup but the local one.
fn opponents() -> impl Iterator<Item = PlayerId> {
    (0..PLAYERS).map(PlayerId).filter(|&p| p != LOCAL_PLAYER)
}

/// Runs [`AiPlayers`] before each tick (only if the resource is there).
pub struct AiPlugin;

impl Plugin for AiPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            FixedUpdate,
            think
                .before(step_world)
                .run_if(resource_exists::<AiPlayers>),
        );
    }
}

fn think(sim: Res<Sim>, mut ais: ResMut<AiPlayers>, mut pending: ResMut<PendingCommands>) {
    let world = sim.world();
    for ai in &mut ais.ais {
        pending.0.extend(ai.think(world));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::{AiConfig, BaseLevel, BuildStep, Command, Outcome, World};

    fn shipped_levels() -> (game_core::Rules, AiLevels) {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let levels = game_data::load_shipped_ai(&rules).expect("shipped ai");
        (rules, levels)
    }

    /// The shipped AI at its best (hard): the most behaviours to test.
    fn shipped() -> (game_core::Rules, AiConfig) {
        let (rules, levels) = shipped_levels();
        (rules, levels.hard)
    }

    #[test]
    fn a_restart_keeps_the_difficulty() {
        let (_, levels) = shipped_levels();
        for difficulty in Difficulty::ALL {
            let mut players = AiPlayers::for_opponents(&levels, difficulty);
            players.restart();
            assert!(
                !players.set_levels(&levels),
                "{difficulty}: nothing changed"
            );
            let config = levels.get(difficulty);
            assert!(players.ais.iter().all(|ai| ai.config() == config));
        }
    }

    #[test]
    fn changed_settings_reach_only_players_of_their_level() {
        let (_, levels) = shipped_levels();
        let mut changed = levels.clone();
        changed.easy.first_wave += 1;
        let mut hard = AiPlayers::for_opponents(&levels, Difficulty::Hard);
        assert!(!hard.set_levels(&changed));
        let mut easy = AiPlayers::for_opponents(&levels, Difficulty::Easy);
        assert!(easy.set_levels(&changed));
        assert!(easy.ais.iter().all(|ai| *ai.config() == changed.easy));
    }

    /// Runs `world` with `ais` (and `extra` commands per tick for the others) for up to
    /// `ticks`, stopping once the game has an outcome; returns the ticks run.
    fn play(
        world: &mut World,
        ais: &mut [Ai],
        ticks: u64,
        mut extra: impl FnMut(&World) -> Vec<Command>,
    ) -> u64 {
        for t in 0..ticks {
            let mut commands = extra(world);
            for ai in ais.iter_mut() {
                commands.extend(ai.think(world));
            }
            world.step(&commands);
            if world.outcome().is_some() {
                return t + 1;
            }
        }
        ticks
    }

    fn summary(world: &World) -> String {
        (0..PLAYERS)
            .map(|p| {
                let p = PlayerId(p);
                let names = |kinds: Vec<String>| kinds.join(",");
                let b = names(
                    world
                        .buildings()
                        .iter()
                        .filter(|b| b.owner == p)
                        .map(|b| world.rules().buildings[usize::from(b.kind.0)].name.clone())
                        .collect(),
                );
                let u = world.units().iter().filter(|u| u.owner == p).count();
                format!("p{}: {} credits, {u} units, [{b}]", p.0, world.credits(p))
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    #[test]
    fn the_plugin_feeds_the_ais_commands_into_the_tick() {
        let (rules, levels) = shipped_levels();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, crate::sim::SimPlugin, AiPlugin))
            .insert_resource(Sim::new(game_setup::start(0, &rules).world, 0))
            .insert_resource(AiPlayers::for_opponents(&levels, Difficulty::Hard));
        assert_eq!(app.world().resource::<AiPlayers>().ais.len(), 1);
        // Player 1 thinks on ticks 9, 19, …: its first decision queues a building.
        for _ in 0..10 {
            app.world_mut().run_schedule(FixedUpdate);
        }
        let world = app.world().resource::<Sim>().world();
        assert_eq!(world.tick(), 10);
        let busy = world
            .buildings()
            .iter()
            .any(|b| b.owner == PlayerId(1) && !b.production.queue.is_empty());
        assert!(busy, "the AI's yard is producing");
    }

    /// Soak test length: a little over eight minutes of game time.
    const SOAK_TICKS: usize = 10_000;

    /// What one soak run leaves behind for comparison.
    struct SoakRun {
        /// [`World::checksum`] after every tick.
        trace: Vec<u64>,
        /// Hash of each tick's commands, so a divergence can be told apart from its cause.
        commands: Vec<u64>,
        ais: Vec<Ai>,
        units_destroyed: usize,
        buildings_destroyed: usize,
        /// The highest base level each player reached, in player order.
        top_levels: Vec<BaseLevel>,
        outcome: Option<Outcome>,
    }

    /// Every player played by the AI on the shipped data, from the starting setup of `seed`,
    /// for [`SOAK_TICKS`] ticks (on past an outcome: a finished game keeps stepping).
    fn soak(seed: u64, rules: &game_core::Rules, config: &AiConfig) -> SoakRun {
        let mut world = game_setup::start(seed, rules).world;
        let mut ais: Vec<Ai> = (0..PLAYERS)
            .map(|p| Ai::new(PlayerId(p), config.clone()))
            .collect();
        let mut run = SoakRun {
            trace: Vec::with_capacity(SOAK_TICKS),
            commands: Vec::with_capacity(SOAK_TICKS),
            ais: Vec::new(),
            units_destroyed: 0,
            buildings_destroyed: 0,
            top_levels: vec![BaseLevel::FIRST; usize::from(PLAYERS)],
            outcome: None,
        };
        for _ in 0..SOAK_TICKS {
            let commands: Vec<Command> = ais.iter_mut().flat_map(|ai| ai.think(&world)).collect();
            // Debug output is fine as a fingerprint here: both runs are the same build.
            let mut hash = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&format!("{commands:?}"), &mut hash);
            run.commands.push(std::hash::Hasher::finish(&hash));
            world.step(&commands);
            run.trace.push(world.checksum());
            for (p, top) in (0..PLAYERS).zip(&mut run.top_levels) {
                *top = (*top).max(world.base_level(PlayerId(p)));
            }
            for event in world.events() {
                match event {
                    game_core::Event::UnitDestroyed { .. } => run.units_destroyed += 1,
                    game_core::Event::BuildingDestroyed { .. } => run.buildings_destroyed += 1,
                    game_core::Event::PlayerDefeated { .. }
                    | game_core::Event::ShellLanded { .. } => {}
                }
            }
        }
        run.outcome = world.outcome();
        println!(
            "soak seed {seed:#x}: {} units and {} buildings destroyed, waves {:?}, top levels {:?}, \
             outcome {:?}: {}",
            run.units_destroyed,
            run.buildings_destroyed,
            ais.iter().map(Ai::waves_sent).collect::<Vec<_>>(),
            run.top_levels,
            run.outcome,
            summary(&world)
        );
        run.ais = ais;
        run
    }

    /// M3-07: AI against AI for 10 000 ticks, twice from the same start; the two runs must
    /// agree on the checksum after every tick. Exercises everything the AIs touch (building,
    /// production, harvesting, power, pathing, combat, destruction, fog) over a long game,
    /// where the determinism test's scripted 2000 ticks do not reach.
    #[test]
    fn soak_ai_vs_ai_runs_agree_on_every_checksum() {
        let (rules, config) = shipped();
        // A start where both AIs attack and bases fall (many seeds end one-sided early).
        let seed = 7;
        let (a, b) = (soak(seed, &rules, &config), soak(seed, &rules, &config));
        let first_split = |x: &[u64], y: &[u64]| x.iter().zip(y).position(|(x, y)| x != y);
        if let Some(tick) = first_split(&a.trace, &b.trace) {
            let cause = match first_split(&a.commands, &b.commands) {
                Some(t) if t <= tick => format!("the AIs' commands differed first, at tick {t}"),
                _ => "the commands were the same: the step itself diverged".to_owned(),
            };
            panic!("the runs diverge after tick {tick}; {cause}");
        }
        assert_eq!(a.trace.len(), SOAK_TICKS);
        assert_eq!(a.commands, b.commands);
        assert_eq!(a.ais, b.ais, "the AIs end in the same state");
        assert_eq!(a.outcome, b.outcome);
        // The run must have been a real game, or it soaks nothing.
        assert!(
            a.ais.iter().all(|ai| ai.waves_sent() > 0),
            "every AI attacked at least once: {:?}",
            a.ais.iter().map(Ai::waves_sent).collect::<Vec<_>>()
        );
        assert!(a.units_destroyed >= 10, "units died: {}", a.units_destroyed);
        assert!(
            a.buildings_destroyed > 0,
            "buildings fell: {}",
            a.buildings_destroyed
        );
        assert!(
            a.top_levels.iter().all(|&level| level >= BaseLevel(2)),
            "every AI raised its base: {:?}",
            a.top_levels
        );
    }

    /// Whether `player` has every building of `order` standing (a kind listed twice, twice)
    /// and every base level of it reached.
    fn has_build_order(world: &World, player: PlayerId, order: &[BuildStep]) -> bool {
        order.iter().all(|&step| match step {
            BuildStep::Building(kind) => {
                let wanted = (order.iter()).filter(|&&s| s == step).count();
                let standing = world
                    .buildings()
                    .iter()
                    .filter(|b| b.owner == player && b.kind == kind)
                    .count();
                standing >= wanted
            }
            BuildStep::BaseLevel(level) => world.base_level(player) >= level,
        })
    }

    /// M3-14: AI against AI on seeds 0 to 5 (the shipped data and starting setup), no AI that
    /// can build sits for a minute on the credits for any building of its build order while
    /// the order is unfinished. Seeds 1 and 2 used to start a base where nothing more fit, and
    /// its AI hoarded credits all game.
    #[test]
    fn no_ai_sits_on_credits_with_its_build_order_unfinished() {
        let (rules, config) = shipped();
        let costliest = config
            .build_order
            .iter()
            .filter_map(|&step| match step {
                BuildStep::Building(kind) => rules.building(kind)?.recipe.map(|r| r.cost),
                BuildStep::BaseLevel(level) => rules.level_upgrade(level).map(|u| u.cost),
            })
            .max()
            .expect("the build order has producible steps");
        let patience = TEN_MINUTES / 10;
        let mut stalls = Vec::new();
        for seed in 0..=5 {
            let mut world = game_setup::start(seed, &rules).world;
            let mut ais: Vec<Ai> = (0..PLAYERS)
                .map(|p| Ai::new(PlayerId(p), config.clone()))
                .collect();
            let mut waiting = [0u64; PLAYERS as usize];
            let mut finished = [false; PLAYERS as usize];
            for tick in 0..SOAK_TICKS {
                let commands: Vec<Command> =
                    ais.iter_mut().flat_map(|ai| ai.think(&world)).collect();
                world.step(&commands);
                for p in 0..PLAYERS {
                    let player = PlayerId(p);
                    let done = has_build_order(&world, player, &config.build_order);
                    finished[usize::from(p)] |= done;
                    let can_build = (world.buildings().iter())
                        .any(|b| b.owner == player && rules.is_builder(b.kind));
                    let idle = &mut waiting[usize::from(p)];
                    *idle = if !done && can_build && world.credits(player) >= costliest {
                        *idle + 1
                    } else {
                        0
                    };
                    if *idle == patience {
                        stalls.push(format!(
                            "seed {seed}, player {p}, tick {tick}: {}",
                            summary(&world)
                        ));
                    }
                }
            }
            println!(
                "seed {seed}: build order finished {finished:?}, waves {:?}: {}",
                ais.iter().map(Ai::waves_sent).collect::<Vec<_>>(),
                summary(&world)
            );
            // M3-15 checked here that seed 3's player 0, which used to start with no ore of its
            // own, finishes its build order. Since M3-18 its base stands near the centre, 23
            // tiles from the enemy's, and it loses the opening tank fight; that every player
            // starts with ore of its own is `game_setup`'s `every_players_nearest_ore_is_its_own`.
        }
        assert!(stalls.is_empty(), "AIs stalled:\n{}", stalls.join("\n"));
    }

    /// Ten minutes of game time.
    const TEN_MINUTES: u64 = 10 * 60 * 20;

    #[test]
    fn the_ai_beats_a_passive_player() {
        let (rules, config) = shipped();
        for seed in [
            0,
            game_setup::next_seed(0),
            game_setup::next_seed(game_setup::next_seed(0)),
        ] {
            let mut world = game_setup::start(seed, &rules).world;
            let mut ais = [Ai::new(PlayerId(1), config.clone())];
            // Thirty minutes. Before M3-10 the third seed took about 23 of them: tanks below a
            // plateau rim were found last. Since chasers drive to the nearest spot they can
            // fire from, every seed is won in the first wave, in under four minutes.
            let ticks = play(&mut world, &mut ais, 3 * TEN_MINUTES, |_| Vec::new());
            println!(
                "seed {seed:#x}: {ticks} ticks, {} waves: {}",
                ais[0].waves_sent(),
                summary(&world)
            );
            assert_eq!(
                world.outcome(),
                Some(Outcome::Won(PlayerId(1))),
                "seed {seed:#x}: {}",
                summary(&world)
            );
        }
    }

    /// `start` (a world before its first step) with the players' sides swapped: player 0 gets
    /// player 1's buildings, units and credits and the other way round. Entities keep their id
    /// order, so only who owns them changes.
    fn with_sides_swapped(start: &World, seed: u64) -> World {
        let mut map = start.map().clone();
        for y in 0..map.height() {
            for x in 0..map.width() {
                map.set_blocked(x, y, false);
            }
        }
        let mut world = World::new(start.rules().clone(), map, seed);
        let other = |p: PlayerId| PlayerId(PLAYERS - 1 - p.0);
        for b in start.buildings() {
            world
                .spawn_building(other(b.owner), b.kind, b.origin)
                .expect("the site held this building before");
        }
        for u in start.units() {
            world.spawn_unit(other(u.owner), u.kind, u.pos);
        }
        for p in 0..PLAYERS {
            world.set_credits(other(PlayerId(p)), start.credits(PlayerId(p)));
        }
        world
    }

    /// #12: AI against AI on seeds 0 to 23, each played twice with the sides swapped, for up
    /// to twenty minutes; neither player wins clearly more than half the games decided (20 and
    /// 24 of 44). The site a player starts on decides most seeds whichever player holds it.
    /// Player 1 used to win more: the path queue served first come, first served, and player
    /// 1's AI thinks a tick before player 0's in every cycle, so when both sent tanks in the
    /// same cycle player 1's set off first. That showed over seeds 0 to 99 (player 1 won from
    /// both sides on 7 seeds, player 0 on 2; 7 and 8 with turns), not on these 24, so the
    /// queue's own test guards the cause: `players_take_turns_whatever_the_order_of_their_commands`.
    #[test]
    fn neither_player_wins_most_ai_games_from_both_sides() {
        let (rules, config) = shipped();
        let games: Vec<(u64, bool)> = (0..24)
            .flat_map(|seed| [(seed, false), (seed, true)])
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let outcomes = std::sync::Mutex::new(Vec::new());
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    while let Some(&(seed, swap)) =
                        games.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        let start = game_setup::start(seed, &rules).world;
                        let mut world = if swap {
                            with_sides_swapped(&start, seed)
                        } else {
                            start
                        };
                        let mut ais: Vec<Ai> = (0..PLAYERS)
                            .map(|p| Ai::new(PlayerId(p), config.clone()))
                            .collect();
                        play(&mut world, &mut ais, 2 * TEN_MINUTES, |_| Vec::new());
                        let line = format!("seed {seed}, swapped {swap}: {:?}", world.outcome());
                        let mut outcomes = outcomes.lock().expect("no game panicked");
                        outcomes.push((world.outcome(), line));
                    }
                });
            }
        });
        let outcomes = outcomes.into_inner().expect("no game panicked");
        let wins = |p| {
            let won = Some(Outcome::Won(PlayerId(p)));
            outcomes.iter().filter(|(o, _)| *o == won).count()
        };
        let (zero, one) = (wins(0), wins(1));
        let lines: Vec<&str> = outcomes.iter().map(|(_, line)| line.as_str()).collect();
        let report = format!("player 0 won {zero}, player 1 {one}:\n{}", lines.join("\n"));
        println!("{report}");
        let decided = zero + one;
        assert!(decided * 4 >= games.len() * 3, "most games end: {report}");
        assert!(
            zero.max(one) * 5 <= decided * 3,
            "neither wins over 60%: {report}"
        );
    }
}
