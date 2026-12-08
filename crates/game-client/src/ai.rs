//! Computer players in the client: each [`Ai`] of [`AiPlayers`] thinks before every tick and
//! its commands join the tick's, after the local player's (see `game_core::ai`).

use bevy::prelude::*;
use game_core::{Ai, AiConfig, PlayerId};

use crate::scenario::{LOCAL_PLAYER, PLAYERS};
use crate::sim::{PendingCommands, Sim, step_world};

/// The computer players, in player order.
#[derive(Resource, Default)]
pub struct AiPlayers(pub Vec<Ai>);

impl AiPlayers {
    /// An AI with `config` for every player of the starting setup but the local one.
    pub fn for_opponents(config: &AiConfig) -> AiPlayers {
        AiPlayers(opponents().map(|p| Ai::new(p, config.clone())).collect())
    }

    /// Fresh AIs for the same players (a new world: R).
    pub fn restart(&mut self) {
        for ai in &mut self.0 {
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
    for ai in &mut ais.0 {
        pending.0.extend(ai.think(world));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario;
    use game_core::{Command, Outcome, World};

    fn shipped() -> (game_core::Rules, AiConfig) {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let ai = game_data::load_shipped_ai(&rules).expect("shipped ai");
        (rules, ai)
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
        let (rules, config) = shipped();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, crate::sim::SimPlugin, AiPlugin))
            .insert_resource(Sim::new(scenario::start(0, rules), 0))
            .insert_resource(AiPlayers::for_opponents(&config));
        assert_eq!(app.world().resource::<AiPlayers>().0.len(), 1);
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
        outcome: Option<Outcome>,
    }

    /// Every player played by the AI on the shipped data, from the starting setup of `seed`,
    /// for [`SOAK_TICKS`] ticks (on past an outcome: a finished game keeps stepping).
    fn soak(seed: u64, rules: &game_core::Rules, config: &AiConfig) -> SoakRun {
        let mut world = scenario::start(seed, rules.clone());
        let mut ais: Vec<Ai> = (0..PLAYERS)
            .map(|p| Ai::new(PlayerId(p), config.clone()))
            .collect();
        let mut run = SoakRun {
            trace: Vec::with_capacity(SOAK_TICKS),
            commands: Vec::with_capacity(SOAK_TICKS),
            ais: Vec::new(),
            units_destroyed: 0,
            buildings_destroyed: 0,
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
            for event in world.events() {
                match event {
                    game_core::Event::UnitDestroyed { .. } => run.units_destroyed += 1,
                    game_core::Event::BuildingDestroyed { .. } => run.buildings_destroyed += 1,
                    game_core::Event::PlayerDefeated { .. } => {}
                }
            }
        }
        run.outcome = world.outcome();
        println!(
            "soak seed {seed:#x}: {} units and {} buildings destroyed, waves {:?}, outcome {:?}: {}",
            run.units_destroyed,
            run.buildings_destroyed,
            ais.iter().map(Ai::waves).collect::<Vec<_>>(),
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
        let seed = 5;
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
            a.ais.iter().all(|ai| ai.waves() > 0),
            "every AI attacked at least once: {:?}",
            a.ais.iter().map(Ai::waves).collect::<Vec<_>>()
        );
        assert!(a.units_destroyed >= 10, "units died: {}", a.units_destroyed);
        assert!(
            a.buildings_destroyed > 0,
            "buildings fell: {}",
            a.buildings_destroyed
        );
    }

    /// Ten minutes of game time.
    const TEN_MINUTES: u64 = 10 * 60 * 20;

    #[test]
    fn the_ai_beats_a_passive_player() {
        let (rules, config) = shipped();
        for seed in [
            0,
            scenario::next_seed(0),
            scenario::next_seed(scenario::next_seed(0)),
        ] {
            let mut world = scenario::start(seed, rules.clone());
            let mut ais = [Ai::new(PlayerId(1), config.clone())];
            let ticks = play(&mut world, &mut ais, 2 * TEN_MINUTES, |_| Vec::new());
            println!(
                "seed {seed:#x}: {ticks} ticks, {} waves: {}",
                ais[0].waves(),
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
}
