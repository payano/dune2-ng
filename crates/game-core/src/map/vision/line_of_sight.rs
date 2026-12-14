//! Line of sight over terrain: which tiles within its sight radius a viewer sees.
//!
//! Heights are a tile's *ground height*: the sum of its four corner heights, in quarter
//! steps (four times the average; a plateau level is 16). The eye is [`EYE`] above the
//! viewer's tile and the point looked at is [`TARGET`] above the far tile. The line between
//! them is sampled at the tiles it passes on the way: one per step along the longer axis,
//! `n = max(|dx|, |dy|)` steps, the `i`-th at `(dx·i/n, dy·i/n)` rounded half away from zero.
//! The far tile is in sight unless a sampled tile's ground height rises above the line
//! there: `ground·n > eye·n + (target − eye)·i`, all in integers. So ridges, mountains and
//! the rim of a plateau hide what lies behind them, and from high ground the foot of a
//! cliff is hidden unless the viewer stands near the edge. Neighbouring tiles are always in
//! sight (no tiles between).

use alloc::vec;
use alloc::vec::Vec;

use super::{Sight, Vision};
use crate::map::Map;
use crate::map::grid;
use crate::rules::Rules;

/// How high a viewer's eye is above its tile's ground height, in quarter steps (about 0.4
/// tiles with the client's drawn height of a step).
pub const EYE: i32 = 7;

/// How high above its tile's ground height the point looked at is, in quarter steps.
pub const TARGET: i32 = 4;

/// One tile within a sight radius, and where its line's steps are in [`Shape::steps`].
#[derive(Clone, Copy, Debug)]
struct Ray {
    dx: i8,
    dy: i8,
    /// Steps along the longer axis, `max(|dx|, |dy|)`.
    n: u8,
    /// Index of the first tile between in [`Shape::steps`]; there are `n - 1`.
    first: u32,
}

/// Every tile within one sight radius and the tiles its line passes.
#[derive(Clone, Debug, Default)]
struct Shape {
    rays: Vec<Ray>,
    steps: Vec<(i8, i8)>,
}

impl Shape {
    /// # Panics
    /// If `radius` is outside `0..=Rules::MAX_SIGHT` (rules are validated before a world uses
    /// them).
    #[expect(
        clippy::expect_used,
        reason = "a radius of at most Rules::MAX_SIGHT (16) keeps offsets inside an i8 and the \
                  shape far below 2^32 steps"
    )]
    fn new(radius: i32) -> Shape {
        let mut shape = Shape::default();
        let small = |v: i32| i8::try_from(v).expect("sight radius is at most 16");
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy > radius * (radius + 1) {
                    continue;
                }
                let n = dx.abs().max(dy.abs());
                let first = u32::try_from(shape.steps.len()).expect("small shapes");
                for i in 1..n {
                    shape
                        .steps
                        .push((small(div_round(dx * i, n)), small(div_round(dy * i, n))));
                }
                shape.rays.push(Ray {
                    dx: small(dx),
                    dy: small(dy),
                    n: u8::try_from(n).expect("sight radius is at most 16"),
                    first,
                });
            }
        }
        shape
    }
}

/// Where the shape for sight `radius` is kept in `Sighting::shapes`. Validated rules keep sight
/// in `1..=Rules::MAX_SIGHT`; the clamp only keeps an unchecked radius from reaching past the end.
fn shape_slot(radius: i32) -> usize {
    radius.clamp(0, Rules::MAX_SIGHT).unsigned_abs() as usize
}

/// `a / b` rounded to the nearest integer, halves away from zero; `b` positive.
fn div_round(a: i32, b: i32) -> i32 {
    if a >= 0 {
        (2 * a + b) / (2 * b)
    } else {
        -((-2 * a + b) / (2 * b))
    }
}

/// What line of sight is worked out with: the map's ground heights and a [`Shape`] per sight
/// radius a viewer can have: each type's sight, with the high ground's extra at every level
/// on the map. Rebuilt when the rules change ([`Command::SetRules`](crate::Command::SetRules));
/// heights never change.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sighting {
    width: i32,
    height: i32,
    /// Ground height per tile (sum of its corners), row-major.
    ground: Vec<i32>,
    /// Indexed by radius; empty where no type has that sight.
    shapes: Vec<Shape>,
}

impl Sighting {
    pub(crate) fn new(rules: &Rules, map: &Map) -> Sighting {
        let (width, height) = (map.width(), map.height());
        let ground = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter_map(|(x, y)| map.tile_corners(x, y))
            .map(|corners| corners.iter().map(|&c| i32::from(c)).sum())
            .collect();
        let mut shapes = vec![Shape::default(); shape_slot(Rules::MAX_SIGHT) + 1];
        let top = (0..height)
            .flat_map(|y| (0..width).map(move |x| map.level_at(x, y)))
            .max()
            .unwrap_or(0);
        let radii = rules
            .units
            .iter()
            .map(|u| u.sight)
            .chain(rules.buildings.iter().map(|b| b.sight))
            .flat_map(|sight| (0..=top).map(move |level| rules.high_ground.sight_at(sight, level)));
        for r in radii {
            let i = shape_slot(r);
            if shapes[i].rays.is_empty() {
                shapes[i] = Shape::new(r);
            }
        }
        Sighting {
            width,
            height,
            ground,
            shapes,
        }
    }

    /// The ground height of tile `(x, y)`; 0 off the map.
    fn ground(&self, x: i32, y: i32) -> i32 {
        grid::index(self.width, self.height, x, y).map_or(0, |i| self.ground[i])
    }

    /// Marks what a viewer on tile `(x, y)` with sight `radius` sees.
    pub(super) fn look(&self, vision: &mut Vision, (x, y): (i32, i32), radius: i32) {
        let inside = |x: i32, y: i32| (0..self.width).contains(&x) && (0..self.height).contains(&y);
        if !inside(x, y) {
            return;
        }
        let shape = &self.shapes[shape_slot(radius)];
        let eye = self.ground(x, y) + EYE;
        for ray in &shape.rays {
            let (tx, ty) = (x + i32::from(ray.dx), y + i32::from(ray.dy));
            let Some(i) = vision.index(tx, ty) else {
                continue;
            };
            if vision.tiles[i] == Sight::Visible {
                continue;
            }
            let n = i32::from(ray.n);
            let rise = self.ground(tx, ty) + TARGET - eye;
            let first = ray.first as usize;
            let between = &shape.steps[first..first + usize::from(ray.n.saturating_sub(1))];
            // The line stays inside the box spanned by the two tiles, so on the map.
            let clear = between.iter().zip(1..).all(|(&(sx, sy), i)| {
                let ground = self.ground(x + i32::from(sx), y + i32::from(sy));
                ground * n <= eye * n + rise * i
            });
            if clear {
                vision.tiles[i] = Sight::Visible;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_round_half_away_from_zero() {
        assert_eq!(div_round(1, 2), 1);
        assert_eq!(div_round(-1, 2), -1);
        assert_eq!(div_round(4, 3), 1);
        assert_eq!(div_round(-5, 3), -2);
        assert_eq!(div_round(0, 5), 0);
        // A ray to (5, 2) passes (1, 0), (2, 1), (3, 1), (4, 2).
        let shape = Shape::new(5);
        let ray = shape.rays.iter().find(|r| (r.dx, r.dy) == (5, 2)).unwrap();
        let first = ray.first as usize;
        assert_eq!(
            shape.steps[first..first + 4],
            [(1, 0), (2, 1), (3, 1), (4, 2)]
        );
    }
}
