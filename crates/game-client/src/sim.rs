//! The simulation inside Bevy: the `game-core` [`World`] as a resource, stepped at the fixed
//! tick rate.
//!
//! Bevy's ECS is only a view of the simulation. Systems read [`Sim`]; the only thing that
//! changes it is [`World::step`], fed from [`PendingCommands`].

use bevy::prelude::*;
use game_core::{Command, Fx, FxVec, TICKS_PER_SECOND, World};

/// The simulation. Read it freely; never mutate it outside [`step_world`].
#[derive(Resource)]
pub struct Sim(World);

impl Sim {
    pub fn new(world: World) -> Sim {
        Sim(world)
    }

    pub fn world(&self) -> &World {
        &self.0
    }
}

/// Commands issued since the last tick; the next tick executes and clears them.
#[derive(Resource, Default)]
pub struct PendingCommands(pub Vec<Command>);

/// Steps the [`Sim`] in `FixedUpdate` at [`TICKS_PER_SECOND`].
///
/// Bevy's fixed timestep is the accumulator; interpolated rendering between ticks comes with
/// M1-12.
pub struct SimPlugin;

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_hz(f64::from(TICKS_PER_SECOND)))
            .init_resource::<PendingCommands>()
            .add_systems(FixedUpdate, step_world);
    }
}

fn step_world(mut sim: ResMut<Sim>, mut pending: ResMut<PendingCommands>) {
    let commands = std::mem::take(&mut pending.0);
    sim.0.step(&commands);
}

/// The ground height in steps under the map point `(x, y)` in tile units, as the simulation
/// sees it. Converting a float position into fixed point is the input side of the
/// float/fixed boundary, so this is allowed in the client.
pub fn ground_steps(world: &World, x: f32, y: f32) -> f32 {
    let height = world.map().height_at(FxVec::new(to_fx(x), to_fx(y)));
    from_fx(height)
}

/// Rounds to the nearest fixed-point value; saturates far outside any map.
#[expect(
    clippy::cast_possible_truncation,
    reason = "saturating float-to-int cast is the intent"
)]
fn to_fx(v: f32) -> Fx {
    Fx::from_raw((v * ONE).round() as i32)
}

#[expect(clippy::cast_precision_loss, reason = "for rendering only")]
fn from_fx(v: Fx) -> f32 {
    v.raw() as f32 / ONE
}

/// `Fx::ONE` as a float.
const ONE: f32 = (1u32 << Fx::FRAC_BITS) as f32;

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::Map;

    #[test]
    fn ground_steps_follows_the_map() {
        let mut map = Map::new(4, 4);
        map.set_corner_height(2, 2, 4);
        let world = World::new(map, 1);
        assert_eq!(ground_steps(&world, 2.0, 2.0), 4.0);
        assert_eq!(ground_steps(&world, 0.5, 0.5), 0.0);
        assert_eq!(ground_steps(&world, 1.5, 1.5), 1.0);
        assert_eq!(ground_steps(&world, 2.5, 2.0), 2.0);
        // Off the map: the nearest map point.
        assert_eq!(ground_steps(&world, -100.0, 1e9), 0.0);
    }

    #[test]
    fn a_tick_consumes_the_pending_commands() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        app.add_plugins(SimPlugin)
            .insert_resource(Sim::new(World::new(Map::new(4, 4), 1)));
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .0
            .push(Command::Move {
                units: Vec::new(),
                target: FxVec::new(Fx::ONE, Fx::ONE),
            });
        app.world_mut().run_system_once(step_world).expect("run");
        assert_eq!(app.world().resource::<Sim>().world().tick(), 1);
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
    }
}
