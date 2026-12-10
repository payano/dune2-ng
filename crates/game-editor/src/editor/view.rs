//! What the 3D view shows of the edited map: the [`Sim`] kept on it, and the start positions.

use bevy::prelude::*;
use game_client::camera::MapView;
use game_client::models::TeamColour;
use game_client::sim::Sim;
use game_client::terrain::{self};
use game_core::World;

use super::Editor;

/// Keeps the [`Sim`] showing the edited map; a map of another size, or the map back from a
/// test fight, gets a new world and camera.
pub(super) fn show_doc(
    mut editor: ResMut<Editor>,
    mut sim: ResMut<Sim>,
    mut camera: Single<&mut MapView>,
) {
    let revision = editor.doc.revision();
    if revision == editor.shown && !editor.away {
        return;
    }
    editor.shown = revision;
    let away = std::mem::take(&mut editor.away);
    let world = editor.world();
    let size = |w: &World| (w.map().width(), w.map().height());
    if size(&world) == size(sim.world()) && !away {
        sim.show_edit(world);
    } else {
        let (w, h) = size(&world);
        let map_size = Vec2::new(w as f32, h as f32);
        let pose = camera.0.target();
        **camera = MapView::new(map_size, map_size / 2.0, pose.distance, pose.yaw);
        sim.replace(world, editor.seed);
    }
}

/// A ring and a post on each start position, in its player's colour.
pub(super) fn draw_starts(editor: Res<Editor>, sim: Res<Sim>, mut gizmos: Gizmos) {
    let world = sim.world();
    for (player, &(x, y)) in editor.data().starts.iter().enumerate() {
        let color = TeamColour::ALL[player % TeamColour::ALL.len()].colour();
        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
        let ground = terrain::ground_height(world, Vec2::new(cx, cy));
        let at = Vec3::new(cx, ground + 0.05, cy);
        let flat = Isometry3d::new(at, Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
        gizmos.circle(flat, 1.5, color).resolution(32);
        gizmos.circle(flat, 1.2, color).resolution(32);
        gizmos.line(at, at + Vec3::Y * 4.0, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::actions::{Action, Actions, perform};
    use crate::editor::edit::Op;
    use crate::editor::tests::editor;

    #[test]
    fn the_sim_shows_edits_and_a_new_size_gets_a_new_world_and_camera() {
        let ed = editor();
        let sim = Sim::new(ed.world(), ed.seed());
        let mut app = App::new();
        app.add_message::<AppExit>()
            .init_resource::<Actions>()
            .insert_resource(ed)
            .insert_resource(sim)
            .add_systems(Update, (perform, show_doc).chain());
        let size = Vec2::splat(64.0);
        app.world_mut()
            .spawn(MapView::new(size, size / 2.0, 40.0, 0.0));
        let sim_state = |app: &App| {
            let sim = app.world().resource::<Sim>();
            let map = sim.world().map();
            (
                sim.generation(),
                sim.revision(),
                map.width(),
                map.get(0, 0).unwrap().terrain,
            )
        };
        app.update();
        assert_eq!(sim_state(&app), (0, 0, 64, game_core::Terrain::Sand));

        app.world_mut()
            .resource_mut::<Editor>()
            .doc
            .apply(Op::Terrain {
                tiles: vec![(0, 0)],
                terrain: game_core::Terrain::Dunes,
            });
        app.update();
        assert_eq!(sim_state(&app), (0, 1, 64, game_core::Terrain::Dunes));

        app.world_mut()
            .resource_mut::<Actions>()
            .0
            .push(Action::New(80, 50));
        app.update();
        assert_eq!(sim_state(&app), (1, 1, 80, game_core::Terrain::Sand));
        let mut views = app.world_mut().query::<&MapView>();
        let focus = views.single(app.world()).unwrap().0.target().focus;
        assert_eq!(focus, Vec2::new(40.0, 25.0));

        app.world_mut()
            .resource_mut::<Actions>()
            .0
            .push(Action::Undo);
        app.update();
        assert_eq!(sim_state(&app), (2, 1, 64, game_core::Terrain::Dunes));

        // Back from a test fight: the map is a new world again, though it did not change.
        app.world_mut().resource_mut::<Editor>().sim_taken();
        app.update();
        assert_eq!(sim_state(&app), (3, 1, 64, game_core::Terrain::Dunes));
        app.update();
        assert_eq!(
            sim_state(&app),
            (3, 1, 64, game_core::Terrain::Dunes),
            "once"
        );
    }

    #[test]
    fn the_sim_draws_pieces_again_only_when_they_change() {
        use game_data::map_file::Placed;
        let mut ed = editor();
        let mut sim = Sim::new(ed.world(), ed.seed());
        ed.doc.apply(Op::Terrain {
            tiles: vec![(0, 0)],
            terrain: game_core::Terrain::Dunes,
        });
        sim.show_edit(ed.world());
        assert_eq!((sim.revision(), sim.pieces_revision()), (1, 0));
        ed.doc
            .apply(Op::Units(vec![Placed::new(0, "tank", (22, 17))]));
        sim.show_edit(ed.world());
        assert_eq!((sim.revision(), sim.pieces_revision()), (2, 1));
        assert_eq!(sim.world().units().len(), 1);
    }
}
