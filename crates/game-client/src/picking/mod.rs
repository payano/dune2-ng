//! 3D picking: mouse ray → terrain point and → unit, screen-space box select (M1-25).

use bevy::prelude::*;

/// Registers the picking systems.
pub struct PickingPlugin;

impl Plugin for PickingPlugin {
    fn build(&self, _app: &mut App) {}
}
