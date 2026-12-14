//! A model's parts ready to spawn: a [`Blueprint`]'s meshes uploaded ([`assemble`]) and spawned
//! under a model's root in a [`Skin`]. Generic over the material, because the game draws models
//! fogged and the designer's preview draws them plain.

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;

use super::kit::{MeshData, PartMeshes};
use super::{Blueprint, PartName, TeamColour};

/// A model part with its meshes uploaded.
pub struct PartAsset {
    pub(super) name: PartName,
    pub(super) mount: Transform,
    pub(super) meshes: MeshPair,
    /// The extras that go on this part, by name.
    pub(super) extras: Vec<(String, MeshPair)>,
}

/// A fixed-colour and a team-coloured mesh, either possibly empty.
#[derive(Clone, Default)]
pub(super) struct MeshPair {
    fixed: Option<Handle<Mesh>>,
    team: Option<Handle<Mesh>>,
}

impl MeshPair {
    /// Uploads `data`'s meshes, leaving out empty ones.
    pub(super) fn upload(data: PartMeshes, meshes: &mut Assets<Mesh>) -> MeshPair {
        let mut add = |data: MeshData| (!data.is_empty()).then(|| meshes.add(data.into_mesh()));
        MeshPair {
            fixed: add(data.fixed),
            team: add(data.team),
        }
    }
}

/// What a model's parts are drawn with.
pub struct Skin<'a, M: Material> {
    /// For the fixed-colour meshes ([`fixed_material`]).
    pub fixed: &'a Handle<M>,
    /// For the team-coloured meshes ([`team_material`]).
    pub team: &'a Handle<M>,
    /// The render layers the parts are on; `None` for the one the game's camera draws.
    pub layers: Option<&'a RenderLayers>,
}

/// The material of every model's fixed colours. Vertex colours carry them, so it is white.
pub fn fixed_material() -> StandardMaterial {
    StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 0.75,
        ..default()
    }
}

/// The material of the areas painted in `team`'s colour.
pub fn team_material(team: TeamColour) -> StandardMaterial {
    StandardMaterial {
        base_color: team.colour(),
        perceptual_roughness: 0.55,
        ..default()
    }
}

/// Uploads `blueprint`'s meshes, each extra with the part it goes on.
pub fn assemble(blueprint: Blueprint, meshes: &mut Assets<Mesh>) -> Vec<PartAsset> {
    let mut extras = blueprint.extras;
    blueprint
        .parts
        .into_iter()
        .map(|part| PartAsset {
            name: part.name,
            mount: part.mount,
            meshes: MeshPair::upload(part.meshes, meshes),
            extras: extras
                .extract_if(.., |extra| extra.part == part.name)
                .map(|extra| (extra.name, MeshPair::upload(extra.meshes, meshes)))
                .collect(),
        })
        .collect()
}

/// Spawns `parts` at their mounts under `root`, with the extras named in `extras` (names the
/// parts lack are ignored).
pub fn spawn_with_extras<M: Material>(
    commands: &mut Commands,
    skin: &Skin<'_, M>,
    parts: &[PartAsset],
    root: Entity,
    extras: &[&str],
) {
    for part in parts {
        let entity = spawn_part(commands, skin, part, part.mount, root);
        for (name, meshes) in &part.extras {
            if extras.contains(&name.as_str()) {
                spawn_meshes(commands, skin, meshes, entity);
            }
        }
    }
}

/// Spawns `part`, without extras, under `root` at `mount`. Returns the part's entity.
pub(super) fn spawn_part<M: Material>(
    commands: &mut Commands,
    skin: &Skin<'_, M>,
    part: &PartAsset,
    mount: Transform,
    root: Entity,
) -> Entity {
    let mut entity = commands.spawn((part.name, mount, Visibility::default(), ChildOf(root)));
    if let Some(layers) = skin.layers {
        entity.insert(layers.clone());
    }
    let entity = entity.id();
    spawn_meshes(commands, skin, &part.meshes, entity);
    entity
}

/// Spawns `meshes` in `skin` under `parent`.
fn spawn_meshes<M: Material>(
    commands: &mut Commands,
    skin: &Skin<'_, M>,
    meshes: &MeshPair,
    parent: Entity,
) {
    for (mesh, material) in [(&meshes.fixed, skin.fixed), (&meshes.team, skin.team)] {
        let Some(mesh) = mesh else { continue };
        let mut entity = commands.spawn((
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            ChildOf(parent),
        ));
        if let Some(layers) = skin.layers {
            entity.insert(layers.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::models::ModelRecipes;

    /// A world with every shipped model that has extras spawned on `layers`, with the extras
    /// named by `shown`; gives the number of meshes spawned.
    fn meshes_spawned(layers: Option<RenderLayers>, with_extras: bool) -> (World, usize) {
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world
            .run_system_once(
                move |mut commands: Commands, mut meshes: ResMut<Assets<Mesh>>| {
                    let recipes = ModelRecipes::load_shipped().expect("shipped recipes");
                    let material = Handle::<StandardMaterial>::default();
                    let skin = Skin {
                        fixed: &material,
                        team: &material,
                        layers: layers.as_ref(),
                    };
                    for recipe in recipes.recipes().iter().filter(|r| !r.extras.is_empty()) {
                        let names: Vec<&str> =
                            recipe.extras.iter().map(|e| e.name.as_str()).collect();
                        let root = commands.spawn_empty().id();
                        let parts = assemble(recipes.blueprint(recipe), &mut meshes);
                        let shown = if with_extras {
                            &names[..]
                        } else {
                            &["no such"]
                        };
                        spawn_with_extras(&mut commands, &skin, &parts, root, shown);
                    }
                },
            )
            .expect("the system runs");
        let count = world.query::<&Mesh3d>().iter(&world).count();
        (world, count)
    }

    #[test]
    fn extras_show_only_when_named() {
        let (_, plain) = meshes_spawned(None, false);
        let (_, extended) = meshes_spawned(None, true);
        assert!(plain > 0);
        assert!(extended > plain);
    }

    #[test]
    fn every_part_and_mesh_is_on_the_skins_layers() {
        let layers = RenderLayers::layer(3);
        let (mut world, _) = meshes_spawned(Some(layers.clone()), true);
        let mut spawned =
            world.query_filtered::<Option<&RenderLayers>, Or<(With<PartName>, With<Mesh3d>)>>();
        assert!(spawned.iter(&world).all(|l| l == Some(&layers)));
    }
}
