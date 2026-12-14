//! Draws the simulation's units: one model per [`World`] unit, placed between ticks.
//!
//! # Interpolation
//! The sim moves units in 20 steps per second of game time; drawing them only where the last
//! tick left them would make motion judder at any refresh rate. Each frame a unit is drawn at
//! `prev_pos + (pos - prev_pos) × overstep`, where `overstep`
//! ([`Time::<Fixed>::overstep_fraction`]) is how much of the next tick's time has already passed.
//! So the drawn position is a continuous, linear function of time (one tick behind the sim),
//! whatever the frame rate.
//!
//! # Height and facing
//! Height is the sim's ground under the drawn position ([`crate::terrain::ground_height`]); the
//! model tilts with the ground's slope (ramps). Units have no heading in the sim, so it is
//! derived here from the last tick's movement and eased (game time, so turning pauses with
//! the game).
//!
//! # Turrets
//! A unit's turret turns toward what it aims at ([`game_core::Unit::aim`]), and back to the
//! front when it aims at nothing, at `TURRET_RATE` (game time).
//!
//! The model comes from the unit's kind and its colour from its owner, through the
//! [`Roster`].

use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use game_core::{Target, UnitId, World};

use crate::fog::{self, Fog};
use crate::models::{LibrarySet, ModelLibrary, Roster, TurretYaw, spawn_model};
use crate::sim::{self, PiecesSeen, Sim};
use crate::terrain::{self};

/// How fast a unit's drawn heading turns toward its movement, in radians per second of game
/// time.
const TURN_RATE: f32 = 7.0;
/// How fast a turret turns, in radians per second of game time.
const TURRET_RATE: f32 = 5.0;
/// Heading of new units: facing south, toward the default camera.
const START_YAW: f32 = std::f32::consts::PI;
/// Half the distance over which the ground's slope is measured for a unit's tilt, in tiles.
const TILT_REACH: f32 = 0.35;

/// Draws the sim's units with the models the [`Roster`] gives them (inserted with the model
/// recipes by [`scene`](crate::app::scene)).
pub struct UnitsPlugin;

impl Plugin for UnitsPlugin {
    fn build(&self, app: &mut App) {
        app.configure_sets(Update, UnitsSet.after(LibrarySet))
            .add_systems(Update, sync_units.in_set(UnitsSet))
            .add_systems(
                PostUpdate,
                hide_units.before(VisibilitySystems::VisibilityPropagate),
            );
    }
}

/// Places the unit models; systems that follow units (selection rings) run after it.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnitsSet;

/// On a unit model's root: which sim unit it shows, and its drawn heading.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct UnitView {
    pub id: UnitId,
    /// Radians about +Y; 0 faces north (-Z, map -y).
    pub yaw: f32,
    /// The turret's heading on the map, like `yaw`.
    pub turret: f32,
}

/// Where a unit is drawn on the map (tile units) between its last two tick positions;
/// `alpha` 0 is the previous tick, 1 the latest.
pub fn interpolate(prev: Vec2, pos: Vec2, alpha: f32) -> Vec2 {
    prev.lerp(pos, alpha.clamp(0.0, 1.0))
}

/// The heading (radians about +Y, models face -Z) that faces along the map direction `dir`
/// (x east, y south); `None` for no movement.
pub fn facing_yaw(dir: Vec2) -> Option<f32> {
    (dir.length_squared() > 1e-12).then(|| (-dir.x).atan2(-dir.y))
}

/// Turns `yaw` toward `target` the short way round, by at most `max_step` radians.
pub fn turn_towards(yaw: f32, target: f32, max_step: f32) -> f32 {
    let diff = (target - yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI;
    if diff.abs() <= max_step {
        target
    } else {
        yaw + max_step.copysign(diff)
    }
}

/// The ground's up direction at map point `p` from heights (world units) `reach` tiles either
/// side of it.
pub fn ground_normal(height: impl Fn(Vec2) -> f32, p: Vec2, reach: f32) -> Vec3 {
    let dx = height(p + Vec2::X * reach) - height(p - Vec2::X * reach);
    let dz = height(p + Vec2::Y * reach) - height(p - Vec2::Y * reach);
    Vec3::new(-dx, 2.0 * reach, -dz).normalize()
}

/// A unit's model placement at map point `p` with heading `yaw`, tilted with the ground.
pub fn placement(world: &World, p: Vec2, yaw: f32) -> Transform {
    let height = |q: Vec2| terrain::ground_height(world, q);
    let up = ground_normal(height, p, TILT_REACH);
    Transform::from_xyz(p.x, height(p), p.y)
        .with_rotation(Quat::from_rotation_arc(Vec3::Y, up) * Quat::from_rotation_y(yaw))
}

/// Keeps one model per sim unit, placed between ticks: spawns models for new units, removes
/// those of units that are gone (all of them when the world was replaced) and places the rest.
#[expect(
    clippy::too_many_arguments,
    reason = "a Bevy system: one parameter per resource it reads"
)]
fn sync_units(
    mut commands: Commands,
    sim: Res<Sim>,
    roster: Res<Roster>,
    library: Option<Res<ModelLibrary>>,
    fixed: Res<Time<Fixed>>,
    time: Res<Time<Virtual>>,
    mut views: Query<(Entity, &mut UnitView, &mut Transform, &mut TurretYaw)>,
    mut drawn: Local<PiecesSeen>,
) {
    let Some(library) = library else {
        return;
    };
    let world = sim.world();
    // A new world, or units changed in the editor: all drawn again.
    let fresh = sim.pieces_replaced(&mut drawn);
    let alpha = fixed.overstep_fraction();
    let max_turn = TURN_RATE * time.delta_secs();

    let mut shown = Vec::new();
    for (entity, mut view, mut transform, mut turret) in &mut views {
        let unit = if fresh { None } else { world.unit(view.id) };
        let Some(unit) = unit else {
            commands.entity(entity).despawn();
            continue;
        };
        shown.push(view.id);
        let (prev, pos) = (sim::to_vec2(unit.prev_pos), sim::to_vec2(unit.pos));
        if let Some(target) = facing_yaw(pos - prev) {
            view.yaw = turn_towards(view.yaw, target, max_turn);
        }
        let drawn = interpolate(prev, pos, alpha);
        *transform = placement(world, drawn, view.yaw);
        let aim = unit
            .aim
            .and_then(|t| world.target_point(t, unit.pos))
            .and_then(|p| facing_yaw(sim::to_vec2(p) - drawn))
            .unwrap_or(view.yaw);
        view.turret = turn_towards(view.turret, aim, TURRET_RATE * time.delta_secs());
        let relative = view.turret - view.yaw;
        if (turret.0 - relative).abs() > 1e-4 {
            turret.0 = relative;
        }
    }
    shown.sort_unstable();

    for unit in world.units() {
        if shown.binary_search(&unit.id).is_ok() {
            continue;
        }
        let (model, team) = (roster.model(unit.kind), Roster::team(unit.owner));
        let (prev, pos) = (sim::to_vec2(unit.prev_pos), sim::to_vec2(unit.pos));
        let yaw = facing_yaw(pos - prev).unwrap_or(START_YAW);
        let at = placement(world, interpolate(prev, pos, alpha), yaw);
        let entity = spawn_model(&mut commands, &library, model, team, at);
        commands.entity(entity).insert(UnitView {
            id: unit.id,
            yaw,
            turret: yaw,
        });
    }
}

/// Hides enemy units the local player does not see (also from picking, which skips hidden
/// units). Runs after the frame's spawns, so a new unit never shows for a frame.
fn hide_units(
    sim: Res<Sim>,
    fog: Option<Res<Fog>>,
    mut units: Query<(&UnitView, &mut Visibility)>,
) {
    let world = sim.world();
    for (view, mut visibility) in &mut units {
        let seen = fog::sees(fog.as_deref(), world, Target::Unit(view.id));
        visibility.set_if_neq(if seen {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, PI};

    use bevy::ecs::system::RunSystemOnce;
    use game_core::{FxVec, Map, PlayerId};

    use super::*;
    use crate::models::{Model, ModelRecipes, ModelsPlugin, TeamColour};

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn interpolates_between_ticks() {
        let (a, b) = (Vec2::new(1.0, 2.0), Vec2::new(2.0, 2.5));
        assert_eq!(interpolate(a, b, 0.0), a);
        assert_eq!(interpolate(a, b, 1.0), b);
        assert_eq!(interpolate(a, b, 0.25), Vec2::new(1.25, 2.125));
        // A frame can see a full tick's overstep only by rounding; never beyond the ends.
        assert_eq!(interpolate(a, b, 1.5), b);
    }

    /// Runs Bevy's fixed-timestep accumulator by hand with frames of `frame` seconds: a unit
    /// moving `speed` tiles per tick is drawn exactly where a unit moving continuously one
    /// tick behind would be, at every frame: smooth at any refresh rate.
    fn drawn_motion_is_linear_in_time(frame: f64) {
        let tick = 1.0 / 20.0;
        let speed = 0.125;
        let (mut prev, mut pos) = (0.0f64, 0.0f64);
        let (mut accumulated, mut time) = (0.0f64, 0.0f64);
        for _ in 0..500 {
            time += frame;
            accumulated += frame;
            while accumulated >= tick {
                accumulated -= tick;
                prev = pos;
                pos += speed;
            }
            let alpha = (accumulated / tick) as f32;
            let drawn = interpolate(
                Vec2::new(prev as f32, 0.0),
                Vec2::new(pos as f32, 0.0),
                alpha,
            );
            let expected = (speed * (time / tick - 1.0)).max(0.0);
            assert!(
                (f64::from(drawn.x) - expected).abs() < 1e-3,
                "frame {frame}: t {time} drawn {} expected {expected}",
                drawn.x
            );
        }
    }

    #[test]
    fn smooth_at_60_144_and_uneven_refresh_rates() {
        for hz in [30.0, 60.0, 144.0, 165.0, 240.0, 47.3] {
            drawn_motion_is_linear_in_time(1.0 / hz);
        }
    }

    #[test]
    fn facing_follows_the_map_direction() {
        // North is map -y, the model's forward (-Z).
        assert!(close(facing_yaw(Vec2::NEG_Y).unwrap(), 0.0));
        // Rotating -Z by the yaw about +Y must give the direction.
        for dir in [Vec2::X, Vec2::Y, Vec2::new(-1.0, 0.5), Vec2::new(0.3, -2.0)] {
            let yaw = facing_yaw(dir).unwrap();
            let forward = Quat::from_rotation_y(yaw) * Vec3::NEG_Z;
            let want = dir.normalize();
            assert!(
                close(forward.x, want.x) && close(forward.z, want.y),
                "{dir}"
            );
        }
        assert_eq!(facing_yaw(Vec2::ZERO), None);
    }

    #[test]
    fn turning_takes_the_short_way_and_stops_on_target() {
        assert!(close(turn_towards(0.0, 1.0, 0.25), 0.25));
        assert!(close(turn_towards(0.0, -1.0, 0.25), -0.25));
        assert!(close(turn_towards(0.9, 1.0, 0.25), 1.0));
        // From just left of south to just right of it: across ±π, not the long way.
        let yaw = turn_towards(PI - 0.1, -PI + 0.1, 0.05);
        assert!(close(yaw, PI - 0.05), "{yaw}");
        // A full turn in steps reaches the target exactly.
        let mut yaw = 0.0;
        for _ in 0..100 {
            yaw = turn_towards(yaw, PI, 0.1);
        }
        assert_eq!(yaw, PI);
        assert!(close(turn_towards(0.0, FRAC_PI_2, 10.0), FRAC_PI_2));
    }

    #[test]
    fn tilts_with_the_slope() {
        assert_eq!(ground_normal(|_| 3.0, Vec2::ZERO, 0.5), Vec3::Y);
        // Rising toward +x by 1 per tile: the normal leans toward -x at 45°.
        let n = ground_normal(|p: Vec2| p.x, Vec2::ZERO, 0.5);
        assert!(close(n.x, -n.y) && close(n.z, 0.0) && n.y > 0.0, "{n}");
        // Rising toward map +y (world +Z).
        let n = ground_normal(|p: Vec2| 0.5 * p.y, Vec2::ZERO, 0.5);
        assert!(n.z < 0.0 && close(n.x, 0.0), "{n}");
    }

    fn app(world: World, roster: Roster) -> App {
        app_with(world, roster, ModelRecipes::load_shipped().unwrap())
    }

    fn app_with(world: World, roster: Roster, recipes: ModelRecipes) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<fog::FoggedMaterial>()
            .insert_resource(recipes)
            .add_plugins((ModelsPlugin, UnitsPlugin))
            .insert_resource(Sim::new(world, 0))
            .insert_resource(roster);
        app.update();
        app.update();
        app
    }

    fn views(app: &mut App) -> Vec<(UnitView, Model, Transform)> {
        let mut out = app
            .world_mut()
            .run_system_once(|q: Query<(&UnitView, &Model, &Transform)>| {
                q.iter().map(|(v, m, t)| (*v, *m, *t)).collect::<Vec<_>>()
            })
            .expect("query");
        out.sort_by_key(|(v, _, _)| v.id);
        out
    }

    #[test]
    fn a_unit_type_added_in_data_shows_with_its_own_model() {
        // A new unit needs an entry in units.ron and a recipe in models.ron, no code.
        use crate::models::recipe::{self, MODELS_FILE};

        let dir = game_data::find_data_dir().unwrap();
        let read = |name| std::fs::read_to_string(dir.join(name)).unwrap();
        // The shipped files with a scout added to each, as values.
        let mut units = game_data::parse_units(&read(game_data::UNITS_FILE)).unwrap();
        let scout = game_data::parse_units(
            r#"(units: [(name: "scout", speed: "4", health: 80, armour: "heavy", sight: 9)])"#,
        )
        .expect("a scout");
        units.units.extend(scout.units);
        let rules = game_data::to_rules(
            &units,
            &game_data::parse_buildings(&read(game_data::BUILDINGS_FILE)).unwrap(),
            &game_data::parse_weapons(&read(game_data::WEAPONS_FILE)).unwrap(),
        )
        .expect("rules with a scout");
        let mut models = recipe::parse_file(&read(MODELS_FILE)).unwrap();
        let scout = recipe::parse_file(
            r#"(colours: {}, models: [
                (name: "scout", ring: 0.4, parts: [(name: Body, shapes: [
                    (form: Box(size: (0.4, 0.2, 0.6)), at: (0.0, 0.1, 0.0), paint: "team"),
                ])]),
            ])"#,
        )
        .expect("a scout model");
        models.models.extend(scout.models);
        let recipes = ModelRecipes::new(models).expect("recipes with a scout");
        let roster = Roster::new(&rules, &recipes);
        let scout = rules.unit_kind("scout").unwrap();
        let tank = rules.unit_kind("tank").unwrap();
        let mut world = World::new(rules, Map::new(8, 8), 0);
        world.spawn_unit(PlayerId(0), scout, FxVec::tile_center(2, 3));
        world.spawn_unit(PlayerId(0), tank, FxVec::tile_center(5, 5));
        let mut app = app_with(world, roster.clone(), recipes);
        let shown = views(&mut app);
        assert_eq!(shown[0].1.kind, roster.model(scout));
        assert_ne!(roster.model(scout), roster.model(tank));
        assert_eq!(shown[0].1.ring, 0.4);
        assert_eq!(shown[1].1.ring, 0.62);
    }

    #[test]
    fn one_model_per_unit_with_its_look_rebuilt_for_a_new_world() {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let recipes = ModelRecipes::load_shipped().unwrap();
        let roster = Roster::new(&rules, &recipes);
        let (tank, harvester) = (
            rules.unit_kind("tank").unwrap(),
            rules.unit_kind("harvester").unwrap(),
        );
        let mut world = World::new(rules.clone(), Map::new(8, 8), 0);
        let a = world.spawn_unit(PlayerId(0), tank, FxVec::tile_center(2, 3));
        world.spawn_unit(PlayerId(1), harvester, FxVec::tile_center(5, 5));
        let mut app = app(world, roster.clone());
        let shown = views(&mut app);
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].0.id, a);
        assert_eq!(shown[0].1.kind, roster.model(tank));
        assert_eq!(shown[0].1.team, TeamColour::Blue);
        assert_eq!(shown[1].1.kind, roster.model(harvester));
        assert_ne!(roster.model(tank), roster.model(harvester));
        assert_eq!(shown[1].1.team, TeamColour::Red);
        assert!(close(shown[0].2.translation.x, 2.5) && close(shown[0].2.translation.z, 3.5));

        // A new world: the old models go, the new world's come.
        let mut world = World::new(rules, Map::new(8, 8), 0);
        world.spawn_unit(PlayerId(0), tank, FxVec::tile_center(7, 7));
        app.world_mut().resource_mut::<Sim>().replace(world, 1);
        app.update();
        app.update();
        let shown = views(&mut app);
        assert_eq!(shown.len(), 1);
        assert!(close(shown[0].2.translation.x, 7.5));
    }

    #[test]
    fn enemies_out_of_sight_are_hidden_while_the_fog_is_on() {
        let rules = game_data::load_shipped_rules().expect("shipped data");
        let roster = Roster::new(&rules, &ModelRecipes::load_shipped().unwrap());
        let tank = rules.unit_kind("tank").unwrap();
        let mut world = World::new(rules, Map::new(48, 48), 0);
        let own = world.spawn_unit(PlayerId(0), tank, FxVec::tile_center(4, 4));
        let near = world.spawn_unit(PlayerId(1), tank, FxVec::tile_center(6, 4));
        let far = world.spawn_unit(PlayerId(1), tank, FxVec::tile_center(40, 40));
        let mut app = app(world, roster);
        for (enabled, hidden) in [(true, vec![far]), (false, vec![])] {
            app.insert_resource(Fog { enabled });
            app.update();
            let mut views = app.world_mut().query::<(&UnitView, &Visibility)>();
            let mut found = Vec::new();
            for (view, visibility) in views.iter(app.world()) {
                assert!([own, near, far].contains(&view.id));
                if *visibility == Visibility::Hidden {
                    found.push(view.id);
                }
            }
            assert_eq!(found, hidden, "fog {enabled}");
        }
    }
}
