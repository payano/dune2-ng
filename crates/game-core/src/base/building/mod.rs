//! Buildings and the rules for placing them.
//!
//! A building covers a rectangle of tiles, its *footprint*, from its origin (north-west tile)
//! over its type's width and height. Its tiles are blocked on the map
//! ([`Map::set_blocked`](crate::map::Map::set_blocked)), so units neither enter nor path
//! through them.
//!
//! # Placement rules ([`World::can_place`](crate::World::can_place))
//! In this order, the first failure being the reported [`PlaceError`]:
//! 1. The kind exists.
//! 2. The footprint lies on the map.
//! 3. Every tile is buildable ([`Map::is_buildable`](crate::map::Map::is_buildable): rock,
//!    flat). Neighbouring tiles share their edge's corners, so a footprint of flat tiles is
//!    all at one height: a building always stands on one level, never across a cliff or ramp.
//! 4. No tile carries ore.
//! 5. No tile is covered by another building.
//! 6. No unit stands on a tile of the footprint (judged by the tile its position is on).
//! 7. Unless placed at setup, the footprint is within
//!    [`Rules::build_distance`](crate::Rules::build_distance) tiles (Chebyshev gap between
//!    rectangles) of a building of the same owner. Walls count only for walls, so a line of
//!    wall can run out from the base but carries no base with it.
//!
//! During play a building is first produced (see [`production`](crate::base::production)), then
//! placed by its owner, and stands complete from then on.
//!
//! # Walls
//! A wall ([`BuildingType::wall`](crate::BuildingType::wall)) is never queued. A
//! [`Command::PlaceBuilding`](crate::Command::PlaceBuilding) for one places it at once if the
//! owner has a building of the kind that makes it and the credits for its cost, which it
//! pays then; the client sends one command per segment of a dragged line. A wall blocks its
//! tile like any building, and once destroyed frees it again.

mod footprint;
mod placement;

use crate::base::production::Production;
use crate::rules::{BuildingKind, PlayerId};
use crate::units::combat::Target;

pub use footprint::Footprint;
pub use placement::{PlaceError, Refusal};

/// Identifies a building for the lifetime of a world. Ids are assigned in increasing order
/// and never reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BuildingId(pub u32);

/// A placed building.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Building {
    /// Stable identity.
    pub id: BuildingId,
    /// Who owns it.
    pub owner: PlayerId,
    /// Its type in [`Rules::buildings`](crate::Rules::buildings).
    pub kind: BuildingKind,
    /// The north-west tile of the footprint.
    pub origin: (i32, i32),
    /// Footprint width and height in tiles, from its type.
    pub size: (i32, i32),
    /// Its production queue and rally point (see [`production`](crate::base::production)).
    pub production: Production,
    /// Hit points left; positive (a building at zero is removed in the step that took them;
    /// see [`combat`](crate::units::combat)).
    pub health: u32,
    /// What an armed building aims at (see [`combat`](crate::units::combat)); always `None` for an
    /// unarmed one.
    pub aim: Option<Target>,
    /// Ticks until an armed building's weapon has reloaded; `0` when ready.
    pub cooldown: u32,
}

impl Building {
    /// The tiles it stands on.
    #[must_use]
    pub const fn footprint(&self) -> Footprint {
        Footprint::new(self.origin, self.size)
    }

    /// Whether tile `(x, y)` is part of the footprint.
    #[must_use]
    pub const fn covers(&self, x: i32, y: i32) -> bool {
        self.footprint().contains(x, y)
    }
}

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod wall_tests;
