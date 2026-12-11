//! The client's side of the starting setup ([`game_setup`]): telling what the setup noted, and
//! R, which starts over on a new random map.

use bevy::prelude::*;
use game_setup::{Note, next_seed};

use crate::app::ai::AiPlayers;
use crate::sim::{PendingCommands, Sim};

/// Key that starts over on a new random map.
pub const NEW_MAP_KEY: KeyCode = KeyCode::KeyR;

/// Logs what a setup noted: what a player went without as a warning, the rest as info.
pub fn log_notes(notes: &[Note]) {
    for note in notes {
        if note.is_warning() {
            warn!("{note}");
        } else {
            info!("{note}");
        }
    }
}

/// R: [`restart_on_new_map`].
pub fn restart_on_key(
    keys: Res<ButtonInput<KeyCode>>,
    mut sim: ResMut<Sim>,
    mut pending: ResMut<PendingCommands>,
    mut ais: Option<ResMut<AiPlayers>>,
) {
    if keys.just_pressed(NEW_MAP_KEY) {
        restart_on_new_map(&mut sim, &mut pending, ais.as_deref_mut());
    }
}

/// A fresh world on a new random map ([`next_seed`]) with the same rules, storms on or off as
/// before, and the starting setup, and fresh computer players. Orders not yet executed belong
/// to the old world and are dropped.
pub fn restart_on_new_map(
    sim: &mut Sim,
    pending: &mut PendingCommands,
    ais: Option<&mut AiPlayers>,
) {
    let seed = next_seed(sim.seed());
    let mut started = game_setup::start(seed, sim.world().rules());
    started.world.set_storms(sim.world().storms_on());
    info!("new map from seed {seed:#018x}");
    log_notes(&started.notes);
    sim.replace(started.world, seed);
    pending.0.clear();
    if let Some(ais) = ais {
        ais.restart();
    }
}

#[cfg(test)]
mod tests {
    use game_core::{FxVec, Map, Rules, World};

    use super::*;
    use crate::sim::LOCAL_PLAYER;

    fn rules() -> Rules {
        game_data::load_shipped_rules().expect("shipped data loads")
    }

    fn stormy(mut world: World) -> World {
        world.set_storms(true);
        world
    }

    #[test]
    fn r_starts_over_on_the_next_seed() {
        use game_core::{Command, UnitId};

        use crate::sim::SimPlugin;

        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(SimPlugin)
            .insert_resource(Sim::new(stormy(World::new(rules(), Map::new(4, 4), 0)), 0))
            .init_resource::<ButtonInput<KeyCode>>()
            .add_systems(Update, restart_on_key);
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .0
            .push(Command::move_to(
                LOCAL_PLAYER,
                vec![UnitId(0)],
                FxVec::tile_center(1, 1),
            ));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(NEW_MAP_KEY);
        app.update();
        let sim = app.world().resource::<Sim>();
        assert_eq!(sim.generation(), 1);
        assert_eq!(sim.seed(), next_seed(0));
        assert!(sim.world().storms_on(), "kept from the old world");
        assert_eq!(
            sim.world().checksum(),
            stormy(game_setup::start(next_seed(0), &rules()).world).checksum()
        );
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
    }
}
