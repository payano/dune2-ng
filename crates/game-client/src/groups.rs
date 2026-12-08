//! Control groups (M2-12): the player's saved selections, on the number keys 1 to 0.
//!
//! - **Ctrl+number** saves the selection as that group (an empty selection clears it).
//! - **Shift+number** adds the selection to that group.
//! - **Number** selects the group; pressed twice quickly ([`DOUBLE_TAP_SECONDS`]) it also
//!   moves the camera to the group.
//!
//! Groups are the player's view, like the selection: they live here by [`UnitId`], lose
//! units that are gone, and start empty in a new world.

use std::collections::BTreeSet;

use bevy::prelude::*;
use game_core::UnitId;

use crate::camera::MapView;
use crate::selection::{Selection, selectable};
use crate::sim::{self, Sim};

/// Two presses of the same number within this many seconds jump to the group.
pub const DOUBLE_TAP_SECONDS: f32 = 0.35;

/// The number keys, group 0 on 1 to group 9 on 0, as on the keyboard.
const KEYS: [KeyCode; 10] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
    KeyCode::Digit0,
];

pub struct GroupsPlugin;

impl Plugin for GroupsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ControlGroups>()
            .add_systems(Update, (forget_missing, keys).chain());
    }
}

/// The ten control groups, indexed like [`KEYS`], and the last recall (group and time) for
/// double taps.
#[derive(Resource, Debug, Default, Clone, PartialEq)]
pub struct ControlGroups {
    pub groups: [BTreeSet<UnitId>; 10],
    last_recall: Option<(usize, f32)>,
}

/// What a number key press does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Save,
    Add,
    Recall,
}

impl ControlGroups {
    /// Handles a press of group `index`'s key at time `now` (seconds). Returns whether the
    /// camera should jump to the group (a second recall in quick succession).
    pub fn press(
        &mut self,
        index: usize,
        press: Press,
        selection: &mut BTreeSet<UnitId>,
        now: f32,
    ) -> bool {
        let group = &mut self.groups[index];
        match press {
            Press::Save => group.clone_from(selection),
            Press::Add => group.extend(selection.iter().copied()),
            Press::Recall => {
                if group.is_empty() {
                    return false;
                }
                selection.clone_from(group);
                let again = self
                    .last_recall
                    .is_some_and(|(i, t)| i == index && now - t <= DOUBLE_TAP_SECONDS);
                // A third tap starts a new pair.
                self.last_recall = (!again).then_some((index, now));
                return again;
            }
        }
        self.last_recall = None;
        false
    }
}

/// Drops units that are gone (all of them in a new world).
fn forget_missing(
    sim: Res<Sim>,
    mut groups: ResMut<ControlGroups>,
    mut generation: Local<Option<u32>>,
) {
    if generation.replace(sim.generation()) != Some(sim.generation()) {
        groups.set_if_neq(ControlGroups::default());
    }
    let world = sim.world();
    if groups
        .groups
        .iter()
        .flatten()
        .any(|&id| world.unit(id).is_none())
    {
        for group in &mut groups.groups {
            group.retain(|&id| world.unit(id).is_some());
        }
    }
}

fn keys(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time<Real>>,
    sim: Res<Sim>,
    mut groups: ResMut<ControlGroups>,
    mut selection: ResMut<Selection>,
    camera: Option<Single<&mut MapView>>,
) {
    let Some(index) = KEYS.iter().position(|&k| keys.just_pressed(k)) else {
        return;
    };
    let press = if keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]) {
        Press::Save
    } else if keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
        Press::Add
    } else {
        Press::Recall
    };
    let world = sim.world();
    let mut selected = selection.0.clone();
    selected.retain(|&id| selectable(world, id));
    let jump = groups.press(index, press, &mut selected, time.elapsed_secs());
    selection.set_if_neq(Selection(selected));
    if jump
        && let Some(centre) = centre(world, &groups.groups[index])
        && let Some(mut camera) = camera
    {
        let rig = &mut camera.0;
        let pose = rig.target();
        rig.set_target(crate::camera::Pose {
            focus: centre,
            ..pose
        });
    }
}

/// The middle of the units of `group` that exist (map point, tile units).
fn centre(world: &game_core::World, group: &BTreeSet<UnitId>) -> Option<Vec2> {
    let points: Vec<Vec2> = group
        .iter()
        .filter_map(|&id| world.unit(id).map(|u| sim::to_vec2(u.pos)))
        .collect();
    #[expect(clippy::cast_precision_loss, reason = "a handful of units")]
    (!points.is_empty()).then(|| points.iter().sum::<Vec2>() / points.len() as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(list: &[u32]) -> BTreeSet<UnitId> {
        list.iter().map(|&i| UnitId(i)).collect()
    }

    #[test]
    fn save_add_and_recall() {
        let mut groups = ControlGroups::default();
        let mut selection = ids(&[1, 2]);
        assert!(!groups.press(0, Press::Save, &mut selection, 0.0));
        selection = ids(&[5]);
        groups.press(0, Press::Add, &mut selection, 1.0);
        assert_eq!(groups.groups[0], ids(&[1, 2, 5]));
        // Saving does not change the selection; recalling replaces it.
        assert_eq!(selection, ids(&[5]));
        selection = ids(&[9]);
        assert!(!groups.press(0, Press::Recall, &mut selection, 2.0));
        assert_eq!(selection, ids(&[1, 2, 5]));
        // An empty group leaves the selection alone; saving nothing clears a group.
        assert!(!groups.press(3, Press::Recall, &mut selection, 2.1));
        assert_eq!(selection, ids(&[1, 2, 5]));
        let mut none = BTreeSet::new();
        groups.press(0, Press::Save, &mut none, 3.0);
        assert!(groups.groups[0].is_empty());
    }

    #[test]
    fn a_quick_second_recall_jumps() {
        let mut groups = ControlGroups::default();
        let mut selection = ids(&[1]);
        groups.press(1, Press::Save, &mut selection, 0.0);
        groups.press(2, Press::Save, &mut selection, 0.0);
        assert!(!groups.press(1, Press::Recall, &mut selection, 1.0));
        assert!(groups.press(1, Press::Recall, &mut selection, 1.2));
        // A third tap is the first of a new pair.
        assert!(!groups.press(1, Press::Recall, &mut selection, 1.3));
        // Too slow, or another group in between: no jump.
        assert!(!groups.press(1, Press::Recall, &mut selection, 2.0));
        assert!(!groups.press(2, Press::Recall, &mut selection, 2.1));
        assert!(!groups.press(1, Press::Recall, &mut selection, 2.2));
    }
}
