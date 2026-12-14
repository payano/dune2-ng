//! Colours and sizes the interface panels share.

use bevy::prelude::*;

/// Behind every panel.
pub const PANEL_BG: Color = Color::srgba(0.05, 0.05, 0.06, 0.78);
/// A button.
pub const BUTTON_BG: Color = Color::srgba(0.18, 0.18, 0.2, 0.95);
/// A button under the cursor.
pub const BUTTON_HOVER: Color = Color::srgba(0.26, 0.26, 0.3, 0.95);
/// Ordinary text.
pub const TEXT: Color = Color::srgb(0.92, 0.92, 0.9);
/// Text of lesser weight, and what is not available.
pub const DIM: Color = Color::srgb(0.65, 0.65, 0.62);
/// Text about something that needs attention.
pub const WARN: Color = Color::srgb(1.0, 0.62, 0.2);
/// Full health, enough power.
pub const GOOD: Color = Color::srgb(0.35, 0.85, 0.35);
/// Low health, too little power, what cannot be paid.
pub const BAD: Color = Color::srgb(0.95, 0.25, 0.2);
/// Empty part of a meter.
pub const TRACK: Color = Color::srgba(1.0, 1.0, 1.0, 0.12);

/// Gap between the panels and the window's edges, logical pixels.
pub const MARGIN: f32 = 10.0;
/// Height of the top bar.
pub const TOP_BAR_HEIGHT: f32 = 30.0;

/// A text bundle in `size` points and `colour`.
pub fn text(value: impl Into<String>, size: f32, colour: Color) -> impl Bundle {
    (
        Text::new(value),
        TextFont {
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(colour),
    )
}

/// Sets `text` to `value` if it differs, so unchanged text is not marked changed and does not
/// lay out again. Takes the [`Mut`] itself: reaching the [`Text`] through `&mut Text` would
/// mark it changed whatever the value.
pub fn set_text(text: &mut Mut<Text>, value: impl Into<String>) {
    text.set_if_neq(Text(value.into()));
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    /// Whether setting the text of a fresh "same" text to `value` marks it changed.
    fn marks_changed(value: &'static str) -> bool {
        let mut world = World::new();
        let entity = world.spawn(Text::new("same")).id();
        world.clear_trackers();
        world
            .run_system_once(move |mut texts: Query<&mut Text>| {
                for mut text in &mut texts {
                    set_text(&mut text, value);
                }
            })
            .expect("runs");
        world
            .entity(entity)
            .get_ref::<Text>()
            .expect("text")
            .is_changed()
    }

    #[test]
    fn only_a_different_value_marks_the_text_changed() {
        assert!(!marks_changed("same"));
        assert!(marks_changed("other"));
    }
}
