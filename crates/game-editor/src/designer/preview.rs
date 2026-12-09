//! The turntable preview of a unit's model (X-19): a camera of its own renders the model, as
//! the designer has it now, into an image the designer's panel shows. Built with the model
//! kit like the game's units, on a plate with the unit's selection ring, in a team colour the
//! panel picks; rebuilt whenever the recipe, the palette or the options change.
//!
//! The preview lives on a render layer of its own ([`LAYER`]), so the map editor's camera
//! never sees it and its camera sees nothing else.

use bevy::asset::RenderAssetUsages;
use bevy::camera::RenderTarget;
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy_egui::{EguiContexts, EguiTextureHandle, egui};
use game_client::models::kit::{MeshData, PartMeshes};
use game_client::models::recipe::{Colour, Recipe, Shape};
use game_client::models::{ModelRecipes, TeamColour};
use std::collections::BTreeMap;

use super::doc::Table;
use super::{Designer, EditorView};

/// The render layer the preview's camera, light and model are on.
pub const LAYER: usize = 7;
/// The preview image's side, in pixels.
const SIZE: u32 = 480;
/// Turntable speed, radians per second.
const TURN_SPEED: f32 = 0.6;

/// The preview's options and what it shows.
#[derive(Resource)]
pub struct Preview {
    image: Handle<Image>,
    /// The image as egui knows it, once registered.
    pub texture: Option<egui::TextureId>,
    pub team: TeamColour,
    /// Whether the turntable turns.
    pub turning: bool,
    /// The model's heading, radians (0: facing the camera's left, guns to -Z).
    pub yaw: f32,
    /// The extras shown, by name.
    pub extras: Vec<String>,
    /// What the model shown was built from; rebuilt when this differs.
    built: Option<Key>,
    root: Option<Entity>,
    camera: Option<Entity>,
    fixed: Handle<StandardMaterial>,
    /// Indexed like [`TeamColour::ALL`].
    teams: Vec<Handle<StandardMaterial>>,
    plate: Handle<StandardMaterial>,
    ring: Handle<StandardMaterial>,
}

/// Everything a preview build depends on.
#[derive(Clone, PartialEq)]
struct Key {
    recipe: Recipe,
    colours: BTreeMap<String, Colour>,
    pieces: BTreeMap<String, Vec<Shape>>,
    team: TeamColour,
    extras: Vec<String>,
}

/// The model's root.
#[derive(Component)]
pub struct PreviewModel;

/// Sets the preview up: its image, camera, light and materials.
pub fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let image = images.add(Image::new_target_texture(
        SIZE,
        SIZE,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    commands.spawn((
        Name::new("preview light"),
        DirectionalLight {
            color: Color::srgb(1.0, 0.95, 0.88),
            illuminance: 9_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::default().looking_at(Vec3::new(0.5, -0.8, 0.35), Vec3::Y),
        RenderLayers::layer(LAYER),
    ));
    let fixed = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 0.75,
        ..default()
    });
    let teams = TeamColour::ALL
        .into_iter()
        .map(|team| {
            materials.add(StandardMaterial {
                base_color: team.colour(),
                perceptual_roughness: 0.55,
                ..default()
            })
        })
        .collect();
    let plate = materials.add(StandardMaterial {
        base_color: Color::srgb(0.62, 0.55, 0.42),
        perceptual_roughness: 0.95,
        ..default()
    });
    let ring = materials.add(StandardMaterial {
        base_color: Color::srgb(0.35, 0.95, 0.45),
        unlit: true,
        ..default()
    });
    commands.insert_resource(Preview {
        image,
        texture: None,
        team: TeamColour::Blue,
        turning: true,
        yaw: 0.6,
        extras: Vec::new(),
        built: None,
        root: None,
        camera: None,
        fixed,
        teams,
        plate,
        ring,
    });
}

/// Gives egui the preview's image.
pub fn register(mut contexts: EguiContexts, mut preview: ResMut<Preview>) {
    if preview.texture.is_none() {
        let handle = EguiTextureHandle::Strong(preview.image.clone());
        preview.texture = Some(contexts.add_image(handle));
    }
}

/// Whether the preview shows: the designer's Units tab.
fn shown(view: &EditorView, designer: &Designer) -> bool {
    *view == EditorView::Designer && designer.table == Table::Units
}

/// Turns the turntable, and switches the camera on while the preview is shown (spawning it
/// the first time).
pub fn turn(
    mut commands: Commands,
    time: Res<Time>,
    view: Res<EditorView>,
    designer: Res<Designer>,
    mut preview: ResMut<Preview>,
    mut cameras: Query<(&mut Camera, &RenderLayers)>,
    mut roots: Query<&mut Transform, With<PreviewModel>>,
) {
    let on = shown(&view, &designer);
    for (mut camera, layers) in &mut cameras {
        if layers.intersects(&RenderLayers::layer(LAYER)) && camera.is_active != on {
            camera.is_active = on;
        }
    }
    if !on {
        return;
    }
    if preview.camera.is_none() {
        // Spawned only now, after the first frame: egui puts its context on the first camera
        // it sees, which must be the window's.
        let camera = commands.spawn((
            Name::new("preview camera"),
            Camera3d::default(),
            Camera {
                // Before the window's cameras, so the image is ready when egui draws it.
                order: -1,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.16, 0.17, 0.19)),
                is_active: true,
                ..default()
            },
            RenderTarget::Image(preview.image.clone().into()),
            Projection::Perspective(PerspectiveProjection {
                fov: 30f32.to_radians(),
                ..default()
            }),
            // From the front left and above, as a unit is mostly seen.
            Transform::from_xyz(-1.8, 1.65, -2.2).looking_at(Vec3::new(0.0, 0.22, 0.0), Vec3::Y),
            RenderLayers::layer(LAYER),
        ));
        preview.camera = Some(camera.id());
    }
    if preview.turning {
        preview.yaw = (preview.yaw + TURN_SPEED * time.delta_secs()) % std::f32::consts::TAU;
    }
    if let Some(mut transform) = preview.root.and_then(|r| roots.get_mut(r).ok()) {
        transform.rotation = Quat::from_rotation_y(preview.yaw);
    }
}

/// Builds the model of the selected unit, as the designer has it, when what it depends on
/// changed.
pub fn rebuild(
    mut commands: Commands,
    view: Res<EditorView>,
    designer: Res<Designer>,
    mut preview: ResMut<Preview>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    if !shown(&view, &designer) {
        return;
    }
    let Some(key) = designer.preview_key(&preview) else {
        return;
    };
    if preview.built.as_ref() == Some(&key) {
        return;
    }
    // Only a model that checks is built; while it does not, the last one stays.
    let recipes = match ModelRecipes::new(game_client::models::recipe::ModelsFile {
        colours: key.colours.clone(),
        pieces: key.pieces.clone(),
        models: vec![key.recipe.clone()],
    }) {
        Ok(recipes) => recipes,
        Err(_) => return,
    };
    if let Some(root) = preview.root.take() {
        commands.entity(root).despawn();
    }
    let blueprint = recipes.blueprint(&recipes.recipes()[0]);
    let layer = RenderLayers::layer(LAYER);
    let root = commands
        .spawn((
            Name::new("preview model"),
            PreviewModel,
            Transform::from_rotation(Quat::from_rotation_y(preview.yaw)),
            Visibility::default(),
            layer.clone(),
        ))
        .id();
    let team = preview.teams[TeamColour::ALL
        .iter()
        .position(|t| *t == key.team)
        .unwrap_or(0)]
    .clone();
    let mut add = |meshes_of: PartMeshes, parent: Entity, commands: &mut Commands| {
        for (data, material) in [
            (meshes_of.fixed, preview.fixed.clone()),
            (meshes_of.team, team.clone()),
        ] {
            if !data.is_empty() {
                commands.spawn((
                    Mesh3d(meshes.add(MeshData::into_mesh(data))),
                    MeshMaterial3d(material),
                    layer.clone(),
                    ChildOf(parent),
                ));
            }
        }
    };
    let mut extras = blueprint.extras;
    for part in blueprint.parts {
        let entity = commands
            .spawn((
                part.name,
                part.mount,
                Visibility::default(),
                layer.clone(),
                ChildOf(root),
            ))
            .id();
        add(part.meshes, entity, &mut commands);
        for extra in extras.extract_if(.., |e| e.part == part.name) {
            if key.extras.contains(&extra.name) {
                add(extra.meshes, entity, &mut commands);
            }
        }
    }
    // The plate it stands on (not turning) and its selection ring.
    let plate = Circle::new(0.95).mesh().resolution(48).build();
    let ring = Annulus::new(key.recipe.ring - 0.012, key.recipe.ring + 0.012)
        .mesh()
        .resolution(48)
        .build();
    let flat = Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2));
    for (mesh, material, y) in [
        (plate, preview.plate.clone(), -0.002),
        (ring, preview.ring.clone(), 0.003),
    ] {
        let mut mesh = mesh;
        mesh.asset_usage = RenderAssetUsages::RENDER_WORLD;
        commands.spawn((
            Mesh3d(meshes.add(mesh)),
            MeshMaterial3d(material),
            flat.with_translation(Vec3::new(0.0, y, 0.0)),
            layer.clone(),
            ChildOf(root),
        ));
    }
    preview.root = Some(root);
    preview.built = Some(key);
}

impl Designer {
    /// What the preview should show now: the selected unit's model (the first model if it has
    /// none, as the game draws it), in the preview's team colour with its extras.
    fn preview_key(&self, preview: &Preview) -> Option<Key> {
        let doc = self.doc.as_ref().ok()?;
        let unit = doc.units.units.get(self.selected[Table::Units as usize])?;
        let index = doc.model_of(&unit.name).unwrap_or(0);
        let recipe = doc.models.models.get(index)?.clone();
        Some(Key {
            recipe,
            colours: doc.models.colours.clone(),
            pieces: doc.models.pieces.clone(),
            team: preview.team,
            extras: preview.extras.clone(),
        })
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
            .init_asset::<Image>()
            .insert_resource(EditorView::Designer)
            .insert_resource(Designer::load())
            .add_systems(Startup, setup)
            .add_systems(Update, (rebuild, turn).chain());
        app.update();
        app
    }

    fn roots(app: &mut App) -> Vec<Entity> {
        let mut query = app
            .world_mut()
            .query_filtered::<Entity, With<PreviewModel>>();
        query.iter(app.world()).collect()
    }

    #[test]
    fn the_preview_follows_the_recipe() {
        let mut app = app();
        let first = roots(&mut app);
        assert_eq!(first.len(), 1, "the selected unit's model is shown");

        // Unchanged: not rebuilt.
        app.update();
        assert_eq!(roots(&mut app), first);

        // A changed value rebuilds it, once.
        let ring = |app: &mut App, r: f32| {
            let mut designer = app.world_mut().resource_mut::<Designer>();
            let doc = designer.doc.as_mut().expect("shipped files");
            let m = doc.model_of("tank").expect("shipped");
            doc.models.models[m].ring = r;
        };
        ring(&mut app, 0.7);
        app.update();
        let second = roots(&mut app);
        assert_eq!(second.len(), 1);
        assert_ne!(second, first);

        // An invalid recipe keeps the last model.
        ring(&mut app, 0.0);
        app.update();
        assert_eq!(roots(&mut app), second);

        // The team colour is an option of the preview: rebuilt too.
        app.world_mut().resource_mut::<Preview>().team = TeamColour::Red;
        ring(&mut app, 0.7);
        app.update();
        let third = roots(&mut app);
        assert_eq!(third.len(), 1);
        assert_ne!(third, second);

        // Hidden: the camera is switched off.
        *app.world_mut().resource_mut::<EditorView>() = EditorView::Map;
        app.update();
        let mut cameras = app.world_mut().query::<&Camera>();
        assert!(cameras.iter(app.world()).all(|c| !c.is_active));
    }
}
