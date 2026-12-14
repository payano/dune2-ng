//! [`FxVec`]: 2D fixed-point vectors for world positions and offsets, with exact lengths and
//! straight-line stepping.

use core::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

use super::{Fx, narrow};

#[cfg(test)]
mod tests;

/// A 2D vector of [`Fx`], used for world positions and offsets in tile units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FxVec {
    /// Horizontal component; grows to the east (right).
    pub x: Fx,
    /// Vertical component; grows to the south (down).
    pub y: Fx,
}

impl FxVec {
    /// `(0, 0)`.
    pub const ZERO: FxVec = FxVec::new(Fx::ZERO, Fx::ZERO);

    /// Creates a vector from its components.
    #[must_use]
    #[inline]
    pub const fn new(x: Fx, y: Fx) -> FxVec {
        FxVec { x, y }
    }

    /// The centre of tile `(tx, ty)`, i.e. `(tx + 0.5, ty + 0.5)`.
    #[must_use]
    #[inline]
    pub const fn tile_center(tx: i32, ty: i32) -> FxVec {
        FxVec::new(
            Fx(Fx::from_int(tx).0 + Fx::HALF.0),
            Fx(Fx::from_int(ty).0 + Fx::HALF.0),
        )
    }

    /// The tile containing this position (both components floored). The result may be outside
    /// the map; check it with [`Map::in_bounds`](crate::Map::in_bounds).
    #[must_use]
    #[inline]
    pub const fn tile(self) -> (i32, i32) {
        (self.x.to_int_floor(), self.y.to_int_floor())
    }

    /// Euclidean length, rounded down to the nearest raw unit.
    ///
    /// Computed exactly with 64-bit intermediates and an integer square root, so there is no
    /// intermediate overflow; only a result above [`Fx::MAX`] overflows, which needs components
    /// beyond ±23170 tiles.
    #[must_use]
    pub fn length(self) -> Fx {
        let x = u64::from(self.x.0.unsigned_abs());
        let y = u64::from(self.y.0.unsigned_abs());
        Fx(narrow((x * x + y * y).isqrt().cast_signed()))
    }

    /// The squared distance to `other`, in raw units squared: exact, for comparing distances.
    /// Cannot overflow for two positions on a map.
    #[must_use]
    #[inline]
    pub fn distance_sq(self, other: FxVec) -> i64 {
        let dx = i64::from(other.x.0) - i64::from(self.x.0);
        let dy = i64::from(other.y.0) - i64::from(self.y.0);
        dx * dx + dy * dy
    }

    /// Moves from `self` toward `target` by at most `max_step` (Euclidean distance).
    ///
    /// - If `self` is within `max_step` of `target` (compared exactly, on squared raw values),
    ///   returns `target` exactly, so movers land on their destination instead of oscillating
    ///   around it. This includes `self == target`.
    /// - Otherwise a `max_step` of zero returns `self`. A negative `max_step` is a logic error:
    ///   it panics in debug builds and is treated as zero in release builds.
    /// - Otherwise the result is `self + s` where, with `d = target - self`:
    ///   - `|s| <= max_step`: it never moves further than allowed;
    ///   - each component of `s` is zero or has the sign of the matching component of `d`, and
    ///     is no larger in magnitude: it never overshoots, on either axis;
    ///   - `|s| > max_step - 4` raw units: rounding never noticeably shortens a step;
    ///   - `s` lies within one raw unit of the line through `self` and `target`;
    ///   - `|d - s| < |d|` strictly, so repeated calls reach `target` in finitely many steps,
    ///     even with `max_step == Fx::EPSILON`.
    ///
    /// # Rounding
    /// All arithmetic is on 64-bit integer magnitudes; the signs of `d` are applied last, so the
    /// result is exactly symmetric under mirroring either axis and under translation. Let
    /// `major` be the larger of `|d.x|` and `|d.y|` (`x` on a tie) and `minor` the other one:
    ///
    /// 1. `major_step = major * max_step / ceil(|d|)`, rounded down. Dividing by the *ceiling*
    ///    of the exact distance guarantees the step never exceeds `max_step`. If this rounds to
    ///    zero (only possible when `max_step` is one raw unit) it is raised to one raw unit, so
    ///    progress never stalls.
    /// 2. `minor_step = minor * major_step / major`, rounded to nearest with ties away from zero,
    ///    which keeps the step on the line toward `target` as closely as the grid allows.
    ///    Rounding toward zero instead would make the minor axis lag systematically.
    /// 3. If that makes `|s|` exceed `max_step`, `minor_step` is lowered by one raw unit, which
    ///    always suffices.
    ///
    /// # Repeated steps
    /// Every call re-aims from the current position, so the sub-raw rounding errors of a walk
    /// are never corrected toward the *original* start-target line. For `max_step > 4` raw units
    /// the walk stays within about `distance / (e * (max_step - 4))` raw units of that line
    /// (`e` = 2.718), and in practice far closer: tile-to-tile moves at 0.05 tiles per tick stay
    /// within a few raw units. Very long walks with tiny steps can drift visibly, and with
    /// `max_step` of only a few raw units the walk degenerates into a staircase; movement that
    /// must follow one long line exactly should interpolate from a fixed origin instead.
    ///
    /// # Overflow
    /// `target - self` must be representable (always true for two positions on a map);
    /// otherwise the module's overflow policy applies. No intermediate value can overflow.
    #[must_use]
    pub fn step_towards(self, target: FxVec, max_step: Fx) -> FxVec {
        debug_assert!(
            max_step >= Fx::ZERO,
            "FxVec::step_towards with negative max_step {max_step}"
        );
        let delta = target - self;
        let abs_x = u64::from(delta.x.0.unsigned_abs());
        let abs_y = u64::from(delta.y.0.unsigned_abs());
        // Magnitudes are at most 2^31 and `step` below 2^31, so no product below reaches 2^64.
        let step = u64::from(max_step.0.max(0).unsigned_abs());
        let step_sq = step * step;
        let dist_sq = abs_x * abs_x + abs_y * abs_y;
        if dist_sq <= step_sq {
            return target;
        }
        if step == 0 {
            return self;
        }

        let x_is_major = abs_x >= abs_y;
        let (major, minor) = if x_is_major {
            (abs_x, abs_y)
        } else {
            (abs_y, abs_x)
        };
        // Now `0 < step < |d| <= ceil(|d|)` and `major >= 1`, so before the raise to one
        // `major_step < major`, and after it `1 <= major_step <= min(step, major)`.
        let major_step = (major * step / isqrt_ceil(dist_sq)).max(1);
        let mut minor_step = (2 * minor * major_step + major) / (2 * major);
        if major_step * major_step + minor_step * minor_step > step_sq {
            // Either the nearest rounding went up and the floor (which lies within the exact
            // line's length) fits, or `major_step` was raised to `step == 1` and the minor step
            // must be zero. In both cases one raw unit less is enough, and `minor_step >= 1`
            // because `major_step <= step` alone always fits.
            minor_step -= 1;
        }
        debug_assert!(major_step * major_step + minor_step * minor_step <= step_sq);

        let (step_x, step_y) = if x_is_major {
            (major_step, minor_step)
        } else {
            (minor_step, major_step)
        };
        self + FxVec::new(signed_like(delta.x, step_x), signed_like(delta.y, step_y))
    }
}

/// `ceil(sqrt(n))`, exact.
fn isqrt_ceil(n: u64) -> u64 {
    let root = n.isqrt();
    if root * root == n { root } else { root + 1 }
}

/// The value with magnitude `magnitude` (at most `|sign_of|`) and the sign of `sign_of`.
fn signed_like(sign_of: Fx, magnitude: u64) -> Fx {
    debug_assert!(magnitude <= u64::from(sign_of.0.unsigned_abs()));
    // `magnitude <= 2^31` fits an i64, and its negation fits an i32.
    let magnitude = magnitude.cast_signed();
    Fx(narrow(if sign_of.0 < 0 { -magnitude } else { magnitude }))
}

impl Add for FxVec {
    type Output = FxVec;
    #[inline]
    fn add(self, rhs: FxVec) -> FxVec {
        FxVec::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for FxVec {
    type Output = FxVec;
    #[inline]
    fn sub(self, rhs: FxVec) -> FxVec {
        FxVec::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl Neg for FxVec {
    type Output = FxVec;
    #[inline]
    fn neg(self) -> FxVec {
        FxVec::new(-self.x, -self.y)
    }
}

/// Scales both components, rounding each toward zero.
impl Mul<Fx> for FxVec {
    type Output = FxVec;
    #[inline]
    fn mul(self, rhs: Fx) -> FxVec {
        FxVec::new(self.x * rhs, self.y * rhs)
    }
}

/// Divides both components, rounding each toward zero. Panics if `rhs` is zero.
impl Div<Fx> for FxVec {
    type Output = FxVec;
    #[inline]
    fn div(self, rhs: Fx) -> FxVec {
        FxVec::new(self.x / rhs, self.y / rhs)
    }
}

impl AddAssign for FxVec {
    #[inline]
    fn add_assign(&mut self, rhs: FxVec) {
        *self = *self + rhs;
    }
}

impl SubAssign for FxVec {
    #[inline]
    fn sub_assign(&mut self, rhs: FxVec) {
        *self = *self - rhs;
    }
}
