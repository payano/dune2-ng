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
    use game_core::{Command, World};

    fn shipped() -> (game_core::Rules, AiConfig) {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let ai = game_data::load_shipped_ai(&rules).expect("shipped ai");
        (rules, ai)
    }

    /// Whether `player` still owns a building.
    fn standing(world: &World, player: PlayerId) -> bool {
        world.buildings().iter().any(|b| b.owner == player)
    }

    /// Runs `world` with `ais` (and `extra` commands per tick for the others) for up to
    /// `ticks`, stopping once a player has no buildings left; returns the ticks run.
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
            if (0..PLAYERS).any(|p| !standing(world, PlayerId(p))) {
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
            assert!(
                !standing(&world, LOCAL_PLAYER),
                "seed {seed:#x}: {}",
                summary(&world)
            );
            assert!(standing(&world, PlayerId(1)));
        }
    }
}
