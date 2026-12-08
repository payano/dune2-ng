//! Low-poly models built in code from primitives (M1-24).
//!
//! # The model interface
//! Everything outside this module sees models only through:
//! - [`ModelKind`]: which model (tank, harvester, ...), and [`TeamColor`]: whose.
//! - [`spawn_model`]: spawns a model from the [`ModelLibrary`] as a hierarchy. The root
//!   carries [`Model`] and the placement on the map; each child is a named part
//!   ([`PartName`]), mounted where the model's [`Blueprint`] puts it, holding that part's
//!   meshes. Parts move on their own: [`TurretYaw`] on the root turns the [`PartName::Turret`]
//!   part.
//!
//! Buildings work the same way: [`spawn_building`] spawns the model of a sim building type
//! ([`BuildingKind`]); the library builds one per type in the sim's rules at startup, from
//! its name and footprint ([`structures::blueprint`], placeholders until M2-11). Their root
//! carries [`BuildingModel`], not [`Model`], so picking does not take them for units.
//!
//! Where the meshes come from is the library's business. Today [`designs::blueprint`] builds
//! them in code with the [`kit`]; a loaded higher-poly glTF model can later fill the same
//! [`Blueprint`] (one mesh per named part and material slot) and nothing that spawns or
//! animates models changes.
//!
//! # Team colour
//! Every part has up to two meshes: fixed colours (vertex colours under one shared material)
//! and team-coloured areas (grey shades under a material per [`TeamColor`]). The meshes are
//! shared by all teams; only the material differs.

mod designs;
pub mod kit;
mod structures;

use bevy::prelude::*;
use game_core::BuildingKind;

use kit::PartMeshes;

use crate::sim::Sim;

/// Registers model building and the systems that animate model parts.
pub struct ModelsPlugin;

impl Plugin for ModelsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, build_library)
            .add_systems(Update, aim_turrets);
    }
}

/// Which model to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    Tank,
    Harvester,
}

impl ModelKind {
    pub const ALL: [ModelKind; 2] = [ModelKind::Tank, ModelKind::Harvester];

    /// The unit type name (in `units.ron`) this model is for.
    pub fn name(self) -> &'static str {
        match self {
            ModelKind::Tank => "tank",
            ModelKind::Harvester => "harvester",
        }
    }
}

/// The colour a team's units are painted in. Placeholder palette until the factions are set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamColor {
    Blue,
    Red,
    Green,
    Violet,
}

impl TeamColor {
    pub const ALL: [TeamColor; 4] = [
        TeamColor::Blue,
        TeamColor::Red,
        TeamColor::Green,
        TeamColor::Violet,
    ];

    /// The colour (sRGB). Saturated and far apart in hue, and none of them sand, rock or
    /// ore teal, so they stay apart on the map at a few pixels each.
    pub fn color(self) -> Color {
        match self {
            TeamColor::Blue => Color::srgb(0.10, 0.34, 0.92),
            TeamColor::Red => Color::srgb(0.88, 0.10, 0.06),
            TeamColor::Green => Color::srgb(0.22, 0.72, 0.10),
            TeamColor::Violet => Color::srgb(0.62, 0.18, 0.88),
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// The parts a model can have. Every model has a [`PartName::Body`].
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartName {
    /// The hull or chassis; the root's placement moves it.
    Body,
    /// Turns about its mount's vertical axis, following [`TurretYaw`].
    Turret,
}

/// A model's geometry: its parts, each with a mount relative to the model's origin (the
/// ground point under its centre; the model faces -Z).
pub struct Blueprint {
    pub parts: Vec<PartBlueprint>,
}

pub struct PartBlueprint {
    pub name: PartName,
    pub mount: Transform,
    pub meshes: PartMeshes,
}

/// The root of a spawned model.
#[derive(Component, Clone, Copy, Debug)]
pub struct Model {
    pub kind: ModelKind,
    pub team: TeamColor,
}

/// The root of a spawned building model.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct BuildingModel {
    pub kind: BuildingKind,
    pub team: TeamColor,
}

/// Turret heading relative to the body, in radians counter-clockwise seen from above (0 =
/// straight ahead).
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct TurretYaw(pub f32);

/// Every model's meshes and the materials they are drawn with, ready to spawn.
#[derive(Resource)]
pub struct ModelLibrary {
    /// Indexed like [`ModelKind::ALL`].
    models: Vec<Vec<PartAsset>>,
    /// Indexed by [`BuildingKind`]; empty without a [`Sim`] at startup.
    buildings: Vec<Vec<PartAsset>>,
    fixed_material: Handle<StandardMaterial>,
    /// Indexed like [`TeamColor::ALL`].
    team_materials: Vec<Handle<StandardMaterial>>,
}

struct PartAsset {
    name: PartName,
    mount: Transform,
    fixed: Option<Handle<Mesh>>,
    team: Option<Handle<Mesh>>,
}

impl ModelLibrary {
    fn parts(&self, kind: ModelKind) -> &[PartAsset] {
        let index = ModelKind::ALL
            .iter()
            .position(|&k| k == kind)
            .expect("every kind is in ALL");
        &self.models[index]
    }
}

fn build_library(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    sim: Option<Res<Sim>>,
) {
    let mut add = |data: kit::MeshData| (!data.is_empty()).then(|| meshes.add(data.into_mesh()));
    let mut assets = |blueprint: Blueprint| -> Vec<PartAsset> {
        blueprint
            .parts
            .into_iter()
            .map(|part| PartAsset {
                name: part.name,
                mount: part.mount,
                fixed: add(part.meshes.fixed),
                team: add(part.meshes.team),
            })
            .collect()
    };
    let models = ModelKind::ALL
        .into_iter()
        .map(|kind| assets(designs::blueprint(kind)))
        .collect();
    // Building types come from the sim's rules, which stay the same for the whole run
    // (R starts a new world with the same rules).
    let buildings = sim.map_or_else(Vec::new, |sim| {
        sim.world()
            .rules()
            .buildings
            .iter()
            .map(|ty| assets(structures::blueprint(&ty.name, ty.width, ty.height)))
            .collect()
    });
    // Vertex colours carry the fixed colours, so this material is white.
    let fixed_material = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 0.75,
        ..default()
    });
    let team_materials = TeamColor::ALL
        .into_iter()
        .map(|team| {
            materials.add(StandardMaterial {
                base_color: team.color(),
                perceptual_roughness: 0.55,
                ..default()
            })
        })
        .collect();
    commands.insert_resource(ModelLibrary {
        models,
        buildings,
        fixed_material,
        team_materials,
    });
}

/// Spawns a `kind` model in `team` colour at `placement` (ground point, heading and tilt).
/// Returns the root entity.
pub fn spawn_model(
    commands: &mut Commands,
    library: &ModelLibrary,
    kind: ModelKind,
    team: TeamColor,
    placement: Transform,
) -> Entity {
    let root = commands
        .spawn((
            Name::new(kind.name()),
            Model { kind, team },
            TurretYaw::default(),
            placement,
            Visibility::default(),
        ))
        .id();
    spawn_parts(commands, library, library.parts(kind), team, root);
    root
}

/// Spawns the model of a `kind` building in `team` colour at `placement` (the ground point
/// under the footprint's centre). Returns the root entity, or `None` if the library has no
/// model for `kind`.
pub fn spawn_building(
    commands: &mut Commands,
    library: &ModelLibrary,
    kind: BuildingKind,
    team: TeamColor,
    placement: Transform,
) -> Option<Entity> {
    let parts = library.buildings.get(usize::from(kind.0))?;
    let root = commands
        .spawn((
            Name::new("building"),
            BuildingModel { kind, team },
            placement,
            Visibility::default(),
        ))
        .id();
    spawn_parts(commands, library, parts, team, root);
    Some(root)
}

/// Spawns `parts` under `root`, each with its fixed and team meshes.
fn spawn_parts(
    commands: &mut Commands,
    library: &ModelLibrary,
    parts: &[PartAsset],
    team: TeamColor,
    root: Entity,
) {
    for part in parts {
        let entity = commands
            .spawn((part.name, part.mount, Visibility::default(), ChildOf(root)))
            .id();
        let slots = [
            (&part.fixed, &library.fixed_material),
            (&part.team, &library.team_materials[team.index()]),
        ];
        for (mesh, material) in slots {
            if let Some(mesh) = mesh {
                commands.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    ChildOf(entity),
                ));
            }
        }
    }
}

/// Turns each model's turret part to its [`TurretYaw`].
fn aim_turrets(
    models: Query<(&TurretYaw, &Children), Changed<TurretYaw>>,
    mut parts: Query<(&PartName, &mut Transform)>,
) {
    for (yaw, children) in &models {
        for &child in children {
            if let Ok((PartName::Turret, mut transform)) = parts.get_mut(child) {
                transform.rotation = Quat::from_rotation_y(yaw.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .add_systems(Startup, build_library)
            .add_systems(Update, aim_turrets);
        app.update();
        app
    }

    fn spawn(app: &mut App, kind: ModelKind, team: TeamColor) -> Entity {
        let entity = app
            .world_mut()
            .run_system_once(move |mut commands: Commands, library: Res<ModelLibrary>| {
                spawn_model(&mut commands, &library, kind, team, Transform::IDENTITY)
            })
            .expect("spawn");
        app.update();
        entity
    }

    use bevy::ecs::system::RunSystemOnce;

    fn part(app: &mut App, root: Entity, name: PartName) -> Option<Entity> {
        let children: Vec<Entity> = app.world().get::<Children>(root)?.to_vec();
        children
            .into_iter()
            .find(|&c| app.world().get::<PartName>(c) == Some(&name))
    }

    #[test]
    fn a_tank_spawns_with_a_turret_that_turns() {
        let mut app = app();
        let tank = spawn(&mut app, ModelKind::Tank, TeamColor::Red);
        let turret = part(&mut app, tank, PartName::Turret).expect("turret part");
        assert!(part(&mut app, tank, PartName::Body).is_some());
        // Fixed and team meshes under the turret.
        assert_eq!(app.world().get::<Children>(turret).unwrap().len(), 2);

        app.world_mut().get_mut::<TurretYaw>(tank).unwrap().0 = 1.0;
        app.update();
        let t = app.world().get::<Transform>(turret).unwrap();
        assert!((t.rotation.to_euler(EulerRot::YXZ).0 - 1.0).abs() < 1e-5);
        // Turning keeps the turret on its mount.
        assert!(t.translation.y > 0.2);
    }

    #[test]
    fn teams_share_meshes_but_not_materials() {
        let mut app = app();
        let a = spawn(&mut app, ModelKind::Harvester, TeamColor::Blue);
        let b = spawn(&mut app, ModelKind::Harvester, TeamColor::Green);
        assert!(part(&mut app, a, PartName::Turret).is_none());
        let slots = |app: &mut App, root: Entity| {
            let body = part(app, root, PartName::Body).unwrap();
            let children: Vec<Entity> = app.world().get::<Children>(body).unwrap().to_vec();
            children
                .into_iter()
                .map(|c| {
                    let w = app.world();
                    (
                        w.get::<Mesh3d>(c).unwrap().0.id(),
                        w.get::<MeshMaterial3d<StandardMaterial>>(c).unwrap().0.id(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let (sa, sb) = (slots(&mut app, a), slots(&mut app, b));
        assert_eq!(sa.len(), 2);
        assert_eq!(sa[0], sb[0], "fixed slot identical");
        assert_eq!(sa[1].0, sb[1].0, "team mesh shared");
        assert_ne!(sa[1].1, sb[1].1, "team material differs");
    }

    #[test]
    fn team_colours_are_far_apart() {
        for (i, a) in TeamColor::ALL.iter().enumerate() {
            for b in &TeamColor::ALL[i + 1..] {
                let (ha, hb) = (a.color().hue(), b.color().hue());
                let d = (ha - hb).abs();
                assert!(d.min(360.0 - d) > 40.0, "{a:?} {b:?}");
            }
        }
    }
}
