//! The simulation inside Bevy: the `game-core` [`World`] as a resource, stepped at the fixed
//! tick rate.
//!
//! Bevy's ECS is only a view of the simulation. Systems read [`Sim`]; the only thing that
//! changes it is [`World::step`], fed from [`PendingCommands`].

use bevy::prelude::*;
use game_core::{Building, Command, Event, Fx, FxVec, PlayerId, TICKS_PER_SECOND, World};

/// The player at this computer: the only one whose units can be selected and ordered.
pub const LOCAL_PLAYER: PlayerId = PlayerId(0);

/// The simulation. Read it freely; it changes only by [`Sim::step`] (the game's
/// `step_world`, the designer's test fight), by [`Sim::replace`]: starting over with a fresh
/// world (a new map), and, in the map editor, by [`Sim::show_edit`]: the same map edited.
#[derive(Resource)]
pub struct Sim {
    world: World,
    seed: u64,
    generation: u32,
    revision: u32,
    pieces_revision: u32,
}

impl Sim {
    /// Wraps `world`, made from `seed` (shown on the debug overlay).
    pub fn new(world: World, seed: u64) -> Sim {
        Sim {
            world,
            seed,
            generation: 0,
            revision: 0,
            pieces_revision: 0,
        }
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    /// The seed the world and its map were made from.
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Counts [`Sim::replace`] calls, so views of the world know to start over.
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// Whether the world was replaced since `seen`, the [`Sim::generation`] a view last drew
    /// (`None`: nothing drawn yet). Records the current generation in `seen`, so the next call
    /// says `false` until the world is replaced again.
    pub fn world_replaced(&self, seen: &mut Option<u32>) -> bool {
        seen.replace(self.generation) != Some(self.generation)
    }

    /// Starts over with a fresh `world` made from `seed`. Not a change to the running
    /// simulation: a new game, which views (terrain, units) rebuild from scratch.
    pub fn replace(&mut self, world: World, seed: u64) {
        self.world = world;
        self.seed = seed;
        self.generation += 1;
    }

    /// Runs one tick of the world with `commands` ([`World::step`]).
    pub fn step(&mut self, commands: &[Command]) {
        self.world.step(commands);
    }

    /// Counts [`Sim::show_edit`] calls, so views redraw what an edit changed.
    pub fn revision(&self) -> u32 {
        self.revision
    }

    /// Counts [`Sim::show_edit`] calls that changed the buildings or units: their views draw
    /// them all again (an edited world numbers them afresh, so ids do not follow them).
    pub fn pieces_revision(&self) -> u32 {
        self.pieces_revision
    }

    /// Whether the buildings and units were replaced since `seen` (`None`: nothing drawn yet):
    /// by a new world, or by an edit that changed them ([`Sim::pieces_revision`]). Their views
    /// then draw them all again. Records the current state in `seen`, like
    /// [`Sim::world_replaced`].
    pub fn pieces_replaced(&self, seen: &mut PiecesSeen) -> bool {
        let now = (self.generation, self.pieces_revision);
        seen.replace(now) != Some(now)
    }

    /// The map editor only, which never steps the world: shows `world`, a fresh world on the
    /// edited map of the same size. Views keep what they drew and redraw only what differs
    /// (the terrain re-meshes the chunks an edit reaches; buildings and units are drawn again
    /// if any of them changed: [`Sim::pieces_revision`]), unlike [`Sim::replace`].
    pub fn show_edit(&mut self, world: World) {
        debug_assert_eq!(
            (world.map().width(), world.map().height()),
            (self.world.map().width(), self.world.map().height()),
            "an edit keeps the map's size; a new size is a new world"
        );
        if world.buildings() != self.world.buildings() || world.units() != self.world.units() {
            self.pieces_revision += 1;
        }
        self.world = world;
        self.revision += 1;
    }
}

/// The buildings and units a view last drew, for [`Sim::pieces_replaced`]: the
/// [`Sim::generation`] and [`Sim::pieces_revision`], `None` before the first drawing.
pub type PiecesSeen = Option<(u32, u32)>;

/// The sim's events from the ticks run this frame (none, one or several), in order. Emptied
/// in `First`, filled in `FixedUpdate`, read by effects in `Update`.
#[derive(Resource, Default)]
pub struct SimEvents(pub Vec<Event>);

/// Commands issued since the last tick; the next tick executes and clears them.
#[derive(Resource, Default)]
pub struct PendingCommands(pub Vec<Command>);

/// Steps the [`Sim`] in `FixedUpdate` at [`TICKS_PER_SECOND`].
///
/// Bevy's fixed timestep is the accumulator: it collects virtual time (scaled by the game
/// speed, see [`speed`](crate::input::speed)) and runs one tick per 1/20 s of it. What is left over,
/// [`Time::<Fixed>::overstep_fraction`], is how far rendering is between the last two ticks
/// (see [`units`](crate::view::units)).
pub struct SimPlugin;

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_hz(f64::from(TICKS_PER_SECOND)))
            .init_resource::<PendingCommands>()
            .init_resource::<SimEvents>()
            .add_systems(First, |mut events: ResMut<SimEvents>| events.0.clear())
            .add_systems(FixedUpdate, step_world);
    }
}

pub(crate) fn step_world(
    mut sim: ResMut<Sim>,
    mut pending: ResMut<PendingCommands>,
    mut events: ResMut<SimEvents>,
) {
    let commands = std::mem::take(&mut pending.0);
    sim.step(&commands);
    events.0.extend_from_slice(sim.world.events());
}

/// The ground height in steps under the map point `p` in tile units, as the simulation sees
/// it. Converting a float position into fixed point is the input side of the float/fixed
/// boundary, so this is allowed in the client.
pub fn ground_steps(world: &World, p: Vec2) -> f32 {
    from_fx(world.map().height_at(to_fx_vec(p)))
}

/// A map point in tile units as a fixed-point position: the input side of the float/fixed
/// boundary (a command's target is the shared truth once built).
pub fn to_fx_vec(p: Vec2) -> FxVec {
    FxVec::new(to_fx(p.x), to_fx(p.y))
}

/// A fixed-point position as a map point in tile units, for rendering.
pub fn to_vec2(p: FxVec) -> Vec2 {
    Vec2::new(from_fx(p.x), from_fx(p.y))
}

/// The map point (tile units) at the centre of tile (`x`, `y`), for rendering.
pub fn tile_centre(x: i32, y: i32) -> Vec2 {
    #[expect(clippy::cast_precision_loss, reason = "tile coordinates on a map")]
    Vec2::new(x as f32 + 0.5, y as f32 + 0.5)
}

/// Rounds to the nearest fixed-point value; saturates far outside any map.
#[expect(
    clippy::cast_possible_truncation,
    reason = "saturating float-to-int cast is the intent"
)]
fn to_fx(v: f32) -> Fx {
    Fx::from_raw((v * ONE).round() as i32)
}

/// A fixed-point length or coordinate (tile units) as a float, for rendering.
#[expect(clippy::cast_precision_loss, reason = "for rendering only")]
pub fn from_fx(v: Fx) -> f32 {
    v.raw() as f32 / ONE
}

/// `Fx::ONE` as a float.
const ONE: f32 = (1u32 << Fx::FRAC_BITS) as f32;

/// `player`'s armed buildings, in id order.
pub fn armed_buildings(world: &World, player: PlayerId) -> impl Iterator<Item = &Building> {
    let rules = world.rules();
    world.buildings().iter().filter(move |b| {
        b.owner == player && rules.building(b.kind).is_some_and(|t| t.weapon.is_some())
    })
}

/// Game time at `tick` as `m:ss`, or `h:mm:ss` past the hour.
pub fn clock(tick: u64) -> String {
    let seconds = tick / u64::from(TICKS_PER_SECOND);
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Ticks as seconds of game time.
#[expect(clippy::cast_precision_loss, reason = "game ticks stay far below 2^24")]
pub fn ticks_to_seconds(ticks: i64) -> f32 {
    ticks as f32 / TICKS_PER_SECOND as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_core::Map;

    #[test]
    fn ground_steps_follows_the_map() {
        let mut map = Map::new(4, 4);
        map.set_corner_height(2, 2, 4);
        let world = World::new(game_core::Rules::default(), map, 1);
        assert_eq!(ground_steps(&world, Vec2::new(2.0, 2.0)), 4.0);
        assert_eq!(ground_steps(&world, Vec2::new(0.5, 0.5)), 0.0);
        assert_eq!(ground_steps(&world, Vec2::new(1.5, 1.5)), 1.0);
        assert_eq!(ground_steps(&world, Vec2::new(2.5, 2.0)), 2.0);
        // Off the map: the nearest map point.
        assert_eq!(ground_steps(&world, Vec2::new(-100.0, 1e9)), 0.0);
    }

    #[test]
    fn the_clock_counts_game_seconds() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(19), "0:00");
        assert_eq!(clock(20 * 75), "1:15");
        assert_eq!(clock(20 * 3725), "1:02:05");
    }

    #[test]
    fn positions_convert_both_ways() {
        let p = Vec2::new(12.25, -3.5);
        assert_eq!(to_vec2(to_fx_vec(p)), p);
        assert_eq!(
            to_fx_vec(Vec2::new(1.5, 2.0)),
            FxVec::new(Fx::from_ratio(3, 2), Fx::from_int(2))
        );
    }

    #[test]
    fn a_tick_consumes_the_pending_commands() {
        use bevy::ecs::system::RunSystemOnce;
        let mut app = App::new();
        app.add_plugins(SimPlugin).insert_resource(Sim::new(
            World::new(game_core::Rules::default(), Map::new(4, 4), 1),
            1,
        ));
        app.world_mut()
            .resource_mut::<PendingCommands>()
            .0
            .push(Command::move_to(
                PlayerId(0),
                Vec::new(),
                FxVec::new(Fx::ONE, Fx::ONE),
            ));
        app.world_mut().run_system_once(step_world).expect("run");
        assert_eq!(app.world().resource::<Sim>().world().tick(), 1);
        assert!(app.world().resource::<PendingCommands>().0.is_empty());
    }
}
